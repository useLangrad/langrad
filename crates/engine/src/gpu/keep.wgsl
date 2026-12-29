// How far each row of scores has moved from the untrained model's row, as the
// Kullback-Leibler divergence, and its gradient written over the scores.
struct Op { vocab: u32, unused0: u32, unused1: u32, unused2: u32 }
struct Tune { first: u32, weight: f32 }
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<uniform> tune: Tune;
@group(0) @binding(2) var<storage, read> before: array<f32>;
@group(0) @binding(3) var<storage, read_write> scores: array<f32>;
@group(0) @binding(4) var<storage, read_write> losses: array<f32>;
const LANES = 128u;
var<workgroup> part: array<vec2<f32>, LANES>;

// x is the untrained model, y the one in training.
fn both(i: u32) -> vec2<f32> { return vec2<f32>(before[i], scores[i]); }

@compute @workgroup_size(LANES)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let base = group.x * op.vocab;
    let end = base + op.vocab;
    var top = vec2<f32>(-1e30);
    for (var i = base + lane; i < end; i += LANES) { top = max(top, both(i)); }
    part[lane] = top;
    workgroupBarrier();
    top = vec2<f32>(-1e30);
    for (var l = 0u; l < LANES; l++) { top = max(top, part[l]); }
    workgroupBarrier();
    var sum = vec2<f32>(0.0);
    for (var i = base + lane; i < end; i += LANES) {
        sum += exp(max(both(i) - top, vec2<f32>(-80.0)));
    }
    part[lane] = sum;
    workgroupBarrier();
    sum = vec2<f32>(0.0);
    for (var l = 0u; l < LANES; l++) { sum += part[l]; }
    workgroupBarrier();
    let rest = log(sum);
    var moved = 0.0;
    for (var i = base + lane; i < end; i += LANES) {
        let logs = max(both(i) - top, vec2<f32>(-80.0)) - rest;
        let p = exp(logs);
        moved += p.x * (logs.x - logs.y);
        scores[i] = (p.y - p.x) * tune.weight;
    }
    part[lane] = vec2<f32>(moved, 0.0);
    workgroupBarrier();
    if (lane == 0u) {
        var all = 0.0;
        for (var l = 0u; l < LANES; l++) { all += part[l].x; }
        losses[tune.first + group.x] = all;
    }
}
