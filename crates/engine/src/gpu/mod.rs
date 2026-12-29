//! The same decoder on the graphics card, through wgpu. Checked against
//! the CPU engine in `tests/reference.rs`.

#[cfg(not(target_arch = "wasm32"))]
pub mod train;

use crate::{
    Config,
    adapter::{Adapter, Slot},
    model::{biases, head_norms},
    quant::{Format, for_gpu},
    tensors::Checkpoint,
};
use anyhow::{Context, Result, anyhow, ensure};
use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context as Task, Poll, Waker},
    time::Duration,
};
use wgpu::{BufferUsages as Use, util::DeviceExt};

/// Tokens processed per submission when reading a prompt.
const BATCH: usize = 64;

#[derive(Clone)]
struct Kernel {
    pipeline: wgpu::ComputePipeline,
    bind: wgpu::BindGroup,
    /// Workgroups in x; y or x is multiplied by the token count, see `Shape`.
    shape: Shape,
}

#[derive(Clone, Copy)]
enum Shape {
    /// `x` workgroups for each token
    Wide(u32),
    /// one workgroup per token
    PerToken,
    /// this many workgroups per token, in one line
    Rows(u32),
    /// the same whatever the token count
    Fixed(u32, u32),
}

/// What a callback of the graphics card hands over. A web page may not block,
/// so this can be awaited; elsewhere `Gpu::wait` runs the callback first.
struct Later<T>(Arc<Mutex<Handover<T>>>);

struct Handover<T> {
    value: Option<T>,
    waiting: Option<Waker>,
    dropped: bool,
}

/// The callback's side.
struct Giver<T>(Arc<Mutex<Handover<T>>>);

fn later<T>() -> (Giver<T>, Later<T>) {
    let slot = Arc::new(Mutex::new(Handover {
        value: None,
        waiting: None,
        dropped: false,
    }));
    (Giver(slot.clone()), Later(slot))
}

impl<T> Giver<T> {
    fn give(self, value: T) {
        self.0.lock().expect("never poisoned").value = Some(value);
    }
}

impl<T> Drop for Giver<T> {
    fn drop(&mut self) {
        let waiting = {
            let mut slot = self.0.lock().expect("never poisoned");
            slot.dropped = true;
            slot.waiting.take()
        };
        if let Some(w) = waiting {
            w.wake();
        }
    }
}

