//! Quick lessons for small computers and web pages: only the last layers
//! learn. What the layers before them say about a lesson never changes, so it
//! is worked out once and every update afterwards is short.

use crate::{
    Model,
    adapter::Adapter,
    train::{Example, Pass, Settings, Slope, Step, learned, update},
};
use anyhow::{Result, ensure};

/// Pulls weaker than this are left out. They do not change what is learned,
/// and without them most of the vocabulary needs no work.
const FAINT: f32 = 1e-5;

struct Prepared {
    example: Example,
    /// What the first learning layer reads
    x: Vec<f32>,
}

pub struct Tail {
    from: usize,
    settings: Settings,
    adapter: Adapter,
    first: Adapter,
    second: Adapter,
    step: u64,
    lessons: Vec<Prepared>,
    losses: Vec<f32>,
    /// Ordinary conversations, with what the untrained model predicts there
    ordinary: Vec<(Prepared, Vec<f32>)>,
}

impl Tail {
    /// The last `layers` layers will learn. `start` continues an earlier
    /// add-on that was made with as many layers.
    pub fn new(
        model: &Model,
        layers: usize,
        settings: Settings,
        start: Option<Adapter>,
    ) -> Result<Self> {
        let all = model.config.num_hidden_layers;
        ensure!((1..=all).contains(&layers), "the model has {all} layers");
        let from = all - layers;
        let adapter = match start {
            Some(a) => {
                a.check(&model.config)?;
                let early = a.layers[..from].iter().flatten();
                ensure!(
                    early.flat_map(|l| &l.b).all(|v| *v == 0.0),
                    "this add-on changed earlier layers and cannot go on here"
                );
                a
            }
            None => Adapter::new(&model.config, settings.shape, settings.seed)?,
        };
        let zeros = adapter.zeros_like();
        Ok(Self {
            from,
            settings,
            adapter,
            first: zeros.clone(),
            second: zeros,
            step: 0,
            lessons: Vec::new(),
            losses: Vec::new(),
            ordinary: Vec::new(),
        })
    }

    fn prepare(&self, model: &Model, example: Example) -> Result<Prepared> {
        learned(model, std::slice::from_ref(&example))?;
        let untrained = self.adapter.zeros_like();
        let x = Pass::before(model, &untrained, &example, self.from);
        Ok(Prepared { example, x })
    }

    /// Something to learn. Takes about as long as reading it.
    pub fn add_lesson(&mut self, model: &Model, example: Example) -> Result<()> {
        let p = self.prepare(model, example)?;
        self.lessons.push(p);
        self.losses.push(f32::INFINITY);
        Ok(())
    }

    /// A conversation on which the model should stay as it is.
    pub fn add_ordinary(&mut self, model: &Model, example: Example) -> Result<()> {
        let p = self.prepare(model, example)?;
        let untrained = self.adapter.zeros_like();
        let pass = Pass::forward_from(model, &untrained, &p.example, self.from, p.x.clone());
        self.ordinary.push((p, pass.scores));
        Ok(())
    }

    /// Learn from the lesson that is known least, and hold one ordinary
    /// conversation in place.
    pub fn step(&mut self, model: &Model) -> Result<Step> {
        ensure!(!self.lessons.is_empty(), "there is nothing to learn");
        let worst = (0..self.lessons.len())
            .rev()
            .max_by(|a, b| self.losses[*a].total_cmp(&self.losses[*b]))
            .expect("checked above");
        let mut grads = self.adapter.zeros_like();
        let mut pass = self.run(model, &self.lessons[worst]);
        let count = pass.words(model);
        let loss = (pass.learn(&self.lessons[worst].example) / count as f64) as f32;
        pass.drop_faint(FAINT);
        pass.backward(model, &self.adapter, 1.0 / count as f32, &mut grads);
        let mut drift = 0.0;
        if !self.ordinary.is_empty() {
            let turn = self.step as usize % self.ordinary.len();
            let (p, before) = &self.ordinary[turn];
            let mut pass = self.run(model, p);
            let count = pass.words(model);
            drift = (pass.stay(before, model.config.vocab_size) / count as f64) as f32;
            pass.drop_faint(FAINT);
            pass.backward(model, &self.adapter, 1.0 / count as f32, &mut grads);
        }
        let slope = Slope { loss, drift, grads };
        let moments = (&mut self.first, &mut self.second);
        let number = self.step + 1;
        let step = update(&self.settings, number, slope, &mut self.adapter, moments)?;
        self.step = number;
        self.losses[worst] = loss;
        Ok(step)
    }

    /// Learn a little from all lessons at once. For many short lessons that
    /// should lead to a rule, not be learned by heart.
    pub fn step_all(&mut self, model: &Model) -> Result<Step> {
        ensure!(!self.lessons.is_empty(), "there is nothing to learn");
        let mut grads = self.adapter.zeros_like();
        let mut total = 0.0;
        for i in 0..self.lessons.len() {
            let mut pass = self.run(model, &self.lessons[i]);
            let count = pass.words(model);
            self.losses[i] = (pass.learn(&self.lessons[i].example) / count as f64) as f32;
            total += self.losses[i];
            pass.drop_faint(FAINT);
            let share = 1.0 / (count * self.lessons.len()) as f32;
            pass.backward(model, &self.adapter, share, &mut grads);
        }
        let loss = total / self.lessons.len() as f32;
        let slope = Slope {
            loss,
            drift: 0.0,
            grads,
        };
        let moments = (&mut self.first, &mut self.second);
        let number = self.step + 1;
        let step = update(&self.settings, number, slope, &mut self.adapter, moments)?;
        self.step = number;
        Ok(step)
    }

    /// How unexpected this answer is to the model with what it learned so
    /// far, over all its words. The lower, the more it would say it.
    pub fn surprise(&self, model: &Model, example: Example) -> Result<f32> {
        let p = self.prepare(model, example)?;
        Ok(self.run(model, &p).learn(&p.example) as f32)
    }

    fn run(&self, model: &Model, p: &Prepared) -> Pass {
        Pass::forward_from(model, &self.adapter, &p.example, self.from, p.x.clone())
    }

    /// Whether every lesson was below `loss` when it was last looked at. Such
    /// a lesson is looked at again before this says yes.
    pub fn knows_all(&mut self, model: &Model, loss: f32) -> bool {
        if self.losses.iter().any(|l| *l >= loss) {
            return false;
        }
        for i in 0..self.lessons.len() {
            let mut pass = self.run(model, &self.lessons[i]);
            let count = pass.words(model);
            self.losses[i] = (pass.learn(&self.lessons[i].example) / count as f64) as f32;
        }
        self.losses.iter().all(|l| *l < loss)
    }

    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    /// What was learned so far, to use it.
    pub fn finish(self) -> Adapter {
        self.adapter
    }
}
