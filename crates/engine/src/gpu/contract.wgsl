// out[y, x] = keep * out[y, x] + scale * sum over k of
//             p[k*pk + y*py + x*px] * q[k*qk + y*qy + x*qx]
// One kernel for every small dense product an add-on needs, both directions.
struct Op {
    width: u32, terms: u32, scale: f32, keep: f32, // terms 0 means one per token
    pk: u32, py: u32, px: u32, to_cache: u32,
    qk: u32, qy: u32, qx: u32, unused: u32,
}
struct Step { start: u32, count: u32 }
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> p: array<f32>;
@group(0) @binding(3) var<storage, read> q: array<f32>;
@group(0) @binding(4) var<storage, read_write> out: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let x = id.x;
    let y = id.y;
    if (x >= op.width) { return; }
    let terms = select(op.terms, step.count, op.terms == 0u);
    var i = y * op.py + x * op.px;
    var j = y * op.qy + x * op.qx;
    var s = 0.0;
    for (var k = 0u; k < terms; k++) {
        s += p[i] * q[j];
        i += op.pk;
        j += op.qk;
    }
    let at = (y + select(0u, step.start, op.to_cache == 1u)) * op.width + x;
    out[at] = op.keep * out[at] + op.scale * s;
}
