//! Puts models into the folder of the trial page: usage `web-files FOLDER
//! MODEL_FOLDER...`. Each model must be an installed one, with its manifest.
//! Then writes the list of the page's own files for use without a network.

use anyhow::{Context, Result, bail, ensure};
use engine::{Config, store::Manifest};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};
use trial::choose::{CONTEXT, FILES, File, Listed, PART, Part, read_list};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let out = args
        .next()
        .context("usage: web-files FOLDER MODEL_FOLDER...")?;
    let models: Vec<_> = args.collect();
    ensure!(!models.is_empty(), "name at least one installed model");
    fill(Path::new(&out), &models)
}

fn fill(out: &Path, models: &[impl AsRef<Path>]) -> Result<()> {
    let all = out.join("models");
    if all.exists() {
        fs::remove_dir_all(&all)?;
    }
    let mut list = Vec::new();
    for m in models {
        list.push(add(m.as_ref(), &all)?);
    }
    let raw = serde_json::to_vec_pretty(&list)?;
    read_list(&raw)?;
    fs::write(out.join("models.json"), raw)?;
    offline(out)
}

/// Cut a model into parts, and check it against its manifest on the way. The
/// parts and `list.json` are the same as those of `tools/web-model.py`.
fn add(from: &Path, all: &Path) -> Result<Listed> {
    let m = Manifest::read(&from.join("manifest.json"))
        .with_context(|| format!("{} is not an installed model", from.display()))?;
    let to = all.join(&m.name);
    ensure!(!to.exists(), "model {} is named twice", m.name);
    fs::create_dir_all(&to)?;
    let (mut files, mut parts) = (Vec::new(), Vec::new());
    for path in FILES {
        let Some(f) = m.files.iter().find(|f| f.path == path) else {
            bail!("{} has no {path}; it must be a model in one file", m.name);
        };
        let before = parts.len();
        let digest = cut(&from.join(path), &to, &mut parts)?;
        ensure!(
            digest == f.sha256,
            "{path} of {} does not match its digest",
            m.name
        );
        files.push(File {
            name: path.into(),
            size: f.size,
            parts: parts.len() - before,
        });
    }
    let list = serde_json::json!({ "files": files, "parts": parts });
    fs::write(to.join("list.json"), serde_json::to_vec_pretty(&list)?)?;
    let license = from.join("LICENSE");
    let license_file = license.is_file();
    if license_file {
        fs::copy(&license, to.join("LICENSE.txt"))?;
    }
    let c = Config::load(from)?;
    let context = CONTEXT.min(c.max_position_embeddings);
    let past = 8 * c.num_hidden_layers * context * c.num_key_value_heads * c.head_dim;
    // The weights stay in the page. Reading the tokenizer takes about six times
    // its size, and the engine itself needs some room to work.
    let page = files[3].size + 6 * files[1].size + (48 << 20);
    Ok(Listed {
        name: m.name,
        license: m.license,
        source: m.source,
        revision: m.revision,
        license_file,
        cpu_memory: page + past as u64,
        card_memory: page,
        largest: 2 * (c.vocab_size * c.hidden_size) as u64,
        files,
        parts,
    })
}

/// Write a file as parts, each named after its digest. The digest of the whole.
fn cut(from: &Path, to: &Path, parts: &mut Vec<Part>) -> Result<String> {
    let mut src = fs::File::open(from).with_context(|| format!("opening {}", from.display()))?;
    let mut whole = Sha256::new();
    let mut piece = Vec::new();
    loop {
        piece.clear();
        src.by_ref().take(PART as u64).read_to_end(&mut piece)?;
        if piece.is_empty() {
            return Ok(format!("{:x}", whole.finalize()));
        }
        whole.update(&piece);
        let sha256 = format!("{:x}", Sha256::digest(&piece));
        let path = format!("{:.32}.bin", sha256);
        fs::write(to.join(&path), &piece)?;
        parts.push(Part {
            path,
            size: piece.len() as u64,
            sha256,
        });
    }
}

