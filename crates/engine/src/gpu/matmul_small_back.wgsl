// dx[token, col] = sum over row of g[token, row] * w[row, col]
// Weights in 8 or 4 bits, laid out as in matmul_small.wgsl. Each lane computes
// 8 neighbouring columns, a quarter of a block.
struct Op { cols: u32, rows: u32, unused0: u32, unused1: u32 }
override BITS: u32;
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<storage, read> g: array<f32>;
@group(0) @binding(2) var<storage, read> w: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read_write> dx: array<vec4<f32>>;

fn bytes(v: u32) -> vec4<f32> {
    return vec4<f32>(bitcast<vec4<i32>>(vec4<u32>(v) << vec4<u32>(24u, 16u, 8u, 0u)) >> vec4<u32>(24u));
}
fn nibbles(v: u32, first: u32) -> vec4<f32> {
    let codes = (vec4<u32>(v) >> (vec4<u32>(0u, 8u, 16u, 24u) + first)) & vec4<u32>(15u);
    return vec4<f32>(codes) - 8.0;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = op.cols / 8u;
    if (id.x >= n) { return; }
    let blocks = op.cols / 32u;
    let size = BITS / 4u;
    let scales = op.rows * blocks * size;
    let quarter = id.x % 4u;
    let word = 2u * (quarter % 2u);
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    let row = id.y * op.rows;
    for (var r = 0u; r < op.rows; r++) {
        let block = r * blocks + id.x / 4u;
        let s = g[row + r] * bitcast<f32>(w[scales + block / 4u][block % 4u]);
        if (BITS == 8u) {
            let p = w[2u * block + quarter / 2u];
            a += s * bytes(p[word]);
            b += s * bytes(p[word + 1u]);
        } else {
            let p = w[block];
            let half = 4u * (quarter / 2u);
            a += s * nibbles(p[word], half);
            b += s * nibbles(p[word + 1u], half);
        }
    }
    let at = (id.y * n + id.x) * 2u;
    dx[at] = a;
    dx[at + 1u] = b;
}
