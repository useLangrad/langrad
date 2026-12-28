// plus:  c = a + b
// swish: c = silu(a) * b
// back:  with g the gradient of silu(a) * b, da = g * b * silu'(a), db = g * silu(a)
override WIDTH: u32; // vec4s per token
@group(0) @binding(0) var<storage, read> a: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> b: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> c: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> g: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> da: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> db: array<vec4<f32>>;

fn sigmoid(v: vec4<f32>) -> vec4<f32> {
    return 1.0 / (1.0 + exp(min(-v, vec4<f32>(80.0))));
}

@compute @workgroup_size(64)
fn plus(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= WIDTH) { return; }
    let i = id.y * WIDTH + id.x;
    c[i] = a[i] + b[i];
}

@compute @workgroup_size(64)
fn swish(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= WIDTH) { return; }
    let i = id.y * WIDTH + id.x;
    c[i] = a[i] * sigmoid(a[i]) * b[i];
}

@compute @workgroup_size(64)
fn back(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= WIDTH) { return; }
    let i = id.y * WIDTH + id.x;
    let s = sigmoid(a[i]);
    da[i] = g[i] * b[i] * (s + a[i] * s * (1.0 - s));
    db[i] = g[i] * a[i] * s;
}