/// Tell `sw.js` which files to keep. A new digest makes browsers fetch them again.
fn offline(out: &Path) -> Result<()> {
    let mut names = Vec::new();
    for folder in ["", "card/"] {
        let Ok(all) = fs::read_dir(out.join(folder)) else {
            continue;
        };
        for e in all {
            let e = e?;
            let name = e.file_name().into_string().ok().context("odd file name")?;
            if e.file_type()?.is_file() && name != "sw.js" && !name.starts_with('.') {
                names.push(format!("{folder}{name}"));
            }
        }
    }
    names.sort();
    let mut hash = Sha256::new();
    for name in &names {
        hash.update(name);
        hash.update(Sha256::digest(fs::read(out.join(name))?));
    }
    let path = out.join("sw.js");
    let code = fs::read_to_string(&path).context("the page's files are not in this folder")?;
    let (_, rest) = code
        .split_once("// The build wrote the line above.\n")
        .context("sw.js has no place for the list")?;
    let kept = serde_json::json!({
        "version": format!("{:.16}", format!("{:x}", hash.finalize())), "files": names,
    });
    fs::write(
        path,
        format!("const KEPT = {kept};\n// The build wrote the line above.\n{rest}"),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::store::Store;

    #[test]
    fn only_whole_models_are_put_on_the_page() {
        let dir = std::env::temp_dir().join(format!("langrad-web-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (made, out) = (dir.join("made"), dir.join("out"));
        fs::create_dir_all(&made).unwrap();
        fs::create_dir_all(&out).unwrap();
        let config = r#"{"model_type":"llama","hidden_size":32,"intermediate_size":64,
            "num_hidden_layers":2,"num_attention_heads":4,"num_key_value_heads":2,
            "vocab_size":300,"max_position_embeddings":64,"rms_norm_eps":1e-5,"rope_theta":1e4}"#;
        for f in FILES {
            let (at, text) = (made.join(f), if f == "config.json" { config } else { f });
            fs::write(&at, text).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
        }
        let store = Store::new(&dir);
        let model = store.add("tiny", &made, "test licence", "test").unwrap();
        let page = "const KEPT = {};\n// The build wrote the line above.\nrest\n";
        assert!(fill(&out, &[&model]).is_err(), "no page yet");
        fs::write(out.join("sw.js"), page).unwrap();
        fs::write(out.join("index.html"), "page").unwrap();
        fs::create_dir(out.join("card")).unwrap();
        fs::write(out.join("card/x.js"), "card").unwrap();
        fill(&out, &[&model]).unwrap();
        let sw = || fs::read_to_string(out.join("sw.js")).unwrap();
        let first = sw();
        assert!(first.contains(r#""files":["card/x.js","index.html","models.json"]"#));
        assert!(first.ends_with("above.\nrest\n"));
        let list = read_list(&fs::read(out.join("models.json")).unwrap()).unwrap();
        assert_eq!(
            (list[0].largest, list[0].license_file),
            (2 * 300 * 32, false)
        );
        assert_eq!(list[0].parts.len(), 4);
        for p in &list[0].parts {
            let kept = fs::read(out.join("models/tiny").join(&p.path)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(&kept)), p.sha256);
        }
        // Three parts, the last one short, are one file again.
        let long: Vec<u8> = (0..2 * PART + 5).map(|i| (i % 251) as u8).collect();
        fs::write(dir.join("long"), &long).unwrap();
        let mut parts = Vec::new();
        let digest = cut(&dir.join("long"), &dir, &mut parts).unwrap();
        assert_eq!(digest, format!("{:x}", Sha256::digest(&long)));
        assert_eq!(
            parts.iter().map(|p| p.size).collect::<Vec<_>>(),
            [PART as u64, PART as u64, 5]
        );
        let joined: Vec<u8> = parts
            .iter()
            .flat_map(|p| fs::read(dir.join(&p.path)).unwrap())
            .collect();
        assert!(joined == long);
        assert_eq!(list[0].cpu_memory - list[0].card_memory, 8 * 2 * 64 * 2 * 8);

        // Doing it again changes nothing, another page gets another version.
        fill(&out, &[&model]).unwrap();
        assert_eq!(sw(), first);
        fs::write(out.join("index.html"), "new page").unwrap();
        fill(&out, &[&model]).unwrap();
        assert_ne!(sw(), first);

        assert!(fill(&out, &[&model, &model]).is_err());
        assert!(fill(&out, &[&made]).is_err(), "it has no manifest");
        fs::write(model.join("model.safetensors"), "model.safetensorz").unwrap();
        let e = fill(&out, &[&model]).unwrap_err().to_string();
        assert!(e.contains("does not match its digest"), "{e}");
        fs::remove_dir_all(dir).unwrap();
    }
}
