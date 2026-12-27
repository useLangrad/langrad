//! Token selection. The same seed always gives the same text.

#[derive(Clone, Copy, Debug)]
pub struct SamplerConfig {
    /// 0 picks the most likely token every time.
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: usize,
    pub seed: u64,
}

pub struct Sampler {
    config: SamplerConfig,
    state: u64,
}

impl Sampler {
    pub fn new(config: SamplerConfig) -> Self {
        Self {
            config,
            state: config.seed,
        }
    }

    /// SplitMix64, scaled to [0, 1).
    fn next(&mut self) -> f32 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn pick(&mut self, logits: &[f32]) -> u32 {
        let mut order: Vec<u32> = (0..logits.len() as u32).collect();
        let by_logit = |a: &u32, b: &u32| {
            logits[*b as usize]
                .total_cmp(&logits[*a as usize])
                .then(a.cmp(b))
        };
        if self.config.temperature <= 0.0 {
            return order.into_iter().min_by(by_logit).unwrap_or(0);
        }
        let k = self.config.top_k.clamp(1, order.len());
        if k < order.len() {
            order.select_nth_unstable_by(k, by_logit);
            order.truncate(k);
        }
        order.sort_unstable_by(by_logit);
        let top = logits[order[0] as usize];
        let mut p: Vec<f32> = order
            .iter()
            .map(|i| ((logits[*i as usize] - top) / self.config.temperature).exp())
            .collect();
        let total: f32 = p.iter().sum();
        let mut kept = 0.0;
        let mut n = 0;
        while n < p.len() && (n == 0 || kept < self.config.top_p * total) {
            kept += p[n];
            n += 1;
        }
        p.truncate(n);
        let mut r = self.next() * kept;
        for (i, p) in p.iter().enumerate() {
            r -= p;
            if r < 0.0 {
                return order[i];
            }
        }
        order[n - 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampler(temperature: f32, top_p: f32, top_k: usize, seed: u64) -> Sampler {
        Sampler::new(SamplerConfig {
            temperature,
            top_p,
            top_k,
            seed,
        })
    }

    #[test]
    fn greedy_takes_the_maximum() {
        assert_eq!(sampler(0.0, 1.0, 0, 1).pick(&[0.1, 3.0, -2.0]), 1);
    }

    #[test]
    fn limits_exclude_unlikely_tokens() {
        let logits = [5.0, 4.9, -10.0, 4.8];
        let mut k = sampler(1.0, 1.0, 2, 7);
        let mut p = sampler(1.0, 0.3, 4, 7);
        for _ in 0..500 {
            assert!(k.pick(&logits) < 2);
            assert_eq!(p.pick(&logits), 0);
        }
    }

    #[test]
    fn same_seed_same_choices() {
        let run = |seed| {
            let mut s = sampler(1.0, 1.0, 8, seed);
            (0..32).map(|_| s.pick(&[1.0; 8])).collect::<Vec<_>>()
        };
        assert_eq!(run(3), run(3));
        assert_ne!(run(3), run(4));
    }
}
