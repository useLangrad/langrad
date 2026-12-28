// Gradient of attention in three passes.
// scores:    w[t, head, p] and ds[t, head, p] = w * (v_p . g - mean) / sqrt(d)
// to_query:  dq[t, head] = sum over p of ds * k_p
// to_memory: dk[p] and dv[p], summed over later tokens and the heads sharing p
struct Op { head_dim: u32, heads: u32, kv_heads: u32, unused: u32 }
struct Step { start: u32, count: u32 }
override QUARTER: u32; // head_dim / 4
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> q: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> k: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> v: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> g: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> w: array<f32>;
@group(0) @binding(7) var<storage, read_write> ds: array<f32>;
@group(0) @binding(8) var<storage, read_write> dq: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read_write> dk: array<vec4<f32>>;
@group(0) @binding(10) var<storage, read_write> dv: array<vec4<f32>>;
const LANES = 32u;
const LOWEST = -1e30;
var<workgroup> part: array<f32, LANES>;

@compute @workgroup_size(LANES)
fn scores(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let head = group.x;
    let token = group.y;
    let at = (token * op.heads + head) * QUARTER;
    let row = (token * op.heads + head) * step.count;
    let kv = head / (op.heads / op.kv_heads);
    let root = inverseSqrt(f32(op.head_dim));
    var top = LOWEST;
    for (var p = lane; p <= token; p += LANES) {
        let m = (p * op.kv_heads + kv) * QUARTER;
        var s = 0.0;
        for (var i = 0u; i < QUARTER; i++) { s += dot(q[at + i], k[m + i]); }
        w[row + p] = s * root;
        top = max(top, s * root);
    }
    part[lane] = top;
    workgroupBarrier();
    top = LOWEST;
    for (var l = 0u; l < LANES; l++) { top = max(top, part[l]); }
    workgroupBarrier();
    var sum = 0.0;
    for (var p = lane; p <= token; p += LANES) {
        let e = exp(max(w[row + p] - top, -80.0));
        w[row + p] = e;
        sum += e;
    }
    part[lane] = sum;
    workgroupBarrier();
    sum = 0.0;
    for (var l = 0u; l < LANES; l++) { sum += part[l]; }
    workgroupBarrier();
    var mean = 0.0;
    for (var p = lane; p <= token; p += LANES) {
        let m = (p * op.kv_heads + kv) * QUARTER;
        var pull = 0.0;
        for (var i = 0u; i < QUARTER; i++) { pull += dot(g[at + i], v[m + i]); }
        w[row + p] /= sum;
        ds[row + p] = pull;
        mean += w[row + p] * pull;
    }
    part[lane] = mean;
    workgroupBarrier();
    mean = 0.0;
    for (var l = 0u; l < LANES; l++) { mean += part[l]; }
    for (var p = lane; p <= token; p += LANES) {
        ds[row + p] = w[row + p] * (ds[row + p] - mean) * root;
    }
}

@compute @workgroup_size(QUARTER)
fn to_query(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    let head = group.x;
    let token = group.y;
    let row = (token * op.heads + head) * step.count;
    let kv = head / (op.heads / op.kv_heads);
    var s = vec4<f32>(0.0);
    for (var p = 0u; p <= token; p++) {
        s += ds[row + p] * k[(p * op.kv_heads + kv) * QUARTER + i];
    }
    dq[(token * op.heads + head) * QUARTER + i] = s;
}

@compute @workgroup_size(QUARTER)
fn to_memory(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) i: u32) {
    let kv = group.x;
    let p = group.y;
    let share = op.heads / op.kv_heads;
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    for (var t = p; t < step.count; t++) {
        for (var h = kv * share; h < (kv + 1u) * share; h++) {
            let row = t * op.heads + h;
            a += ds[row * step.count + p] * q[row * QUARTER + i];
            b += w[row * step.count + p] * g[row * QUARTER + i];
        }
    }
    dk[(p * op.kv_heads + kv) * QUARTER + i] = a;
    dv[(p * op.kv_heads + kv) * QUARTER + i] = b;
}
