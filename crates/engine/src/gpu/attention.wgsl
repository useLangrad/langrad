// Softmax attention over every position up to and including this token.
// One workgroup per token and head. Each lane handles every 32nd position and
// keeps a running softmax, rescaled whenever it meets a larger score; the lanes
// are then merged against the overall largest score.
struct Op { head_dim: u32, heads: u32, kv_heads: u32, unused: u32 }
struct Step { start: u32, count: u32 }
override QUARTER: u32; // head_dim / 4
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> q: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> keys: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> values: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> dst: array<vec4<f32>>;
const LANES = 32u;
const LOWEST = -1e30;
var<workgroup> acc: array<vec4<f32>, LANES * QUARTER>;
var<workgroup> tops: array<f32, LANES>;
var<workgroup> sums: array<f32, LANES>;

@compute @workgroup_size(LANES)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let head = group.x;
    let token = group.y;
    let at = (token * op.heads + head) * QUARTER;
    let mine = lane * QUARTER;
    let kv = head / (op.heads / op.kv_heads);
    let scale = inverseSqrt(f32(op.head_dim));
    var top = LOWEST;
    var sum = 0.0;
    for (var p = lane; p <= step.start + token; p += LANES) {
        let k = (p * op.kv_heads + kv) * QUARTER;
        var s = 0.0;
        for (var i = 0u; i < QUARTER; i++) { s += dot(q[at + i], keys[k + i]); }
        s *= scale;
        var keep = 1.0;
        if (s > top) { keep = exp(max(top - s, -80.0)); top = s; }
        let weight = exp(max(s - top, -80.0));
        sum = sum * keep + weight;
        for (var i = 0u; i < QUARTER; i++) {
            acc[mine + i] = acc[mine + i] * keep + weight * values[k + i];
        }
    }
    tops[lane] = top;
    sums[lane] = sum;
    workgroupBarrier();
    var best = LOWEST;
    for (var l = 0u; l < LANES; l++) { best = max(best, tops[l]); }
    var total = 0.0;
    for (var l = 0u; l < LANES; l++) { total += sums[l] * exp(max(tops[l] - best, -80.0)); }
    for (var i = lane; i < QUARTER; i += LANES) {
        var v = vec4<f32>(0.0);
        for (var l = 0u; l < LANES; l++) {
            v += acc[l * QUARTER + i] * exp(max(tops[l] - best, -80.0));
        }
        dst[at + i] = v / total;
    }
}
