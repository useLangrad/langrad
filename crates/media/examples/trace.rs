//! Prints or saves what the models compute, to compare with the originals.
use anyhow::{Context, Result, bail};
use media::{
    hear::Listener,
    picture::{Picture, Studio, Wish},
    sound::Sound,
    speak::Speaker,
    spell::{Speller, Tongue},
};
use std::{fs, path::Path, time::Instant};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let start = Instant::now();
    match a.as_slice() {
        ["encode", model, wav, out] => {
            let sound = Sound::read_wav(&fs::read(wav)?)?.at_rate(16_000);
            let l = Listener::load(Path::new(model))?;
            let start = Instant::now();
            let x = l.encode(&sound.samples[..sound.samples.len().min(480_000)]);
            eprintln!("encoded in {:.2?}", start.elapsed());
            save(out, &x)?;
        }
        ["hear", model, wav, rest @ ..] => {
            let sound = Sound::read_wav(&fs::read(wav)?)?;
            let l = Listener::load(Path::new(model))?;
            let start = Instant::now();
            let h = l.hear(&sound, rest.first().copied(), rest.len() > 1, |_| Ok(()))?;
            println!("{} {}", h.language, h.text());
            eprintln!(
                "{:.1} s of sound in {:.2?}",
                sound.seconds(),
                start.elapsed()
            );
        }
        ["say", model, voice, text, out] => {
            let s = Speaker::load(Path::new(model))?;
            let start = Instant::now();
            let sound = s.say(text, voice, 1.0)?;
            eprintln!(
                "{:.1} s of sound in {:.2?}",
                sound.seconds(),
                start.elapsed()
            );
            fs::write(out, sound.wav())?;
        }
        ["sound", model, voice, signs, out] => {
            let s = Speaker::load(Path::new(model))?;
            let ids = s.ids(signs);
            let pack =
                media::weights::Weights::open(&[&Path::new(model).join(format!("{voice}.pt"))])?;
            let name = pack.names().next().context("empty")?.to_string();
            let mut v = vec![0f32; 256];
            pack.stored(&name)?.read((ids.len() - 1) * 256, &mut v);
            save(out, &s.sound(&ids, &v, 1.0, None))?;
        }
        ["spell", model, tongue, file] => {
            let s = Speller::load(Path::new(model))?;
            let t = if *tongue == "hi" {
                Tongue::Hindi
            } else {
                Tongue::English
            };
            for line in fs::read_to_string(file)?.lines() {
                println!("{}", s.spell(line, t));
            }
        }
        ["read", model, text, out] => save(out, &Studio::open(Path::new(model))?.read(text)?)?,
        ["step", model, x, text, width, moment, out] => {
            let s = Studio::open(Path::new(model))?;
            let y = s.one_step(&load(x)?, &load(text)?, width.parse()?, moment.parse()?)?;
            save(out, &y)?;
        }
        ["pixels", model, hidden, width, out] => {
            let p = Studio::open(Path::new(model))?.pixels(&load(hidden)?, width.parse()?)?;
            fs::write(out, p.png()?)?;
        }
        ["hidden", model, picture, out] => {
            let p = Picture::read_png(&fs::read(picture)?)?;
            save(out, &Studio::open(Path::new(model))?.hidden(&p)?)?;
        }
        ["draw", model, text, size, seed, out, from @ ..] => {
            let from = from
                .iter()
                .map(|f| Picture::read_png(&fs::read(f)?))
                .collect::<Result<Vec<_>>>()?;
            let (width, height) = size.split_once('x').context("size")?;
            let wish = Wish {
                text,
                width: width.parse()?,
                height: height.parse()?,
                seed: seed.parse()?,
                from: &from,
            };
            let p = Studio::open(Path::new(model))?.draw(&wish, |s| {
                eprint!("\r{:3.0}% {:.0?}  ", s * 100.0, start.elapsed());
                Ok(())
            })?;
            fs::write(out, p.png()?)?;
        }
        _ => bail!("see the source for its commands"),
    }
    eprintln!("total {:.2?}", start.elapsed());
    Ok(())
}

fn save(path: &str, x: &[f32]) -> Result<()> {
    fs::write(
        path,
        x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
    )?;
    Ok(())
}

fn load(path: &str) -> Result<Vec<f32>> {
    let raw = fs::read(path)?;
    Ok(raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect())
}
