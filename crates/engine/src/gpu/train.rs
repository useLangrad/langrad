//! Training gradients on the graphics card. Mirrors `crate::train`, which its
//! tests compare it with. The optimiser itself stays on the CPU, so both paths
//! share one implementation and one checkpoint format.

use super::{Gpu, Kernel, Shape, Use, head_weights, run_all};
use crate::{
    Model,
    adapter::{Adapter, SLOTS, Slot},
    quant::{Format, for_gpu},
    tensors::Matrix,
    train::{Example, Slope, learned},
};
use anyhow::{Result, anyhow, ensure};

/// Answer tokens scored at a time. The scores are the largest buffer of all.
const ANSWERS: usize = 32;

pub struct GpuGradients {
    pub adapter_name: String,
    gpu: Gpu,
    max_tokens: usize,
    step: wgpu::Buffer,
    tune: wgpu::Buffer,
    targets: wgpu::Buffer,
    losses: wgpu::Buffer,
    inputs: wgpu::Buffer,
    /// Final hidden states, and the same slice by slice for scoring
    normed: wgpu::Buffer,
    slice: wgpu::Buffer,
    slice_g: wgpu::Buffer,
    /// The same of the untrained model
    before: wgpu::Buffer,
    before_slice: wgpu::Buffer,
    g: wgpu::Buffer,
    forward: Vec<Kernel>,
    /// `forward` without the add-on
    untrained: Vec<Kernel>,
    score: Vec<Kernel>,
    /// Like `score`, against the untrained model instead of a wanted answer
    stay: Vec<Kernel>,
    backward: Vec<Vec<Kernel>>,
    weights: Vec<wgpu::Buffer>,
    grads: Vec<wgpu::Buffer>,
    readback: wgpu::Buffer,
}

impl GpuGradients {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(model: &Model, adapter: &Adapter, max_tokens: usize) -> Result<Self> {
        pollster::block_on(Self::build(model, adapter, max_tokens))
    }

    /// Like `new`, for where waiting is not allowed, as in a web page.
    pub async fn build(model: &Model, adapter: &Adapter, max_tokens: usize) -> Result<Self> {
        let c = &model.config;
        ensure!(
            max_tokens >= 2 && max_tokens <= c.max_position_embeddings,
            "training length must be between 2 and {}",
            c.max_position_embeddings
        );
        let (h, d, ff, vocab) = (c.hidden_size, c.head_dim, c.intermediate_size, c.vocab_size);
        let (heads, kv_heads, n) = (c.num_attention_heads, c.num_key_value_heads, max_tokens);
        ensure!(
            [h, ff, heads * d, kv_heads * d]
                .iter()
                .all(|v| v.is_multiple_of(8)),
            "the graphics card trainer needs layer sizes that are multiples of 8"
        );
        let (gpu, adapter_name) = Gpu::open().await?;
        let largest = 4 * (2 * vocab * h / 4).max(ANSWERS * vocab).max(n * n * heads);
        let allowed = gpu.device.limits().max_storage_buffer_binding_size;
        ensure!(
            largest as u64 <= allowed,
            "this graphics card cannot hold the largest matrix; try shorter examples"
        );
        let memory = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let invalid = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);

