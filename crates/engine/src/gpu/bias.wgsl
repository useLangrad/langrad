// y[token] += b, for the token rows of this step.
struct Op { width: u32, to_cache: u32, unused0: u32, unused1: u32 }
struct Step { start: u32, count: u32 }
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> b: array<f32>;
@group(0) @binding(3) var<storage, read_write> y: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= op.width) { return; }
    let base = select(0u, step.start, op.to_cache == 1u);
    y[(base + id.y) * op.width + id.x] += b[id.x];
}
