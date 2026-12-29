//! Langrad's own small model, carried inside the program, so that it installs
//! without the network. Its files are checked against the manifest like any
//! download.

use engine::store::{Manifest, ManifestFile};

/// The `source` of a manifest whose files are inside the program.
pub const SOURCE: &str = "built-in";

const FILES: [(&str, &[u8]); 4] = [
    (
        "config.json",
        include_bytes!("../../../models/langrad-tiny/config.json"),
    ),
    (
        "model.safetensors",
        include_bytes!("../../../models/langrad-tiny/model.safetensors"),
    ),
    (
        "tokenizer.json",
        include_bytes!("../../../models/langrad-tiny/tokenizer.json"),
    ),
    (
        "tokenizer_config.json",
        include_bytes!("../../../models/langrad-tiny/tokenizer_config.json"),
    ),
];

/// The file, when the manifest says it is built in.
pub fn file(m: &Manifest, f: &ManifestFile) -> Option<&'static [u8]> {
    if m.source != SOURCE {
        return None;
    }
    FILES
        .iter()
        .find(|(path, _)| *path == f.path)
        .map(|(_, bytes)| *bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn manifest_matches_the_files() {
        let m: Manifest =
            serde_json::from_str(include_str!("../../../fixtures/langrad-tiny.json")).unwrap();
        assert_eq!(m.source, SOURCE);
        assert_eq!(m.files.len(), FILES.len());
        for f in &m.files {
            let bytes = file(&m, f).unwrap();
            assert_eq!(bytes.len() as u64, f.size, "{}", f.path);
            assert_eq!(
                format!("{:x}", Sha256::digest(bytes)),
                f.sha256,
                "{}",
                f.path
            );
        }
        let mut other = m.clone();
        other.source = "https://example.com".into();
        assert!(file(&other, &m.files[0]).is_none());
    }
}