        let plain = |source, entry| gpu.pipeline(source, entry, &[]);
        let matmul = plain(include_str!("matmul.wgsl"), "main");
        let matmul_back = plain(include_str!("matmul_back.wgsl"), "main");
        let small = |source, bits: f64| gpu.pipeline(source, "main", &[("BITS", bits)]);
        let [forward8, forward4] = [8.0, 4.0].map(|b| small(include_str!("matmul_small.wgsl"), b));
        let [back8, back4] = [8.0, 4.0].map(|b| small(include_str!("matmul_small_back.wgsl"), b));
        // Both directions through a frozen matrix, and its weights
        let frozen = |w: &Matrix| match w.format {
            Format::Full => (&matmul, &matmul_back, gpu.filled(w.bytes(), Use::STORAGE)),
            small => {
                let (forward, back) = if small == Format::Eight {
                    (&forward8, &back8)
                } else {
                    (&forward4, &back4)
                };
                let weights = gpu.filled(&for_gpu(w.bytes(), small), Use::STORAGE);
                (forward, back, weights)
            }
        };
        let contract = plain(include_str!("contract.wgsl"), "main");
        let norm = plain(include_str!("norm.wgsl"), "main");
        let norm_back = plain(include_str!("norm_back.wgsl"), "main");
        let score_loss = plain(include_str!("loss.wgsl"), "main");
        let per_head = |source, n: usize| gpu.pipeline(source, "main", &[("HEADS", n as f64)]);
        let rotate = |n: usize| {
            let constants = [("HEADS", n as f64), ("NORMED", c.has_head_norms().into())];
            gpu.pipeline(include_str!("rotate.wgsl"), "main", &constants)
        };
        let (rotate_q, rotate_k) = (rotate(heads), rotate(kv_heads));
        let bias = plain(include_str!("bias.wgsl"), "main");
        let unrotate_q = per_head(include_str!("rotate_back.wgsl"), heads);
        let unrotate_k = per_head(include_str!("rotate_back.wgsl"), kv_heads);
        let quarter = [("QUARTER", (d / 4) as f64)];
        let attend = gpu.pipeline(include_str!("attention.wgsl"), "main", &quarter);
        let attend_back =
            |entry| gpu.pipeline(include_str!("attention_back.wgsl"), entry, &quarter);
        let (scores, to_query, to_memory) = (
            attend_back("scores"),
            attend_back("to_query"),
            attend_back("to_memory"),
        );
        let simple = |source, entry, width: usize| {
            gpu.pipeline(source, entry, &[("WIDTH", (width / 4) as f64)])
        };
        let add = simple(include_str!("combine.wgsl"), "add", h);
        let plus = simple(include_str!("swish_back.wgsl"), "plus", h);
        let swish = simple(include_str!("swish_back.wgsl"), "swish", ff);
        let swish_back = simple(include_str!("swish_back.wgsl"), "back", ff);

        let store = Use::STORAGE;
        let tape = |width: usize| gpu.buffer(n * width, store);
        let step = gpu.buffer(4, Use::UNIFORM | Use::COPY_DST);
        let tune = gpu.buffer(4, Use::UNIFORM | Use::COPY_DST);
        let eps = c.rms_norm_eps.to_bits();
        let norm_h = gpu.op([h as u32, eps, 0, 0]);
        let norm_d = gpu.op([d as u32, eps, 0, 0]);
        let q_op = gpu.op([d as u32, heads as u32, 0, eps]);
        let k_op = gpu.op([d as u32, kv_heads as u32, 0, eps]);
        let d_op = gpu.op([d as u32, 0, 0, 0]);
        let attend_op = gpu.op([d as u32, heads as u32, kv_heads as u32, 0]);
        let angles = gpu.angles(c, n);
        let vector = |v: &[f32]| gpu.filled(bytemuck::cast_slice(v), store);

        let weights: Vec<_> = adapter
            .parts()
            .iter()
            .map(|p| gpu.buffer(p.len(), store | Use::COPY_DST))
            .collect();
        let grads: Vec<_> = adapter
            .parts()
            .iter()
            .map(|p| gpu.buffer(p.len(), store | Use::COPY_SRC | Use::COPY_DST))
            .collect();
        let rank = adapter.shape.rank;
        let scale = adapter.scale();

        // Scratch shared by every layer's backward pass.
        let dz = tape(rank);
        let g = gpu.buffer(n * h, store | Use::COPY_DST);
        let (g_n, g_part) = (tape(h), tape(h));
        let (g_joined, g_gate, g_up) = (tape(ff), tape(ff), tape(ff));
        let (g_mixed, g_q) = (tape(heads * d), tape(heads * d));
        let (g_k, g_v) = (tape(kv_heads * d), tape(kv_heads * d));
        let (w_all, ds_all) = (tape(n * heads), tape(n * heads));
        let delta = tape(h);

