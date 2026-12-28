// Undo the rotary position encoding, in place: its gradient is its inverse.
struct Op { head_dim: u32, unused0: u32, unused1: u32, unused2: u32 }
override HEADS: u32;
@group(0) @binding(0) var<uniform> op: Op;
@group(0) @binding(1) var<storage, read> angles: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> g: array<f32>;

@compute @workgroup_size(HEADS)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) head: u32) {
    let at = (group.x * HEADS + head) * op.head_dim;
    let h = op.head_dim / 2u;
    for (var i = 0u; i < h; i++) {
        let t = angles[group.x * h + i];
        let a = g[at + i];
        let b = g[at + h + i];
        g[at + i] = a * t.x + b * t.y;
        g[at + h + i] = b * t.x - a * t.y;
    }
}
