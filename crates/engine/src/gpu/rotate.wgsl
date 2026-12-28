// Per-head RMS norm, for models that have one, then rotary position encoding.
// Without the norm, `weight` holds constants to add instead, or zeros.
struct Op { head_dim: u32, heads: u32, to_cache: u32, eps: f32 }
struct Step { start: u32, count: u32 }
override HEADS: u32;
override NORMED: bool = true;
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> src: array<f32>;
@group(0) @binding(3) var<storage, read> weight: array<f32>;
@group(0) @binding(4) var<storage, read> angles: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read_write> dst: array<f32>;

@compute @workgroup_size(HEADS)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) head: u32) {
    let token = group.x;
    let d = op.head_dim;
    let from_ = (token * op.heads + head) * d;
    let to_ = from_ + select(0u, step.start * op.heads * d, op.to_cache == 1u);
    var scale = 1.0;
    if (NORMED) {
        var s = 0.0;
        for (var i = 0u; i < d; i++) { s += src[from_ + i] * src[from_ + i]; }
        scale = inverseSqrt(s / f32(d) + op.eps);
    }
    let h = d / 2u;
    for (var i = 0u; i < h; i++) {
        let t = angles[(step.start + token) * h + i];
        var a = src[from_ + i];
        var b = src[from_ + h + i];
        if (NORMED) {
            a *= scale * weight[i];
            b *= scale * weight[h + i];
        } else {
            a += weight[head * d + i];
            b += weight[head * d + h + i];
        }
        dst[to_ + i] = a * t.x - b * t.y;
        dst[to_ + h + i] = b * t.x + a * t.y;
    }
}
