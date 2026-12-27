// y[token, row] = sum over col of w[row, col] * x[token, col]
// Weights are bfloat16, two per u32, widened exactly by shifting.
struct Op { cols: u32, rows: u32, to_cache: u32, unused: u32 }
struct Step { start: u32, count: u32 }
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> x: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> w: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> y: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let row = id.x;
    let token = id.y;
    if (row >= op.rows) { return; }
    let n = op.cols / 8u;
    let wi = row * n;
    let xi = token * n * 2u;
    var acc = vec4<f32>(0.0);
    for (var c = 0u; c < n; c++) {
        let p = w[wi + c];
        let lo = bitcast<vec4<f32>>(p << vec4<u32>(16u));
        let hi = bitcast<vec4<f32>>(p & vec4<u32>(0xffff0000u));
        acc += vec4<f32>(lo.x, hi.x, lo.y, hi.y) * x[xi + 2u * c]
             + vec4<f32>(lo.z, hi.z, lo.w, hi.w) * x[xi + 2u * c + 1u];
    }
    let base = select(0u, step.start, op.to_cache == 1u);
    y[(base + token) * op.rows + row] = acc.x + acc.y + acc.z + acc.w;
}