        let wide = |width: usize| Shape::Wide((width as u32).div_ceil(64));
        let quads = |width: usize| Shape::Wide((width as u32 / 4).div_ceil(64));
        let one = Shape::PerToken;

        /// How one trained matrix pair connects to its neighbours.
        struct Line<'a> {
            index: usize,
            matmul: &'a wgpu::ComputePipeline,
            matmul_back: &'a wgpu::ComputePipeline,
            weights: wgpu::Buffer,
            rows: usize,
            cols: usize,
            x: &'a wgpu::Buffer,
            z: wgpu::Buffer,
        }
        let dense = |shape,
                     words: [usize; 6],
                     width: usize,
                     terms: usize,
                     scale: f32,
                     keep: f32,
                     p: &wgpu::Buffer,
                     q: &wgpu::Buffer,
                     out: &wgpu::Buffer| {
            let [pk, py, px, qk, qy, qx] = words.map(|v| v as u32);
            let op = [
                width as u32,
                terms as u32,
                scale.to_bits(),
                keep.to_bits(),
                pk,
                py,
                px,
                0,
                qk,
                qy,
                qx,
                0,
            ];
            let op = gpu.filled(bytemuck::cast_slice(&op), Use::UNIFORM);
            gpu.kernel(&contract, shape, &[&step, &op, p, q, out])
        };
        let run_line = |l: &Line, y: &wgpu::Buffer| {
            let op = gpu.op([l.cols as u32, l.rows as u32, 0, 0]);
            let (a, b) = (&weights[2 * l.index], &weights[2 * l.index + 1]);
            [
                gpu.kernel(l.matmul, wide(l.rows), &[&step, &op, l.x, &l.weights, y]),
                dense(
                    wide(rank),
                    [1, l.cols, 0, 1, 0, l.cols],
                    rank,
                    l.cols,
                    1.0,
                    0.0,
                    l.x,
                    a,
                    &l.z,
                ),
                dense(
                    wide(l.rows),
                    [1, rank, 0, 1, 0, rank],
                    l.rows,
                    rank,
                    scale,
                    1.0,
                    &l.z,
                    b,
                    y,
                ),
            ]
        };
        let run_back = |l: &Line, dy: &wgpu::Buffer, dx: &wgpu::Buffer| {
            let op = gpu.op([l.cols as u32, l.rows as u32, 0, 0]);
            let (a, b) = (&weights[2 * l.index], &weights[2 * l.index + 1]);
            let (ga, gb) = (&grads[2 * l.index], &grads[2 * l.index + 1]);
            let (rows, cols) = (l.rows, l.cols);
            let fixed = |width: usize, height: usize| {
                Shape::Fixed((width as u32).div_ceil(64), height as u32)
            };
            [
                gpu.kernel(
                    l.matmul_back,
                    Shape::Wide((cols as u32 / 8).div_ceil(64)),
                    &[&op, dy, &l.weights, dx],
                ),
                dense(
                    fixed(rank, rows),
                    [rows, 1, 0, rank, 0, 1],
                    rank,
                    0,
                    scale,
                    1.0,
                    dy,
                    &l.z,
                    gb,
                ),
                dense(
                    wide(rank),
                    [1, rows, 0, rank, 0, 1],
                    rank,
                    rows,
                    scale,
                    0.0,
                    dy,
                    b,
                    &dz,
                ),
                dense(
                    fixed(cols, rank),
                    [rank, 1, 0, cols, 0, 1],
                    cols,
                    0,
                    1.0,
                    1.0,
                    &dz,
                    l.x,
                    ga,
                ),
                dense(
                    wide(cols),
                    [1, rank, 0, cols, 0, 1],
                    cols,
                    rank,
                    1.0,
                    1.0,
                    &dz,
                    a,
                    dx,
                ),
            ]
        };

        let inputs = gpu.buffer(n * h, store | Use::COPY_DST);
        let mut x = inputs.clone();
        let mut forward = Vec::new();
        let mut backward = Vec::new();
        for (i, l) in model.layers.iter().enumerate() {
            let line = |slot: Slot, w: &Matrix, x| {
                let (matmul, matmul_back, weights) = frozen(w);
                Line {
                    index: i * SLOTS + slot as usize,
                    matmul,
                    matmul_back,
                    weights,
                    rows: w.rows,
                    cols: w.cols,
                    x,
                    z: tape(rank),
                }
            };
            let (n1, n2, middle, next) = (tape(h), tape(h), tape(h), tape(h));
            let (q_raw, q, mixed) = (tape(heads * d), tape(heads * d), tape(heads * d));
            let (k_raw, k, v) = (tape(kv_heads * d), tape(kv_heads * d), tape(kv_heads * d));
            let (gate, up, joined) = (tape(ff), tape(ff), tape(ff));
            let (norm1, norm2) = (vector(&l.input_norm), vector(&l.post_norm));
            let [q_norm, k_norm] =
                head_weights(c, l.head_norms.as_ref(), l.biases.as_ref()).map(|v| vector(&v));
            let lq = line(Slot::Q, &l.q, &n1);
            let lk = line(Slot::K, &l.k, &n1);
            let lv = line(Slot::V, &l.v, &n1);
            let lo = line(Slot::O, &l.o, &mixed);
            let lg = line(Slot::Gate, &l.gate, &n2);
            let lu = line(Slot::Up, &l.up, &n2);
            let ld = line(Slot::Down, &l.down, &joined);

            forward.push(gpu.kernel(&norm, one, &[&norm_h, &x, &norm1, &n1]));
            forward.extend(run_line(&lq, &q_raw));
            forward.extend(run_line(&lk, &k_raw));
            forward.extend(run_line(&lv, &v));
            if let Some([_, _, constant]) = &l.biases {
                let op = gpu.op([lv.rows as u32, 0, 0, 0]);
                let shape = wide(lv.rows);
                forward.push(gpu.kernel(&bias, shape, &[&step, &op, &vector(constant), &v]));
            }
            forward.push(gpu.kernel(
                &rotate_q,
                one,
                &[&step, &q_op, &q_raw, &q_norm, &angles, &q],
            ));
            forward.push(gpu.kernel(
                &rotate_k,
                one,
                &[&step, &k_op, &k_raw, &k_norm, &angles, &k],
            ));
            let per_pair = Shape::Wide(heads as u32);
            forward.push(gpu.kernel(&attend, per_pair, &[&step, &attend_op, &q, &k, &v, &mixed]));
            forward.extend(run_line(&lo, &delta));
            forward.push(gpu.kernel(&plus, quads(h), &[&x, &delta, &middle]));
            forward.push(gpu.kernel(&norm, one, &[&norm_h, &middle, &norm2, &n2]));
            forward.extend(run_line(&lg, &gate));
            forward.extend(run_line(&lu, &up));
            forward.push(gpu.kernel(&swish, quads(ff), &[&gate, &up, &joined]));
            forward.extend(run_line(&ld, &delta));
            forward.push(gpu.kernel(&plus, quads(h), &[&middle, &delta, &next]));

            let mut b = Vec::new();
            b.extend(run_back(&ld, &g, &g_joined));
            b.push(gpu.kernel_at(
                &swish_back,
                quads(ff),
                &[
                    (0, &gate),
                    (1, &up),
                    (3, &g_joined),
                    (4, &g_gate),
                    (5, &g_up),
                ],
            ));
            b.extend(run_back(&lg, &g_gate, &g_n));
            b.extend(run_back(&lu, &g_up, &g_part));
            b.push(gpu.kernel(&add, quads(h), &[&g_n, &g_part]));
            b.push(gpu.kernel(&norm_back, one, &[&norm_h, &middle, &norm2, &g_n]));
            b.push(gpu.kernel(&add, quads(h), &[&g, &g_n]));
            b.extend(run_back(&lo, &g, &g_mixed));
            b.push(gpu.kernel_at(
                &scores,
                per_pair,
                &[
                    (0, &step),
                    (1, &attend_op),
                    (2, &q),
                    (3, &k),
                    (4, &v),
                    (5, &g_mixed),
                    (6, &w_all),
                    (7, &ds_all),
                ],
            ));
            b.push(gpu.kernel_at(
                &to_query,
                per_pair,
                &[
                    (0, &step),
                    (1, &attend_op),
                    (3, &k),
                    (7, &ds_all),
                    (8, &g_q),
                ],
            ));
            b.push(gpu.kernel_at(
                &to_memory,
                Shape::Wide(kv_heads as u32),
                &[
                    (0, &step),
                    (1, &attend_op),
                    (2, &q),
                    (5, &g_mixed),
                    (6, &w_all),
                    (7, &ds_all),
                    (9, &g_k),
                    (10, &g_v),
                ],
            ));
            b.push(gpu.kernel(&unrotate_q, one, &[&d_op, &angles, &g_q]));
            b.push(gpu.kernel(&unrotate_k, one, &[&d_op, &angles, &g_k]));
            // An added constant changes no gradient, so only a norm has a step here.
            if l.head_norms.is_some() {
                b.push(gpu.kernel(
                    &norm_back,
                    Shape::Rows(heads as u32),
                    &[&norm_d, &q_raw, &q_norm, &g_q],
                ));
                b.push(gpu.kernel(
                    &norm_back,
                    Shape::Rows(kv_heads as u32),
                    &[&norm_d, &k_raw, &k_norm, &g_k],
                ));
            }
            b.extend(run_back(&lq, &g_q, &g_n));
            b.extend(run_back(&lk, &g_k, &g_part));
            b.push(gpu.kernel(&add, quads(h), &[&g_n, &g_part]));
            b.extend(run_back(&lv, &g_v, &g_part));
            b.push(gpu.kernel(&add, quads(h), &[&g_n, &g_part]));
            b.push(gpu.kernel(&norm_back, one, &[&norm_h, &x, &norm1, &g_n]));
            b.push(gpu.kernel(&add, quads(h), &[&g, &g_n]));
            backward.push(b);
            x = next;
            gpu.queue.submit([]);
            gpu.settle().await?;
        }
        backward.reverse();

        let final_norm = vector(&model.norm);
        let normed = gpu.buffer(n * h, store | Use::COPY_SRC);
        forward.push(gpu.kernel(&norm, one, &[&norm_h, &x, &final_norm, &normed]));
        backward.insert(
            0,
            vec![gpu.kernel(&norm_back, one, &[&norm_h, &x, &final_norm, &g])],
        );

        let slice = gpu.buffer(ANSWERS * h, store | Use::COPY_DST);
        let slice_g = gpu.buffer(ANSWERS * h, store | Use::COPY_SRC);
        let logits = gpu.buffer(ANSWERS * vocab, store);
        let targets = gpu.buffer(n, store | Use::COPY_DST);
        let losses = gpu.buffer(n, store | Use::COPY_SRC);
        let before = gpu.buffer(n * h, store | Use::COPY_SRC | Use::COPY_DST);
        let before_slice = gpu.buffer(ANSWERS * h, store | Use::COPY_DST);
        let before_logits = gpu.buffer(ANSWERS * vocab, store);
        // Only add-ons use the small dense kernel.
        let base = forward.iter().filter(|k| k.pipeline != contract);
        let untrained: Vec<Kernel> = base.cloned().collect();
        let (matmul, matmul_back, head) = frozen(&model.head);
        let keep = plain(include_str!("keep.wgsl"), "main");
        let head_op = gpu.op([h as u32, vocab as u32, 0, 0]);
        let vocab_op = gpu.op([vocab as u32, 0, 0, 0]);
        let read_head = |from: &wgpu::Buffer, to: &wgpu::Buffer| {
            gpu.kernel(matmul, wide(vocab), &[&step, &head_op, from, &head, to])
        };
        let head_back = gpu.kernel(
            matmul_back,
            Shape::Wide((h as u32 / 8).div_ceil(64)),
            &[&head_op, &logits, &head, &slice_g],
        );
        let score = vec![
            read_head(&slice, &logits),
            gpu.kernel(
                &score_loss,
                one,
                &[&vocab_op, &tune, &targets, &logits, &losses],
            ),
            head_back.clone(),
        ];
        let stay = vec![
            read_head(&slice, &logits),
            read_head(&before_slice, &before_logits),
            gpu.kernel(
                &keep,
                one,
                &[&vocab_op, &tune, &before_logits, &logits, &losses],
            ),
            head_back,
        ];
        let floats: usize = adapter.parts().iter().map(|p| p.len()).sum();
        let readback = gpu.buffer(floats.max(n), Use::MAP_READ | Use::COPY_DST);
        gpu.queue.submit([]);
        gpu.settle().await?;
        if let Some(e) = invalid.pop().await {
            return Err(anyhow!("graphics card setup failed: {e}"));
        }
        if memory.pop().await.is_some() {
            return Err(anyhow!(
                "not enough graphics memory for training; try shorter examples"
            ));
        }
        Ok(Self {
            adapter_name,
            gpu,
            max_tokens,
            step,
            tune,
            targets,
            losses,
            inputs,
            normed,
            slice,
            slice_g,
            before,
            before_slice,
            g,
            forward,
            untrained,
            score,
            stay,
            backward,
            weights,
            grads,
            readback,
        })
    }

    async fn read(&self, floats: usize) -> Result<Vec<f32>> {
        self.gpu.read(&self.readback, ..4 * floats as u64).await
    }

    fn submit(&self, build: impl FnOnce(&mut wgpu::CommandEncoder)) {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        build(&mut enc);
        self.gpu.queue.submit([enc.finish()]);
    }

    fn upload(&self, adapter: &Adapter) {
        for (buffer, part) in self.weights.iter().zip(adapter.parts()) {
            let queue = &self.gpu.queue;
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(part));
        }
    }

    fn set_count(&self, n: usize) {
        let words = [0, n as u32, 0, 0];
        let queue = &self.gpu.queue;
        queue.write_buffer(&self.step, 0, bytemuck::cast_slice(&words));
    }

    /// Reads an example and scores its answer, leaving the gradient at the
    /// final hidden states in `g`.
    fn score(&self, model: &Model, e: &Example, weight: f32, stay: bool) {
        let queue = &self.gpu.queue;
        let row = 4 * model.config.hidden_size as u64;
        let n = e.tokens.len() - 1;
        let x: Vec<f32> = e.tokens[..n]
            .iter()
            .flat_map(|t| model.embed.row(*t as usize))
            .collect();
        queue.write_buffer(&self.inputs, 0, bytemuck::cast_slice(&x));
        let wanted = &e.tokens[e.answer_from..];
        queue.write_buffer(&self.targets, 0, bytemuck::cast_slice(wanted));
        self.set_count(n);
        if stay {
            self.submit(|enc| {
                run_all(enc, &self.untrained, n);
                enc.copy_buffer_to_buffer(&self.normed, 0, &self.before, 0, n as u64 * row);
            });
        }
        self.submit(|enc| {
            run_all(enc, &self.forward, n);
            enc.clear_buffer(&self.g, 0, None);
        });
        for first in (0..wanted.len()).step_by(ANSWERS) {
            let count = ANSWERS.min(wanted.len() - first);
            let at = (e.answer_from - 1 + first) as u64 * row;
            let size = count as u64 * row;
            self.set_count(count);
            let tune = [first as u32, weight.to_bits(), 0, 0];
            queue.write_buffer(&self.tune, 0, bytemuck::cast_slice(&tune));
            self.submit(|enc| {
                enc.copy_buffer_to_buffer(&self.normed, at, &self.slice, 0, size);
                enc.copy_buffer_to_buffer(&self.before, at, &self.before_slice, 0, size);
                run_all(enc, if stay { &self.stay } else { &self.score }, count);
                enc.copy_buffer_to_buffer(&self.slice_g, 0, &self.g, at, size);
            });
        }
    }

    /// Loss of the example scored last, summed over its answer.
    async fn total(&self, e: &Example) -> Result<f64> {
        let answers = e.tokens.len() - e.answer_from;
        self.submit(|enc| {
            enc.copy_buffer_to_buffer(&self.losses, 0, &self.readback, 0, 4 * answers as u64);
        });
        Ok(self
            .read(answers)
            .await?
            .iter()
            .map(|v| f64::from(*v))
            .sum())
    }

    fn check(&self, model: &Model, examples: &[Example]) -> Result<usize> {
        ensure!(
            examples.iter().all(|e| e.tokens.len() <= self.max_tokens),
            "a training example is longer than the {} tokens set aside",
            self.max_tokens
        );
        learned(model, examples)
    }

    /// Same result as `crate::train::losses`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn losses(
        &self,
        model: &Model,
        adapter: &Adapter,
        examples: &[Example],
    ) -> Result<Vec<f32>> {
        pollster::block_on(self.losses_later(model, adapter, examples))
    }

    /// Like `losses`, for where waiting is not allowed.
    pub async fn losses_later(
        &self,
        model: &Model,
        adapter: &Adapter,
        examples: &[Example],
    ) -> Result<Vec<f32>> {
        self.check(model, examples)?;
        self.upload(adapter);
        let mut all = Vec::with_capacity(examples.len());
        for e in examples {
            self.score(model, e, 1.0, false);
            all.push((self.total(e).await? / (e.tokens.len() - e.answer_from) as f64) as f32);
        }
        Ok(all)
    }

    /// Same result as `crate::train::gradients`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn gradients(
        &self,
        model: &Model,
        adapter: &Adapter,
        batch: &[Example],
        keep: &[Example],
    ) -> Result<Slope> {
        pollster::block_on(self.gradients_later(model, adapter, batch, keep))
    }

    /// The mean loss of these examples, each pulling at the gradients.
    async fn mean(&self, model: &Model, examples: &[Example], stay: bool) -> Result<f32> {
        let count = self.check(model, examples)?;
        let mut total = 0f64;
        for e in examples {
            self.score(model, e, 1.0 / count as f32, stay);
            let n = e.tokens.len() - 1;
            self.set_count(n);
            // One submission per layer keeps each well under the time limit
            // some systems put on graphics work.
            for layer in &self.backward {
                self.submit(|enc| run_all(enc, layer, n));
            }
            total += self.total(e).await?;
        }
        Ok((total / count as f64) as f32)
    }

    /// Like `gradients`, for where waiting is not allowed.
    pub async fn gradients_later(
        &self,
        model: &Model,
        adapter: &Adapter,
        batch: &[Example],
        keep: &[Example],
    ) -> Result<Slope> {
        self.upload(adapter);
        self.submit(|enc| {
            for g in &self.grads {
                enc.clear_buffer(g, 0, None);
            }
        });
        let loss = self.mean(model, batch, false).await?;
        let drift = if keep.is_empty() {
            0.0
        } else {
            self.mean(model, keep, true).await?
        };
        let mut grads = adapter.zeros_like();
        let mut floats = 0;
        self.submit(|enc| {
            for (buffer, part) in self.grads.iter().zip(adapter.parts()) {
                let size = 4 * part.len() as u64;
                enc.copy_buffer_to_buffer(buffer, 0, &self.readback, 4 * floats as u64, size);
                floats += part.len();
            }
        });
        let flat = self.read(floats).await?;
        let mut rest = flat.as_slice();
        for part in grads.parts_mut() {
            let (head, tail) = rest.split_at(part.len());
            part.copy_from_slice(head);
            rest = tail;
        }
        Ok(Slope { loss, drift, grads })
    }
}
