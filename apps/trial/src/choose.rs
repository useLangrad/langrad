//! Which model runs where, from what the browser was seen to be able to do.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// The files every model needs, in the order the engine takes them.
pub const FILES: [&str; 4] = [
    "config.json",
    "tokenizer.json",
    "tokenizer_config.json",
    "model.safetensors",
];
/// Tokens one conversation can hold here.
pub const CONTEXT: usize = 2048;
/// A 32-bit page cannot address more.
const MOST: u64 = 4 << 30;
/// On the CPU a browser uses one core; larger weights than this are slow.
const SLOW: u64 = 300 << 20;
/// Models below this size answer so badly that only a person chooses them.
const POOR: u64 = 50 << 20;
/// Some servers refuse files above 25 MiB.
pub const PART: usize = 24 << 20;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// How many of the model's parts make up this file, in order
    pub parts: usize,
}

/// A piece of a file. It is downloaded and checked by itself.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// A model that this page offers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    pub name: String,
    pub license: String,
    pub source: String,
    pub revision: String,
    /// Whether the licence text lies beside the model
    pub license_file: bool,
    pub files: Vec<File>,
    pub parts: Vec<Part>,
    /// Bytes the page itself needs when the CPU, or the graphics card, works
    pub cpu_memory: u64,
    pub card_memory: u64,
    /// Bytes of the largest matrix, which a graphics card must take whole
    pub largest: u64,
}

impl Listed {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    fn poor(&self) -> bool {
        self.size() < POOR
    }
}

/// Names become part of addresses and of file names.
fn plain(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

pub fn read_list(raw: &[u8]) -> Result<Vec<Listed>> {
    ensure!(raw.len() <= 1 << 20, "the list of models is too long");
    let models: Vec<Listed> = serde_json::from_slice(raw).context("the list of models")?;
    let mut names = HashSet::new();
    for m in &models {
        ensure!(plain(&m.name), "model name {:?} is not allowed", m.name);
        ensure!(names.insert(&m.name), "model {} is listed twice", m.name);
        ensure!(
            m.files.iter().map(|f| f.name.as_str()).eq(FILES),
            "model {} does not list its four files in order",
            m.name
        );
        for p in &m.parts {
            ensure!(
                p.size > 0 && p.size <= PART as u64,
                "a part of {} has an impossible size",
                m.name
            );
            ensure!(
                p.sha256.len() == 64
                    && p.sha256
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "a part of {} has no proper digest",
                m.name
            );
            ensure!(
                p.path.strip_suffix(".bin") == Some(&p.sha256[..32]),
                "a part of {} has another name than its digest",
                m.name
            );
        }
        let mut rest = m.parts.as_slice();
        for f in &m.files {
            let (own, after) = rest
                .split_at_checked(f.parts)
                .with_context(|| format!("{} of {} has too few parts", f.name, m.name))?;
            rest = after;
            ensure!(
                f.size > 0 && f.size < MOST && own.iter().map(|p| p.size).sum::<u64>() == f.size,
                "{} of {} has another size than its parts",
                f.name,
                m.name
            );
        }
        ensure!(rest.is_empty(), "model {} has parts of no file", m.name);
    }
    Ok(models)
}

/// What was measured in this browser. Never guessed from its name.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Abilities {
    /// Gigabytes, where the browser tells
    pub memory: Option<f64>,
    pub phone: bool,
    pub card: Option<Card>,
    /// Why there is no `card`
    pub no_card: Option<Why>,
    /// Bytes the browser lets this site keep, where it tells
    pub free: Option<f64>,
    /// Whether files can be kept at all, which private windows often refuse
    pub keeps: bool,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub binding: f64,
    pub buffer: f64,
    /// A graphics card imitated by the CPU
    pub imitated: bool,
}

/// A reason, which the page puts into words.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    CardWorks,
    /// The browser has no WebGPU
    NoWebgpu,
    /// It has WebGPU and offers no card
    NoAdapter,
    /// The card did not do a small sum correctly, or not at all
    CardFails,
    /// This build of the page has no engine for the card
    CardNotBuilt,
    CardImitated,
    CardTooSmall,
    MemoryUnknown,
    LittleMemory,
    TooLittleMemory,
    SmallerForMemory,
    SmallerForPhone,
    Slow,
    /// Works, and its answers are often wrong
    VerySmall,
    CannotKeep,
    NoRoomToKeep,
    NoModels,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    Card,
    Cpu,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Fits,
    /// It may work; the person can choose it anyway
    Risky,
    No,
}

