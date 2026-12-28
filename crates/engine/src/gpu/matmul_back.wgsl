// dx[token, col] = sum over row of g[token, row] * w[row, col]
struct Op { cols: u32, rows: u32, unused0: u32, unused1: u32 }
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<storage, read> g: array<f32>;
@group(0) @binding(2) var<storage, read> w: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read_write> dx: array<vec4<f32>>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = op.cols / 8u;
    if (id.x >= n) { return; }
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    let row = id.y * op.rows;
    for (var r = 0u; r < op.rows; r++) {
        let p = w[r * n + id.x];
        let lo = bitcast<vec4<f32>>(p << vec4<u32>(16u));
        let hi = bitcast<vec4<f32>>(p & vec4<u32>(0xffff0000u));
        let s = g[row + r];
        a += s * vec4<f32>(lo.x, hi.x, lo.y, hi.y);
        b += s * vec4<f32>(lo.z, hi.z, lo.w, hi.w);
    }
    let at = (id.y * n + id.x) * 2u;
    dx[at] = a;
    dx[at + 1u] = b;
}