impl<T> Future for Later<T> {
    type Output = Result<T>;
    fn poll(self: Pin<&mut Self>, task: &mut Task<'_>) -> Poll<Self::Output> {
        let mut slot = self.0.lock().expect("never poisoned");
        if let Some(v) = slot.value.take() {
            return Poll::Ready(Ok(v));
        }
        if slot.dropped {
            return Poll::Ready(Err(anyhow!("graphics card stopped responding")));
        }
        slot.waiting = Some(task.waker().clone());
        Poll::Pending
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// How long a result may take before we give up on it
    patience: Duration,
}

pub struct GpuModel {
    pub config: Config,
    pub adapter: String,
    gpu: Gpu,
    embed: crate::tensors::Matrix,
    layers: Vec<Vec<Kernel>>,
    finish: Vec<Kernel>,
    step: wgpu::Buffer,
    x: wgpu::Buffer,
    last: wgpu::Buffer,
    logits: wgpu::Buffer,
    readback: wgpu::Buffer,
    context: usize,
    len: usize,
}

impl Gpu {
    async fn open() -> Result<(Self, String)> {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .context("no usable graphics card")?;
        let info = adapter.get_info();
        // Windows without a card offers one that is only imitated by the
        // processor. Our own processor code is many times faster than that.
        ensure!(
            info.device_type != wgpu::DeviceType::Cpu,
            "no usable graphics card, only {} on the processor",
            info.name
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                // Model matrices exceed the portable default limits.
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await?;
        Ok((
            Self {
                device,
                queue,
                patience: Duration::from_secs(60),
            },
            format!("{} ({:?})", info.name, info.backend),
        ))
    }

    fn buffer(&self, floats: usize, usage: Use) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4 * floats as u64,
            usage,
            mapped_at_creation: false,
        })
    }

    fn filled(&self, bytes: &[u8], usage: Use) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytes,
                usage,
            })
    }

    fn op(&self, words: [u32; 4]) -> wgpu::Buffer {
        self.filled(bytemuck::cast_slice(&words), Use::UNIFORM)
    }

    fn pipeline(
        &self,
        source: &str,
        entry: &str,
        constants: &[(&str, f64)],
    ) -> wgpu::ComputePipeline {
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(entry),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        self.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                cache: None,
            })
    }

    /// Buffers bound in order from slot 0.
    fn kernel(&self, p: &wgpu::ComputePipeline, shape: Shape, buffers: &[&wgpu::Buffer]) -> Kernel {
        let slots: Vec<_> = (0..).zip(buffers.iter().copied()).collect();
        self.kernel_at(p, shape, &slots)
    }

    fn kernel_at(
        &self,
        p: &wgpu::ComputePipeline,
        shape: Shape,
        buffers: &[(u32, &wgpu::Buffer)],
    ) -> Kernel {
        let entries: Vec<_> = buffers
            .iter()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: *i,
                resource: b.as_entire_binding(),
            })
            .collect();
        Kernel {
            pipeline: p.clone(),
            bind: self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &p.get_bind_group_layout(0),
                entries: &entries,
            }),
            shape,
        }
    }

    /// Cosine and sine of every position's rotation.
    fn angles(&self, c: &Config, positions: usize) -> wgpu::Buffer {
        let half = c.head_dim / 2;
        let angles: Vec<f32> = (0..positions)
            .flat_map(|p| {
                (0..half).flat_map(move |i| {
                    let a = c.angle(p, i);
                    [a.cos() as f32, a.sin() as f32]
                })
            })
            .collect();
        self.filled(bytemuck::cast_slice(&angles), Use::STORAGE)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn wait(&self) -> Result<()> {
        self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(self.patience),
        })?;
        Ok(())
    }

    /// The numbers in `bytes` of a buffer made for reading. It is released
    /// also when the card is too late: a mapped buffer would crash the next use.
    async fn read(
        &self,
        buffer: &wgpu::Buffer,
        bytes: impl std::ops::RangeBounds<u64> + Copy,
    ) -> Result<Vec<f32>> {
        let (giver, mapped) = later();
        buffer.map_async(wgpu::MapMode::Read, bytes, move |r| giver.give(r));
        let out = async {
            #[cfg(not(target_arch = "wasm32"))]
            self.wait()?;
            mapped.await?.context("the graphics card was lost")?;
            Ok(bytemuck::cast_slice(&buffer.get_mapped_range(bytes)?).to_vec())
        }
        .await;
        buffer.unmap();
        out
    }

    /// Until everything handed to the card is done.
    async fn settle(&self) -> Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.wait();
        #[cfg(target_arch = "wasm32")]
        {
            let (giver, done) = later();
            self.queue.on_submitted_work_done(move || giver.give(()));
            done.await
        }
    }
}