/// One model on one device.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Way {
    pub model: String,
    pub device: Device,
    pub verdict: Verdict,
    pub why: Option<Why>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Pick {
    pub model: String,
    pub device: Device,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Choice {
    /// Nothing is picked where nothing is likely to work
    pub pick: Option<Pick>,
    pub why: Vec<Why>,
    pub ways: Vec<Way>,
}

fn bytes(v: f64) -> u64 {
    // Also turns NaN and negative numbers into 0.
    v as u64
}

/// What one page can use without the browser closing it.
fn budget(a: &Abilities) -> u64 {
    let gb = match a.memory {
        Some(gb) if gb > 0.0 => gb,
        _ if a.phone => 2.0,
        _ => 4.0,
    };
    let share = if a.phone { 6.0 } else { 4.0 };
    bytes(gb * f64::from(1u32 << 30) / share).min(MOST)
}

fn by_memory(need: u64, budget: u64) -> (Verdict, Option<Why>) {
    if need <= budget {
        (Verdict::Fits, None)
    } else if need <= budget.saturating_mul(2) && need < MOST {
        (Verdict::Risky, Some(Why::LittleMemory))
    } else {
        (Verdict::No, Some(Why::TooLittleMemory))
    }
}

fn on_card(m: &Listed, a: &Abilities) -> (Verdict, Option<Why>) {
    let Some(card) = &a.card else {
        return (Verdict::No, Some(a.no_card.unwrap_or(Why::NoWebgpu)));
    };
    if m.largest > bytes(card.binding).min(bytes(card.buffer)) {
        return (Verdict::No, Some(Why::CardTooSmall));
    }
    match by_memory(m.card_memory, budget(a)) {
        (Verdict::Fits, _) if card.imitated => (Verdict::Risky, Some(Why::CardImitated)),
        other => other,
    }
}

fn on_cpu(m: &Listed, a: &Abilities) -> (Verdict, Option<Why>) {
    match by_memory(m.cpu_memory, budget(a)) {
        (Verdict::Fits, _) if m.size() > SLOW => (Verdict::Risky, Some(Why::Slow)),
        other => other,
    }
}

pub fn choose(models: &[Listed], a: &Abilities) -> Choice {
    let mut ways = Vec::new();
    for m in models {
        for (device, (verdict, why)) in [(Device::Card, on_card(m, a)), (Device::Cpu, on_cpu(m, a))]
        {
            let poor = verdict == Verdict::Fits && m.poor();
            ways.push(Way {
                model: m.name.clone(),
                device,
                verdict,
                why: if poor { Some(Why::VerySmall) } else { why },
            });
        }
    }
    let size = |name: &str| models.iter().find(|m| m.name == name).map(Listed::size);
    // The best model that fits; on a phone the smallest, which costs least to
    // download. The card before the CPU, because it is faster.
    let best = |device| {
        let fits = ways
            .iter()
            .filter(|w| w.device == device && w.verdict == Verdict::Fits)
            .filter(|w| !find(models, &w.model).poor());
        if a.phone {
            fits.min_by_key(|w| size(&w.model))
        } else {
            fits.max_by_key(|w| size(&w.model))
        }
    };
    let picked = best(Device::Card).or_else(|| best(Device::Cpu));
    let mut why = Vec::new();
    match picked {
        Some(w) => {
            why.push(match w.device {
                Device::Card => Why::CardWorks,
                Device::Cpu => on_card(find(models, &w.model), a)
                    .1
                    .unwrap_or(Why::CardFails),
            });
            let largest = models.iter().map(Listed::size).max();
            if size(&w.model) < largest {
                why.push(if a.phone {
                    Why::SmallerForPhone
                } else {
                    Why::SmallerForMemory
                });
            }
        }
        None if models.is_empty() => why.push(Why::NoModels),
        None => {
            let cpu = || ways.iter().filter(|w| w.device == Device::Cpu);
            why.push(
                cpu()
                    .filter(|w| !find(models, &w.model).poor())
                    .chain(cpu())
                    .find_map(|w| w.why)
                    .unwrap_or(Why::TooLittleMemory),
            );
        }
    }
    if a.memory.is_none() && !models.is_empty() {
        why.push(Why::MemoryUnknown);
    }
    let need = picked.and_then(|w| size(&w.model));
    if !a.keeps {
        why.push(Why::CannotKeep);
    } else if a.free.is_some_and(|f| need.is_some_and(|n| bytes(f) < n)) {
        why.push(Why::NoRoomToKeep);
    }
    Choice {
        pick: picked.map(|w| Pick {
            model: w.model.clone(),
            device: w.device,
        }),
        why,
        ways,
    }
}

fn find<'a>(models: &'a [Listed], name: &str) -> &'a Listed {
    models
        .iter()
        .find(|m| m.name == name)
        .expect("ways are made from the models")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn file(name: &str, size: u64, parts: u64) -> File {
        File {
            name: name.into(),
            size,
            parts: parts as usize,
        }
    }

    fn model(name: &str, weights: u64) -> Listed {
        Listed {
            name: name.into(),
            license: "test".into(),
            source: "test".into(),
            revision: "test".into(),
            license_file: false,
            files: FILES
                .iter()
                .map(|f| match f.ends_with("safetensors") {
                    true => file(f, weights, weights.div_ceil(PART as u64)),
                    false => file(f, 1, 1),
                })
                .collect(),
            parts: [1, 1, 1]
                .into_iter()
                .chain((0..weights.div_ceil(PART as u64)).map(|i| {
                    let from = i * PART as u64;
                    (weights - from).min(PART as u64)
                }))
                .map(|size| Part {
                    path: format!("{}.bin", "0".repeat(32)),
                    size,
                    sha256: "0".repeat(64),
                })
                .collect(),
            cpu_memory: weights + 150 * MB,
            card_memory: weights + 50 * MB,
            largest: weights / 2,
        }
    }

    fn two() -> Vec<Listed> {
        vec![model("small", 90 * MB), model("large", 250 * MB)]
    }

    fn strong() -> Abilities {
        Abilities {
            memory: Some(8.0),
            phone: false,
            card: Some(Card {
                binding: 2e9,
                buffer: 4e9,
                imitated: false,
            }),
            no_card: None,
            free: Some(1e10),
            keeps: true,
        }
    }

    fn picked(c: &Choice) -> Option<(&str, Device)> {
        c.pick.as_ref().map(|p| (p.model.as_str(), p.device))
    }

    #[test]
    fn a_strong_computer_gets_the_card_and_the_largest_model() {
        let c = choose(&two(), &strong());
        assert_eq!(picked(&c), Some(("large", Device::Card)));
        assert_eq!(c.why, [Why::CardWorks]);
        assert!(c.ways.iter().all(|w| w.verdict == Verdict::Fits));
    }

    #[test]
    fn without_a_card_the_cpu_works_and_the_reason_is_told() {
        for reason in [
            Why::NoWebgpu,
            Why::NoAdapter,
            Why::CardFails,
            Why::CardNotBuilt,
        ] {
            let a = Abilities {
                card: None,
                no_card: Some(reason),
                ..strong()
            };
            let c = choose(&two(), &a);
            assert_eq!(picked(&c), Some(("large", Device::Cpu)));
            assert_eq!(c.why, [reason]);
        }
        let mut a = strong();
        a.card = Some(Card {
            binding: 1e6,
            ..strong().card.unwrap()
        });
        assert_eq!(choose(&two(), &a).why, [Why::CardTooSmall]);
        // An imitated card is slower than the CPU itself, yet can be chosen.
        a.card = Some(Card {
            imitated: true,
            ..strong().card.unwrap()
        });
        let c = choose(&two(), &a);
        assert_eq!(picked(&c), Some(("large", Device::Cpu)));
        assert_eq!(c.why, [Why::CardImitated]);
        assert_eq!(c.ways[0].verdict, Verdict::Risky);
    }

    #[test]
    fn weak_hardware_gets_a_smaller_model_or_a_clear_no() {
        let weak = |gb| Abilities {
            memory: Some(gb),
            card: None,
            no_card: Some(Why::NoWebgpu),
            ..strong()
        };
        // 256 MB for the page: the small model fits, the large one may.
        let c = choose(&two(), &weak(1.0));
        assert_eq!(picked(&c), Some(("small", Device::Cpu)));
        assert_eq!(c.why, [Why::NoWebgpu, Why::SmallerForMemory]);
        assert_eq!(c.ways[3].verdict, Verdict::Risky);
        // 128 MB: nothing is picked, the small one can be tried anyway.
        let c = choose(&two(), &weak(0.5));
        assert_eq!((c.pick, c.why), (None, vec![Why::LittleMemory]));
        assert_eq!(c.ways[1].verdict, Verdict::Risky);
        // 64 MB: nothing can be chosen.
        let c = choose(&two(), &weak(0.25));
        assert_eq!((c.pick, c.why), (None, vec![Why::TooLittleMemory]));
        assert!(c.ways.iter().all(|w| w.verdict == Verdict::No));
    }

    #[test]
    fn a_phone_gets_the_small_model_and_unknown_memory_is_said() {
        let a = Abilities {
            phone: true,
            memory: None,
            ..strong()
        };
        let c = choose(&two(), &a);
        assert_eq!(picked(&c), Some(("small", Device::Card)));
        assert_eq!(
            c.why,
            [Why::CardWorks, Why::SmallerForPhone, Why::MemoryUnknown]
        );
    }

    #[test]
    fn a_large_model_on_the_cpu_is_offered_and_not_picked() {
        let a = Abilities {
            card: None,
            memory: Some(16.0),
            ..strong()
        };
        let c = choose(&[model("small", 90 * MB), model("huge", 900 * MB)], &a);
        assert_eq!(picked(&c), Some(("small", Device::Cpu)));
        assert_eq!(c.ways[3].why, Some(Why::Slow));
    }

    #[test]
    fn a_very_small_model_is_never_picked_by_itself() {
        let tiny = || model("tiny", 10 * MB);
        let everywhere = |phone, gb, card| Abilities {
            phone,
            memory: Some(gb),
            card,
            ..strong()
        };
        for a in [
            strong(),
            everywhere(false, 1.0, None),
            everywhere(true, 4.0, None),
            everywhere(true, 8.0, strong().card),
        ] {
            let c = choose(&[tiny()], &a);
            assert_eq!((c.pick, c.why), (None, vec![Why::VerySmall]));
            let cpu = &c.ways[1];
            assert_eq!(
                (cpu.verdict, cpu.why),
                (Verdict::Fits, Some(Why::VerySmall))
            );
        }
        // The reason given is that of the model someone would want.
        let c = choose(
            &[tiny(), model("large", 900 * MB)],
            &everywhere(true, 2.0, None),
        );
        assert_eq!((c.pick, c.why), (None, vec![Why::TooLittleMemory]));
        let c = choose(&[tiny(), model("small", 90 * MB)], &strong());
        assert_eq!(picked(&c), Some(("small", Device::Card)));
        assert_eq!(c.why, [Why::CardWorks]);
    }

    #[test]
    fn storage_and_odd_numbers_never_stop_the_choice() {
        let mut a = strong();
        a.free = Some(1e6);
        assert!(choose(&two(), &a).why.contains(&Why::NoRoomToKeep));
        a.keeps = false;
        assert!(choose(&two(), &a).why.contains(&Why::CannotKeep));
        assert_eq!(choose(&[], &a).why[0], Why::NoModels);
        for odd in [f64::NAN, -1.0, 0.0, f64::INFINITY] {
            a.memory = Some(odd);
            a.free = Some(odd);
            a.card = Some(Card {
                binding: odd,
                buffer: odd,
                imitated: false,
            });
            assert!(choose(&two(), &a).pick.is_some(), "{odd}");
        }
    }

    #[test]
    fn a_bad_list_is_refused() {
        let raw = |models: &[Listed]| serde_json::to_vec(models).unwrap();
        assert_eq!(read_list(&raw(&two())).unwrap(), two());
        let broken = |change: fn(&mut Listed)| {
            let mut models = two();
            change(&mut models[0]);
            read_list(&raw(&models)).unwrap_err().to_string()
        };
        for name in ["../x", "", ".x", "a/b", "a b", "x\u{0}"] {
            let mut models = two();
            models[0].name = name.into();
            assert!(read_list(&raw(&models)).is_err(), "{name:?}");
        }
        assert!(broken(|m| m.name = "large".into()).contains("twice"));
        assert!(broken(|m| m.files.swap(0, 1)).contains("in order"));
        assert!(broken(|m| m.files[3].name = "../model".into()).contains("in order"));
        assert!(broken(|m| m.files[3].size = u64::MAX).contains("size"));
        assert!(broken(|m| m.files[3].size -= 1).contains("size"));
        assert!(broken(|m| m.files[3].parts = usize::MAX).contains("too few"));
        assert!(broken(|m| m.files[3].parts -= 1).contains("size"));
        assert!(broken(|m| m.parts.push(m.parts[0].clone())).contains("no file"));
        assert!(broken(|m| m.parts[3].size = 0).contains("size"));
        assert!(broken(|m| m.parts[3].size = u64::MAX).contains("size"));
        assert!(broken(|m| m.parts[3].sha256 = "AB".repeat(32)).contains("digest"));
        assert!(broken(|m| m.parts[3].sha256 = "é".repeat(32)).contains("digest"));
        assert!(broken(|m| m.parts[3].path = "../../x.bin".into()).contains("name"));
        assert!(read_list(b"{}").is_err());
        assert!(read_list(&vec![b' '; 2 << 20]).is_err());
    }
}
