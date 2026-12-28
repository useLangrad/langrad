// Gradient through dst = rms_norm(x) * weight, in place. One workgroup per row.
struct Op { width: u32, eps: f32, unused0: u32, unused1: u32 }
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> weight: array<f32>;
@group(0) @binding(3) var<storage, read_write> g: array<f32>;
const LANES = 64u;
var<workgroup> part: array<vec2<f32>, LANES>;

@compute @workgroup_size(LANES)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let base = group.x * op.width;
    var s = vec2<f32>(0.0);
    for (var i = lane; i < op.width; i += LANES) {
        let v = x[base + i];
        s += vec2<f32>(v * v, g[base + i] * weight[i] * v);
    }
    part[lane] = s;
    workgroupBarrier();
    var total = vec2<f32>(0.0);
    for (var i = 0u; i < LANES; i++) { total += part[i]; }
    let d = f32(op.width);
    let scale = inverseSqrt(total.x / d + op.eps);
    let pull = total.y * scale * scale * scale / d;
    for (var i = lane; i < op.width; i += LANES) {
        g[base + i] = g[base + i] * weight[i] * scale - x[base + i] * pull;
    }
}