impl GpuModel {
    /// `context` is the most tokens one conversation can hold.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(dir: &Path, context: usize, adapter: Option<&Adapter>) -> Result<Self> {
        let (config, weights) = (Config::load(dir)?, Checkpoint::open_dir(dir)?);
        pollster::block_on(Self::build(config, &weights, context, adapter))
    }

    /// Like `load`, for places that may not block, such as a web page.
    pub async fn build(
        c: Config,
        w: &Checkpoint,
        context: usize,
        adapter: Option<&Adapter>,
    ) -> Result<Self> {
        ensure!(
            context > 0 && context <= c.max_position_embeddings,
            "context of {context} tokens exceeds the model's limit of {}",
            c.max_position_embeddings
        );
        let (h, d, ff) = (c.hidden_size, c.head_dim, c.intermediate_size);
        let (heads, kv_heads) = (c.num_attention_heads, c.num_key_value_heads);
        ensure!(
            [h, ff, heads * d, kv_heads * d]
                .iter()
                .all(|v| v.is_multiple_of(8)),
            "the graphics card engine needs layer sizes that are multiples of 8"
        );
        let (gpu, card) = Gpu::open().await?;
        let largest = 2 * c.vocab_size * h;
        ensure!(
            largest as u64 <= gpu.device.limits().max_storage_buffer_binding_size,
            "this graphics card cannot hold the model's largest matrix"
        );
        let memory = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let invalid = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let matmul = gpu.pipeline(include_str!("matmul.wgsl"), "main", &[]);
        let small = |bits: f64| {
            let code = include_str!("matmul_small.wgsl");
            gpu.pipeline(code, "main", &[("BITS", bits)])
        };
        let (matmul8, matmul4) = (small(8.0), small(4.0));
        let contract = gpu.pipeline(include_str!("contract.wgsl"), "main", &[]);
        let norm = gpu.pipeline(include_str!("norm.wgsl"), "main", &[]);
        let rotate = |n: usize| {
            let constants = [("HEADS", n as f64), ("NORMED", c.has_head_norms().into())];
            gpu.pipeline(include_str!("rotate.wgsl"), "main", &constants)
        };
        let bias = gpu.pipeline(include_str!("bias.wgsl"), "main", &[]);
        let (rotate_q, rotate_k) = (rotate(heads), rotate(kv_heads));
        let attend = gpu.pipeline(
            include_str!("attention.wgsl"),
            "main",
            &[("QUARTER", (d / 4) as f64)],
        );
        let combine = |entry, width: usize| {
            let constants = [("WIDTH", (width / 4) as f64)];
            gpu.pipeline(include_str!("combine.wgsl"), entry, &constants)
        };
        let (add, swish) = (combine("add", h), combine("swish", ff));

        let store = Use::STORAGE;
        let step = gpu.buffer(4, Use::UNIFORM | Use::COPY_DST);
        let x = gpu.buffer(BATCH * h, store | Use::COPY_DST | Use::COPY_SRC);
        let normed = gpu.buffer(BATCH * h, store);
        let delta = gpu.buffer(BATCH * h, store);
        let q_raw = gpu.buffer(BATCH * heads * d, store);
        let k_raw = gpu.buffer(BATCH * kv_heads * d, store);
        let q = gpu.buffer(BATCH * heads * d, store);
        let mixed = gpu.buffer(BATCH * heads * d, store);
        let gate = gpu.buffer(BATCH * ff, store);
        let up = gpu.buffer(BATCH * ff, store);
        let angles = gpu.angles(&c, context);

        let vector = |name: &str, len| -> Result<wgpu::Buffer> {
            Ok(gpu.filled(bytemuck::cast_slice(&w.vector(name, len)?), store))
        };
        let mul = |name: &str,
                   rows: usize,
                   cols: usize,
                   from: &wgpu::Buffer,
                   to: &wgpu::Buffer,
                   to_cache: bool|
         -> Result<Kernel> {
            let m = w.matrix(name, rows, cols)?;
            let (matmul, weights) = match m.format {
                Format::Full => (&matmul, gpu.filled(m.bytes(), store)),
                small => {
                    let kernel = if small == Format::Eight {
                        &matmul8
                    } else {
                        &matmul4
                    };
                    (kernel, gpu.filled(&for_gpu(m.bytes(), small), store))
                }
            };
            let op = gpu.op([cols as u32, rows as u32, u32::from(to_cache), 0]);
            let shape = Shape::Wide((rows as u32).div_ceil(64));
            Ok(gpu.kernel(matmul, shape, &[&step, &op, from, &weights, to]))
        };
        let eps = c.rms_norm_eps.to_bits();
        let norm_op = gpu.op([h as u32, eps, 0, 0]);
        let q_op = gpu.op([d as u32, heads as u32, 0, eps]);
        let k_op = gpu.op([d as u32, kv_heads as u32, 1, eps]);
        let attend_op = gpu.op([d as u32, heads as u32, kv_heads as u32, 0]);
        let h_wide = Shape::Wide((h as u32 / 4).div_ceil(64));
        let ff_wide = Shape::Wide((ff as u32 / 4).div_ceil(64));
        let one = Shape::PerToken;

        // The trained add-on for one matrix: y += scale * (x A^T) B^T
        let addon = |layer: usize,
                     slot: Slot,
                     from: &wgpu::Buffer,
                     to: &wgpu::Buffer,
                     to_cache: bool|
         -> Vec<Kernel> {
            let Some(a) = adapter else { return Vec::new() };
            let l = &a.layers[layer][slot as usize];
            let (rank, cols) = (l.rank, l.inputs());
            let rows = l.b.len() / rank;
            let z = gpu.buffer(BATCH * rank, store);
            let run =
                |width: usize, terms: usize, scale: f32, keep: f32, cached, p, q: &[f32], out| {
                    let op = [
                        width as u32,
                        terms as u32,
                        scale.to_bits(),
                        keep.to_bits(),
                        1,
                        terms as u32,
                        0,
                        u32::from(cached),
                        1,
                        0,
                        terms as u32,
                        0,
                    ];
                    let op = gpu.filled(bytemuck::cast_slice(&op), Use::UNIFORM);
                    let q = gpu.filled(bytemuck::cast_slice(q), store);
                    let shape = Shape::Wide((width as u32).div_ceil(64));
                    gpu.kernel(&contract, shape, &[&step, &op, p, &q, out])
                };
            vec![
                run(rank, cols, 1.0, 0.0, false, from, &l.a, &z),
                run(rows, rank, a.scale(), 1.0, to_cache, &z, &l.b, to),
            ]
        };
        if let Some(a) = adapter {
            a.check(&c)?;
        }

        let mut layers = Vec::new();
        for i in 0..c.num_hidden_layers {
            let n = |s: &str| format!("model.layers.{i}.{s}.weight");
            let keys = gpu.buffer(context * kv_heads * d, store);
            let values = gpu.buffer(context * kv_heads * d, store);
            let norm1 = vector(&n("input_layernorm"), h)?;
            let norm2 = vector(&n("post_attention_layernorm"), h)?;
            let (norms, constants) = (head_norms(w, &c, i)?, biases(w, &c, i)?);
            let [q_norm, k_norm] = head_weights(&c, norms.as_ref(), constants.as_ref())
                .map(|v| gpu.filled(bytemuck::cast_slice(&v), store));
            let near = |slot, kernel: Kernel, from: &wgpu::Buffer, to: &wgpu::Buffer, cached| {
                let mut all = vec![kernel];
                all.extend(addon(i, slot, from, to, cached));
                all
            };
            let base =
                |name: &str, rows, cols, from: &wgpu::Buffer, to: &wgpu::Buffer, slot, cached| {
                    Ok::<_, anyhow::Error>(near(
                        slot,
                        mul(&n(name), rows, cols, from, to, cached)?,
                        from,
                        to,
                        cached,
                    ))
                };
            let (hd, kd) = (heads * d, kv_heads * d);
            let mut l = vec![gpu.kernel(&norm, one, &[&norm_op, &x, &norm1, &normed])];
            l.extend(base(
                "self_attn.q_proj",
                hd,
                h,
                &normed,
                &q_raw,
                Slot::Q,
                false,
            )?);
            l.extend(base(
                "self_attn.k_proj",
                kd,
                h,
                &normed,
                &k_raw,
                Slot::K,
                false,
            )?);
            l.extend(base(
                "self_attn.v_proj",
                kd,
                h,
                &normed,
                &values,
                Slot::V,
                true,
            )?);
            if let Some([_, _, v]) = &constants {
                let op = gpu.op([kd as u32, 1, 0, 0]);
                let v = gpu.filled(bytemuck::cast_slice(v), store);
                let shape = Shape::Wide((kd as u32).div_ceil(64));
                l.push(gpu.kernel(&bias, shape, &[&step, &op, &v, &values]));
            }
            l.push(gpu.kernel(
                &rotate_q,
                one,
                &[&step, &q_op, &q_raw, &q_norm, &angles, &q],
            ));
            l.push(gpu.kernel(
                &rotate_k,
                one,
                &[&step, &k_op, &k_raw, &k_norm, &angles, &keys],
            ));
            let per_pair = Shape::Wide(heads as u32);
            l.push(gpu.kernel(
                &attend,
                per_pair,
                &[&step, &attend_op, &q, &keys, &values, &mixed],
            ));
            l.extend(base(
                "self_attn.o_proj",
                h,
                hd,
                &mixed,
                &delta,
                Slot::O,
                false,
            )?);
            l.push(gpu.kernel(&add, h_wide, &[&x, &delta]));
            l.push(gpu.kernel(&norm, one, &[&norm_op, &x, &norm2, &normed]));
            l.extend(base(
                "mlp.gate_proj",
                ff,
                h,
                &normed,
                &gate,
                Slot::Gate,
                false,
            )?);
            l.extend(base("mlp.up_proj", ff, h, &normed, &up, Slot::Up, false)?);
            l.push(gpu.kernel(&swish, ff_wide, &[&gate, &up]));
            l.extend(base(
                "mlp.down_proj",
                h,
                ff,
                &gate,
                &delta,
                Slot::Down,
                false,
            )?);
            l.push(gpu.kernel(&add, h_wide, &[&x, &delta]));
            layers.push(l);
            // Hand finished uploads to the card so copies do not pile up.
            gpu.queue.submit([]);
            gpu.settle().await?;
        }
        let last = gpu.buffer(h, store | Use::COPY_DST);
        let last_normed = gpu.buffer(h, store);
        let logits = gpu.buffer(c.vocab_size, store | Use::COPY_SRC);
        let head = if c.tie_word_embeddings {
            "model.embed_tokens.weight"
        } else {
            "lm_head.weight"
        };
        let finish = vec![
            gpu.kernel(
                &norm,
                one,
                &[
                    &norm_op,
                    &last,
                    &vector("model.norm.weight", h)?,
                    &last_normed,
                ],
            ),
            mul(head, c.vocab_size, h, &last_normed, &logits, false)?,
        ];
        let readback = gpu.buffer(c.vocab_size, Use::MAP_READ | Use::COPY_DST);
        gpu.queue.submit([]);
        gpu.settle().await?;
        if let Some(e) = invalid.pop().await {
            return Err(anyhow!("graphics card setup failed: {e}"));
        }
        if memory.pop().await.is_some() {
            return Err(anyhow!(
                "not enough graphics memory; try a smaller --context or --device cpu"
            ));
        }
        let embed = w.matrix("model.embed_tokens.weight", c.vocab_size, h)?;
        Ok(Self {
            config: c,
            adapter: card,
            gpu,
            embed,
            layers,
            finish,
            step,
            x,
            last,
            logits,
            readback,
            context,
            len: 0,
        })
    }

    pub fn reset(&mut self) {
        self.len = 0;
    }

    /// Feed tokens and return the logits that follow the last one.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn forward(&mut self, tokens: &[u32]) -> Result<Vec<f32>> {
        pollster::block_on(self.feed(tokens))
    }

    /// Like `forward`, for places that may not block, such as a web page.
    pub async fn feed(&mut self, tokens: &[u32]) -> Result<Vec<f32>> {
        ensure!(!tokens.is_empty(), "no tokens to process");
        ensure!(
            tokens.len() <= self.context - self.len,
            "context is full: {} more tokens do not fit in {}",
            tokens.len(),
            self.context
        );
        ensure!(
            tokens
                .iter()
                .all(|t| (*t as usize) < self.config.vocab_size),
            "token outside the model's vocabulary"
        );
        let h = self.config.hidden_size;
        for (i, batch) in tokens.chunks(BATCH).enumerate() {
            let n = batch.len();
            let input: Vec<f32> = batch
                .iter()
                .flat_map(|t| self.embed.row(*t as usize))
                .collect();
            self.gpu
                .queue
                .write_buffer(&self.x, 0, bytemuck::cast_slice(&input));
            let step = [self.len as u32, n as u32, 0, 0];
            self.gpu
                .queue
                .write_buffer(&self.step, 0, bytemuck::cast_slice(&step));
            let mut enc = self.gpu.device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                for k in self.layers.iter().flatten() {
                    k.run(&mut pass, n as u32);
                }
            }
            if (i + 1) * BATCH >= tokens.len() {
                let row = 4 * h as u64;
                enc.copy_buffer_to_buffer(&self.x, (n as u64 - 1) * row, &self.last, 0, row);
                {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    for k in &self.finish {
                        k.run(&mut pass, 1);
                    }
                }
                let size = 4 * self.config.vocab_size as u64;
                enc.copy_buffer_to_buffer(&self.logits, 0, &self.readback, 0, size);
            }
            self.gpu.queue.submit([enc.finish()]);
            self.len += n;
        }
        self.gpu.read(&self.readback, ..).await
    }

    /// Give up on the next results at once, or wait for them again.
    #[cfg(test)]
    pub(crate) fn hurry(&mut self, on: bool) {
        self.gpu.patience = Duration::from_secs(if on { 0 } else { 60 });
    }
}

