//! Pictures the user made or brought, in Langrad's private folder.

use crate::corrections::private_file;
use anyhow::{Context, Result, ensure};
use media::picture::Picture;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Shown on the page; older ones stay in the folder.
const SHOWN: usize = 40;

fn place(home: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()),
        "there is no such picture"
    );
    Ok(home.join("pictures").join(format!("{id}.png")))
}

pub fn add(home: &Path, text: &str, png: &[u8]) -> Result<String> {
    Picture::read_png(png)?;
    let id = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis()
        .to_string();
    let file = place(home, &id)?;
    fs::create_dir_all(home.join("pictures"))?;
    private_file(&file, false)?.write_all(png)?;
    private_file(&file.with_extension("txt"), false)?.write_all(text.as_bytes())?;
    Ok(id)
}

pub fn read(home: &Path, id: &str) -> Result<Vec<u8>> {
    fs::read(place(home, id)?).context("there is no such picture")
}

pub fn forget(home: &Path, id: &str) -> Result<()> {
    let file = place(home, id)?;
    fs::remove_file(&file).context("there is no such picture")?;
    let _ = fs::remove_file(file.with_extension("txt"));
    Ok(())
}

/// The newest first.
pub fn list(home: &Path) -> Result<Vec<Value>> {
    let Ok(folder) = fs::read_dir(home.join("pictures")) else {
        return Ok(Vec::new());
    };
    let mut ids: Vec<u64> = folder
        .filter_map(|e| {
            e.ok()?
                .file_name()
                .to_str()?
                .strip_suffix(".png")?
                .parse()
                .ok()
        })
        .collect();
    ids.sort_unstable_by(|a, b| b.cmp(a));
    ids.iter()
        .take(SHOWN)
        .map(|id| {
            let file = place(home, &id.to_string())?;
            let text = fs::read_to_string(file.with_extension("txt")).unwrap_or_default();
            Ok(json!({"id": id.to_string(), "text": text}))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_kept_and_erased() {
        let home = std::env::temp_dir().join(format!("langrad-pictures-{}", std::process::id()));
        let png = Picture {
            width: 2,
            height: 1,
            pixels: vec![1, 2, 3, 4, 5, 6],
        }
        .png()
        .unwrap();
        assert!(list(&home).unwrap().is_empty());
        let id = add(&home, "a cat", &png).unwrap();
        assert_eq!(list(&home).unwrap(), [json!({"id": id, "text": "a cat"})]);
        assert_eq!(read(&home, &id).unwrap(), png);
        assert!(add(&home, "", b"text").is_err());
        assert!(read(&home, "../1").is_err() && forget(&home, "").is_err());
        forget(&home, &id).unwrap();
        assert!(list(&home).unwrap().is_empty());
        assert_eq!(fs::read_dir(home.join("pictures")).unwrap().count(), 0);
        fs::remove_dir_all(&home).unwrap();
    }
}
