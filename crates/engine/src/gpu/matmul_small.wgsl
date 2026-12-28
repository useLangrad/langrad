// y[token, row] = sum over col of w[row, col] * x[token, col]
// Weights in 8 or 4 bits, in blocks of 32 with one scale each. `w` holds the
// codes of the whole matrix, then the scales as f32.
struct Op { cols: u32, rows: u32, to_cache: u32, unused: u32 }
struct Step { start: u32, count: u32 }
override BITS: u32;
@group(0) @binding(0) var<uniform> step: Step;
@group(0) @binding(1) var<uniform> op: Op;
@group(0) @binding(2) var<storage, read> x: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> w: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> y: array<f32>;

fn bytes(v: u32) -> vec4<f32> {
    return vec4<f32>(bitcast<vec4<i32>>(vec4<u32>(v) << vec4<u32>(24u, 16u, 8u, 0u)) >> vec4<u32>(24u));
}
fn nibbles(v: u32, first: u32) -> vec4<f32> {
    let codes = (vec4<u32>(v) >> (vec4<u32>(0u, 8u, 16u, 24u) + first)) & vec4<u32>(15u);
    return vec4<f32>(codes) - 8.0;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let row = id.x;
    let token = id.y;
    if (row >= op.rows) { return; }
    let blocks = op.cols / 32u;
    let size = BITS / 4u;
    let scales = op.rows * blocks * size;
    var acc = vec4<f32>(0.0);
    for (var b = 0u; b < blocks; b++) {
        let block = row * blocks + b;
        let xi = (token * blocks + b) * 8u;
        var sum = vec4<f32>(0.0);
        if (BITS == 8u) {
            let p = w[2u * block];
            let q = w[2u * block + 1u];
            for (var k = 0u; k < 4u; k++) {
                sum += bytes(p[k]) * x[xi + k] + bytes(q[k]) * x[xi + k + 4u];
            }
        } else {
            let p = w[block];
            for (var k = 0u; k < 4u; k++) {
                sum += nibbles(p[k], 0u) * x[xi + k] + nibbles(p[k], 4u) * x[xi + k + 4u];
            }
        }
        acc += bitcast<f32>(w[scales + block / 4u][block % 4u]) * sum;
    }
    let base = select(0u, step.start, op.to_cache == 1u);
    y[(base + token) * op.rows + row] = acc.x + acc.y + acc.z + acc.w;
}
