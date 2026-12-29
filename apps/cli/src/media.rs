//! `hear`, `say` and `draw`: speech and pictures without the network.

use anyhow::{Context, Result, ensure};
use clap::Args;
use engine::store::Store;
use media::{
    hear::Listener,
    picture::{Picture, Studio, Wish},
    sound::Sound,
    speak::Speaker,
};
use serde_json::json;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const HEARS: &str = "whisper-small";
pub const SPEAKS: &str = "kokoro-82m";
pub const DRAWS: &str = "sdxs-512";
/// Much larger and slower, with more detail; can also change pictures
pub const DRAWS_WELL: &str = "flux2-klein-4b";

#[derive(Args)]
pub struct HearArgs {
    /// Sound file. WAV works everywhere, other kinds only on a Mac.
    file: PathBuf,
    /// Two letters such as `hi` or `en`; found out by itself if left out
    #[arg(long)]
    language: Option<String>,
    /// Write it down in English, whatever language was spoken
    #[arg(long)]
    english: bool,
    /// Also show when each part was said
    #[arg(long)]
    times: bool,
    #[arg(long, default_value = HEARS)]
    model: String,
}

#[derive(Args)]
pub struct SayArgs {
    text: String,
    /// Such as `af_heart` or `hf_alpha`; chosen by the language if left out
    #[arg(long)]
    voice: Option<String>,
    /// From 0.5 to 2
    #[arg(long, default_value_t = 1.0)]
    speed: f32,
    /// Save a WAV file instead of playing it
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long, default_value = SPEAKS)]
    model: String,
}

#[derive(Args)]
pub struct DrawArgs {
    /// What the picture should show
    text: String,
    /// New PNG file
    #[arg(long, default_value = "picture.png")]
    out: PathBuf,
    /// Width and height in pixels; larger ones take much longer
    #[arg(long, default_value = "512x512")]
    size: String,
    /// The same number gives the same picture again
    #[arg(long)]
    seed: Option<u64>,
    /// PNG picture to change; can be given up to four times
    #[arg(long)]
    from: Vec<PathBuf>,
    #[arg(long, default_value = DRAWS)]
    model: String,
}

/// Whether a model answers questions, unlike those for speech and pictures.
pub fn chats(name: &str) -> bool {
    ![HEARS, SPEAKS, DRAWS, DRAWS_WELL].contains(&name)
}

/// A model for speech or pictures, with help if it is missing.
pub fn installed(store: &Store, name: &str) -> Result<PathBuf> {
    store.path(name).with_context(|| {
        format!("install it with `langrad models import --manifest fixtures/{name}.json`")
    })
}

/// A file only this user can read, gone after its use.
struct Passing(PathBuf);

impl Drop for Passing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn sound(home: &Path, file: &Path) -> Result<Sound> {
    let raw = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if raw.starts_with(b"RIFF") {
        return Sound::read_wav(&raw);
    }
    ensure!(
        cfg!(target_os = "macos"),
        "only WAV files can be read on this system"
    );
    let wav = Passing(home.join(format!("heard-{}.wav", std::process::id())));
    crate::corrections::private_file(&wav.0, true)?;
    let done = Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        // An absolute path cannot be mistaken for an option.
        .arg(file.canonicalize()?)
        .arg(&wav.0)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(
        done.success(),
        "{} is not a sound file this computer knows",
        file.display()
    );
    Sound::read_wav(&std::fs::read(&wav.0)?)
}

pub fn hear(home: &Path, store: &Store, a: &HearArgs, json: bool) -> Result<()> {
    let sound = sound(home, &a.file)?;
    let listener = Listener::load(&installed(store, &a.model)?)?;
    let time = |s: f64| format!("{:02}:{:04.1}", (s / 60.0) as u64, s % 60.0);
    let heard = listener.hear(&sound, a.language.as_deref(), a.english, |p| {
        if !json {
            let when = if a.times {
                format!("[{} - {}] ", time(p.from), time(p.to))
            } else {
                String::new()
            };
            writeln!(
                std::io::stdout(),
                "{when}{}",
                crate::chatting::clean(&p.text)
            )?;
        }
        Ok(())
    })?;
    if json {
        println!("{}", serde_json::to_string(&heard)?);
    } else if heard.parts.is_empty() {
        eprintln!("no speech found");
    }
    Ok(())
}

