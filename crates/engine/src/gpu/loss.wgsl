// Cross-entropy of each row, and its gradient written over the scores.
struct Op { vocab: u32, unused0: u32, unused1: u32, unused2: u32 }
struct Tune { first: u32, weight: f32 }
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<uniform> tune: Tune;
@group(0) @binding(2) var<storage, read> targets: array<u32>;
@group(0) @binding(3) var<storage, read_write> scores: array<f32>;
@group(0) @binding(4) var<storage, read_write> losses: array<f32>;
const LANES = 128u;
var<workgroup> part: array<f32, LANES>;

@compute @workgroup_size(LANES)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let base = group.x * op.vocab;
    let want = base + targets[tune.first + group.x];
    let end = base + op.vocab;
    var top = -1e30;
    for (var i = base + lane; i < end; i += LANES) { top = max(top, scores[i]); }
    part[lane] = top;
    workgroupBarrier();
    top = -1e30;
    for (var l = 0u; l < LANES; l++) { top = max(top, part[l]); }
    let target_score = scores[want];
    workgroupBarrier();
    var sum = 0.0;
    for (var i = base + lane; i < end; i += LANES) {
        let e = exp(max(scores[i] - top, -80.0));
        scores[i] = e;
        sum += e;
    }
    part[lane] = sum;
    workgroupBarrier();
    sum = 0.0;
    for (var l = 0u; l < LANES; l++) { sum += part[l]; }
    for (var i = base + lane; i < end; i += LANES) {
        scores[i] = (scores[i] / sum - select(0.0, 1.0, i == want)) * tune.weight;
    }
    if (lane == 0u) { losses[tune.first + group.x] = log(sum) - (target_score - top); }
}