/// What `rotate.wgsl` applies to queries and keys: the norm's weights, the
/// constants to add, or zeros to add.
fn head_weights(
    c: &Config,
    norms: Option<&[Vec<f32>; 2]>,
    biases: Option<&[Vec<f32>; 3]>,
) -> [Vec<f32>; 2] {
    match (norms, biases) {
        (Some(n), _) => n.clone(),
        (None, Some([q, k, _])) => [q.clone(), k.clone()],
        _ => [c.num_attention_heads, c.num_key_value_heads].map(|n| vec![0.0; n * c.head_dim]),
    }
}

fn run_all(enc: &mut wgpu::CommandEncoder, kernels: &[Kernel], tokens: usize) {
    let mut pass = enc.begin_compute_pass(&Default::default());
    for k in kernels {
        k.run(&mut pass, tokens as u32);
    }
}

impl Kernel {
    fn run(&self, pass: &mut wgpu::ComputePass<'_>, tokens: u32) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        match self.shape {
            Shape::Wide(x) => pass.dispatch_workgroups(x, tokens, 1),
            Shape::PerToken => pass.dispatch_workgroups(tokens, 1, 1),
            Shape::Rows(n) => pass.dispatch_workgroups(tokens * n, 1, 1),
            Shape::Fixed(x, y) => pass.dispatch_workgroups(x, y, 1),
        }
    }
}