/// A voice for the letters the text is written in.
pub fn voice_for(text: &str) -> Result<&'static str> {
    let hindi = text
        .chars()
        .filter(|c| matches!(c, '\u{900}'..='\u{97f}'))
        .count();
    let latin = text.chars().filter(char::is_ascii_alphabetic).count();
    let other = text.chars().filter(|c| c.is_alphabetic()).count() - latin;
    if hindi > latin / 2 && hindi > 0 {
        return Ok("hf_alpha");
    }
    ensure!(other <= latin, "only English and Hindi can be read aloud");
    Ok("af_heart")
}

fn play(home: &Path, wav: &[u8]) -> Result<()> {
    let file = Passing(home.join(format!("spoken-{}.wav", std::process::id())));
    crate::corrections::private_file(&file.0, true)?.write_all(wav)?;
    let file = &file.0;
    let mut player = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/afplay")
    } else if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-Command",
            "(New-Object Media.SoundPlayer $env:LANGRAD_SOUND).PlaySync()",
        ]);
        c.env("LANGRAD_SOUND", file);
        c
    } else {
        Command::new("aplay")
    };
    if !cfg!(windows) {
        player.arg(file);
    }
    let done = player.stdout(Stdio::null()).stderr(Stdio::null()).status();
    ensure!(
        done.is_ok_and(|s| s.success()),
        "this computer could not play the sound; save it with --out"
    );
    Ok(())
}

/// Never replaces a file that is there already.
fn save(file: &Path, content: &[u8]) -> Result<()> {
    std::fs::File::create_new(file)
        .and_then(|mut f| f.write_all(content))
        .with_context(|| format!("saving {}", file.display()))
}

pub fn say(home: &Path, store: &Store, a: &SayArgs, json: bool) -> Result<()> {
    let voice = match &a.voice {
        Some(v) => v,
        None => voice_for(&a.text)?,
    };
    let speaker = Speaker::load(&installed(store, &a.model)?)?;
    let sound = speaker.say(&a.text, voice, a.speed)?;
    match &a.out {
        Some(file) => save(file, &sound.wav())?,
        None => play(home, &sound.wav())?,
    }
    if json {
        println!(
            "{}",
            json!({"voice": voice, "seconds": sound.seconds(), "file": a.out})
        );
    } else if let Some(file) = &a.out {
        println!("saved {:.1} seconds in {}", sound.seconds(), file.display());
    }
    Ok(())
}

pub fn new_seed() -> Result<u64> {
    let mut b = [0; 4];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no source of random numbers: {e}"))?;
    Ok(u32::from_le_bytes(b).into())
}

pub fn draw(store: &Store, a: &DrawArgs, json: bool) -> Result<()> {
    // Known now, not after minutes of work
    ensure!(
        !a.out.exists(),
        "{} is there already; choose another name with --out",
        a.out.display()
    );
    let (width, height) = a
        .size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .context("write the size like 512x512")?;
    let from = a
        .from
        .iter()
        .map(|f| {
            let raw = std::fs::read(f).with_context(|| format!("reading {}", f.display()))?;
            Picture::read_png(&raw).with_context(|| f.display().to_string())
        })
        .collect::<Result<Vec<_>>>()?;
    let seed = a.seed.map_or_else(new_seed, Ok)?;
    let start = std::time::Instant::now();
    let wish = Wish {
        text: &a.text,
        width,
        height,
        seed,
        from: &from,
    };
    let picture = Studio::open(&installed(store, &a.model)?)?.draw(&wish, |share| {
        if !json {
            eprint!("\r{:3.0}%", share * 100.0);
        }
        Ok(())
    })?;
    save(&a.out, &picture.png()?)?;
    let seconds = start.elapsed().as_secs();
    if json {
        println!(
            "{}",
            json!({"file": a.out, "seed": seed, "seconds": seconds})
        );
    } else {
        println!(
            "\rsaved {} after {seconds} seconds; seed {seed}",
            a.out.display()
        );
    }
    Ok(())
}
