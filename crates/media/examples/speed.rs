use media::ops::Linear;
use std::time::Instant;
fn main() {
    for (rows, cols, n) in [(1024, 1024, 256), (3072, 3072, 1536), (512, 4608, 1024)] {
        let l = Linear::new(rows, cols, &vec![0.5; rows * cols], None);
        let x = vec![0.25f32; n * cols];
        let mut out = vec![0f32; n * rows];
        let flops = 2.0 * (rows * cols * n) as f64 / 1e9;
        let t = Instant::now();
        l.run_alone(&x, &mut out);
        let one = flops / t.elapsed().as_secs_f64();
        let t = Instant::now();
        for _ in 0..3 {
            std::hint::black_box(l.run(&x));
        }
        println!(
            "{rows}x{cols}x{n}: one {one:.0} GFLOP/s, all {:.0}",
            3.0 * flops / t.elapsed().as_secs_f64()
        );
    }
}
