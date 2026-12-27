// dst[token] = rms_norm(src[token]) * weight. One workgroup per token.
struct Op { width: u32, eps: f32, unused0: u32, unused1: u32 }
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<storage, read> src: array<f32>;
@group(0) @binding(2) var<storage, read> weight: array<f32>;
@group(0) @binding(3) var<storage, read_write> dst: array<f32>;
const LANES = 64u;
var<workgroup> part: array<f32, LANES>;

@compute @workgroup_size(LANES)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let base = group.x * op.width;
    var s = 0.0;
    for (var i = lane; i < op.width; i += LANES) { s += src[base + i] * src[base + i]; }
    part[lane] = s;
    workgroupBarrier();
    var total = 0.0;
    for (var i = 0u; i < LANES; i++) { total += part[i]; }
    let scale = inverseSqrt(total / f32(op.width) + op.eps);
    for (var i = lane; i < op.width; i += LANES) { dst[base + i] = src[base + i] * scale * weight[i]; }
}
