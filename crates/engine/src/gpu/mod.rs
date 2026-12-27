//! The same Qwen3 decoder on the graphics card, through wgpu. Checked against
//! the CPU engine in `tests/reference.rs`.

use crate::{Config, tensors::Checkpoint};
use anyhow::{Context, Result, anyhow, ensure};
use std::{path::Path, sync::mpsc, time::Duration};
use wgpu::{BufferUsages as Use, util::DeviceExt};

/// Tokens processed per submission when reading a prompt.
const BATCH: usize = 64;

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
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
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
    fn open() -> Result<(Self, String)> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .context("no usable graphics card")?;
        let info = adapter.get_info();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                // Model matrices exceed the portable default limits.
                required_limits: adapter.limits(),
                ..Default::default()
            }))?;
        Ok((
            Self { device, queue },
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

    fn kernel(&self, p: &wgpu::ComputePipeline, shape: Shape, buffers: &[&wgpu::Buffer]) -> Kernel {
        let entries: Vec<_> = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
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

    fn wait(&self) -> Result<()> {
        self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(60)),
        })?;
        Ok(())
    }
}

impl GpuModel {
    /// `context` is the most tokens one conversation can hold.
    pub fn load(dir: &Path, context: usize) -> Result<Self> {
        let c = Config::load(dir)?;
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
        let w = Checkpoint::open_dir(dir)?;
        let (gpu, adapter) = Gpu::open()?;
        let largest = 2 * c.vocab_size * h;
        ensure!(
            largest as u64 <= gpu.device.limits().max_storage_buffer_binding_size,
            "this graphics card cannot hold the model's largest matrix"
        );
        let memory = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let invalid = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let matmul = gpu.pipeline(include_str!("matmul.wgsl"), "main", &[]);
        let norm = gpu.pipeline(include_str!("norm.wgsl"), "main", &[]);
        let rotate =
            |n: usize| gpu.pipeline(include_str!("rotate.wgsl"), "main", &[("HEADS", n as f64)]);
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
        let half = d / 2;
        let angles: Vec<f32> = (0..context)
            .flat_map(|p| {
                (0..half).flat_map(move |i| {
                    let a = p as f64 / c.rope_theta.powf(i as f64 / half as f64);
                    [a.cos() as f32, a.sin() as f32]
                })
            })
            .collect();
        let angles = gpu.filled(bytemuck::cast_slice(&angles), store);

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
            let weights = gpu.filled(w.matrix(name, rows, cols)?.bytes(), store);
            let op = gpu.op([cols as u32, rows as u32, u32::from(to_cache), 0]);
            let shape = Shape::Wide((rows as u32).div_ceil(64));
            Ok(gpu.kernel(&matmul, shape, &[&step, &op, from, &weights, to]))
        };
        let eps = c.rms_norm_eps.to_bits();
        let norm_op = gpu.op([h as u32, eps, 0, 0]);
        let q_op = gpu.op([d as u32, heads as u32, 0, eps]);
        let k_op = gpu.op([d as u32, kv_heads as u32, 1, eps]);
        let attend_op = gpu.op([d as u32, heads as u32, kv_heads as u32, 0]);
        let h_wide = Shape::Wide((h as u32 / 4).div_ceil(64));
        let ff_wide = Shape::Wide((ff as u32 / 4).div_ceil(64));
        let one = Shape::PerToken;

        let mut layers = Vec::new();
        for i in 0..c.num_hidden_layers {
            let n = |s: &str| format!("model.layers.{i}.{s}.weight");
            let keys = gpu.buffer(context * kv_heads * d, store);
            let values = gpu.buffer(context * kv_heads * d, store);
            let norm1 = vector(&n("input_layernorm"), h)?;
            let norm2 = vector(&n("post_attention_layernorm"), h)?;
            let q_norm = vector(&n("self_attn.q_norm"), d)?;
            let k_norm = vector(&n("self_attn.k_norm"), d)?;
            layers.push(vec![
                gpu.kernel(&norm, one, &[&norm_op, &x, &norm1, &normed]),
                mul(&n("self_attn.q_proj"), heads * d, h, &normed, &q_raw, false)?,
                mul(
                    &n("self_attn.k_proj"),
                    kv_heads * d,
                    h,
                    &normed,
                    &k_raw,
                    false,
                )?,
                mul(
                    &n("self_attn.v_proj"),
                    kv_heads * d,
                    h,
                    &normed,
                    &values,
                    true,
                )?,
                gpu.kernel(
                    &rotate_q,
                    one,
                    &[&step, &q_op, &q_raw, &q_norm, &angles, &q],
                ),
                gpu.kernel(
                    &rotate_k,
                    one,
                    &[&step, &k_op, &k_raw, &k_norm, &angles, &keys],
                ),
                gpu.kernel(
                    &attend,
                    Shape::Wide(heads as u32),
                    &[&step, &attend_op, &q, &keys, &values, &mixed],
                ),
                mul(&n("self_attn.o_proj"), h, heads * d, &mixed, &delta, false)?,
                gpu.kernel(&add, h_wide, &[&x, &delta]),
                gpu.kernel(&norm, one, &[&norm_op, &x, &norm2, &normed]),
                mul(&n("mlp.gate_proj"), ff, h, &normed, &gate, false)?,
                mul(&n("mlp.up_proj"), ff, h, &normed, &up, false)?,
                gpu.kernel(&swish, ff_wide, &[&gate, &up]),
                mul(&n("mlp.down_proj"), h, ff, &gate, &delta, false)?,
                gpu.kernel(&add, h_wide, &[&x, &delta]),
            ]);
            // Hand finished uploads to the card so copies do not pile up.
            gpu.queue.submit([]);
            gpu.wait()?;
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
        gpu.wait()?;
        if let Some(e) = pollster::block_on(invalid.pop()) {
            return Err(anyhow!("graphics card setup failed: {e}"));
        }
        if pollster::block_on(memory.pop()).is_some() {
            return Err(anyhow!(
                "not enough graphics memory; try a smaller --context or --device cpu"
            ));
        }
        let embed = w.matrix("model.embed_tokens.weight", c.vocab_size, h)?;
        Ok(Self {
            config: c,
            adapter,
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
    pub fn forward(&mut self, tokens: &[u32]) -> Result<Vec<f32>> {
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
        let (tx, rx) = mpsc::channel();
        self.readback.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        self.gpu.wait()?;
        rx.recv().context("graphics card stopped responding")??;
        let out = bytemuck::cast_slice(&self.readback.get_mapped_range(..)?).to_vec();
        self.readback.unmap();
        Ok(out)
    }
}

impl Kernel {
    fn run(&self, pass: &mut wgpu::ComputePass<'_>, tokens: u32) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        match self.shape {
            Shape::Wide(x) => pass.dispatch_workgroups(x, tokens, 1),
            Shape::PerToken => pass.dispatch_workgroups(tokens, 1, 1),
        }
    }
}
