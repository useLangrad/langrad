// add:  a += b        swish: a = silu(a) * b
@group(0) @binding(0) var<storage, read_write> a: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> b: array<vec4<f32>>;
override WIDTH: u32; // vec4s per token

@compute @workgroup_size(64)
fn add(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= WIDTH) { return; }
    let i = id.y * WIDTH + id.x;
    a[i] += b[i];
}

@compute @workgroup_size(64)
fn swish(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= WIDTH) { return; }
    let i = id.y * WIDTH + id.x;
    // Clamped because exp overflow is undefined in WGSL; silu(-80) is 0 anyway.
    a[i] = a[i] / (1.0 + exp(min(-a[i], vec4<f32>(80.0)))) * b[i];
}
