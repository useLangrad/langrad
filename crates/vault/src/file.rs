//! One snapshot as one file: a mark, the length of the header, the header, and
//! the encrypted chunks. Inside them are the list of files and then their bytes.

use crate::{
    crypt::{self, Decrypt, Encrypt, Key, Sealed},
    home::{Bytes, Collected, Entry, MOST_FILES, Model, is_allowed},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
};

const MARK: &[u8] = b"LANGRAD BACKUP 1\n";
const BIGGEST_HEADER: u32 = 8 << 20;
const BIGGEST_LIST: u32 = 16 << 20;

/// Facts about a snapshot, readable only with the key of the backup.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Info {
    /// 1, 2, 3 and so on for each device
    pub number: i64,
    pub time: i64,
    pub device: String,
    /// The snapshots this one continues
    pub parents: Vec<String>,
    pub files: usize,
    pub bytes: u64,
    /// The same for two snapshots with the same files
    pub content: String,
    pub models: Vec<Model>,
    pub skipped: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Header {
    pub vault: String,
    pub id: String,
    pub generation: u32,
    key: Sealed,
    info: Sealed,
    nonce: String,
}

pub struct Snapshot {
    pub header: Header,
    raw: Vec<u8>,
    file: File,
}

fn about(vault: &str, id: &str, generation: u32) -> String {
    format!("{vault}/{id}/{generation}")
}

/// The same for the same files, whatever snapshot they are in.
pub fn content(collected: &Collected) -> Result<String> {
    let list: Vec<&Entry> = collected.files.iter().map(|(e, _)| e).collect();
    let all = serde_json::to_vec(&(list, &collected.skipped))?;
    Ok(format!("{:x}", Sha256::digest(&all)))
}

/// Encrypt everything into `file`, with a new key only for this snapshot.
pub fn write(
    file: File,
    (vault, id, generation): (&str, &str, u32),
    vault_key: &Key,
    info: &Info,
    collected: &Collected,
) -> Result<()> {
    let key = crypt::new_key()?;
    let nonce: [u8; 7] = crypt::random()?;
    let about = about(vault, id, generation);
    let header = serde_json::to_vec(&Header {
        vault: vault.into(),
        id: id.into(),
        generation,
        key: crypt::seal(&**vault_key, "snapshot key", &about, &*key)?,
        info: crypt::seal(
            &**vault_key,
            "snapshot facts",
            &about,
            &serde_json::to_vec(info)?,
        )?,
        nonce: hex::encode(nonce),
    })?;
    ensure!(
        header.len() <= BIGGEST_HEADER as usize,
        "too many models are installed to list them in the backup"
    );
    let mut out = BufWriter::new(file);
    out.write_all(MARK)?;
    out.write_all(&(header.len() as u32).to_be_bytes())?;
    out.write_all(&header)?;
    let mut out = Encrypt::new(out, &key, &nonce, &Sha256::digest(&header));
    let list: Vec<&Entry> = collected.files.iter().map(|(e, _)| e).collect();
    let list = serde_json::to_vec(&list)?;
    ensure!(list.len() <= BIGGEST_LIST as usize, "too many files");
    out.write_all(&(list.len() as u32).to_be_bytes())?;
    out.write_all(&list)?;
    for (entry, bytes) in &collected.files {
        let copied = match bytes {
            Bytes::Memory(b) => io::copy(&mut b.as_slice(), &mut out)?,
            Bytes::File(path) => {
                let file = File::open(path)
                    .with_context(|| format!("{} was removed meanwhile", path.display()))?;
                io::copy(&mut file.take(entry.size), &mut out)?
            }
        };
        ensure!(
            copied == entry.size,
            "{} changed while it was backed up; try again",
            entry.path
        );
    }
    let out = out.finish()?;
    let file = out.into_inner().context("writing the snapshot")?;
    file.sync_all()?;
    Ok(())
}

impl Snapshot {
    /// Read only the header, which is not trusted yet.
    pub fn open(mut file: File) -> Result<Self> {
        let mut start = [0; MARK.len() + 4];
        file.read_exact(&mut start)
            .context("this is not a Langrad snapshot")?;
        ensure!(
            &start[..MARK.len()] == MARK,
            "this is not a snapshot this version of the app can read"
        );
        let length = u32::from_be_bytes(start[MARK.len()..].try_into()?);
        ensure!(length <= BIGGEST_HEADER, "the snapshot is damaged");
        let mut raw = Vec::new();
        (&mut file).take(length.into()).read_to_end(&mut raw)?;
        ensure!(raw.len() == length as usize, "the snapshot was cut off");
        let header = serde_json::from_slice(&raw).context("the snapshot is damaged")?;
        Ok(Self { header, raw, file })
    }

    fn about(&self) -> String {
        about(&self.header.vault, &self.header.id, self.header.generation)
    }

    pub fn info(&self, vault_key: &Key) -> Result<Info> {
        let plain = crypt::unseal(
            &**vault_key,
            "snapshot facts",
            &self.about(),
            &self.header.info,
        )
        .context("the snapshot was changed, or does not belong to this backup")?;
        Ok(serde_json::from_slice(&plain)?)
    }

    pub fn sha256(&mut self) -> Result<String> {
        self.file.rewind()?;
        Ok(crate::home::digest(&mut self.file)?.1)
    }

    /// Decrypt and check everything. `place` gives the file to write each
    /// entry to, or nothing to only check it.
    pub fn read(
        &mut self,
        vault_key: &Key,
        mut place: impl FnMut(&Entry) -> Result<Option<File>>,
    ) -> Result<Vec<Entry>> {
        let key = crypt::unseal_key(
            &**vault_key,
            "snapshot key",
            &self.about(),
            &self.header.key,
        )
        .context("the snapshot was changed, or does not belong to this backup")?;
        let nonce: [u8; 7] = hex::decode(&self.header.nonce)
            .ok()
            .and_then(|n| n.try_into().ok())
            .context("the snapshot is damaged")?;
        let start = MARK.len() + 4 + self.raw.len();
        self.file.seek(SeekFrom::Start(start as u64))?;
        let mut plain = Decrypt::new(
            BufReader::new(&mut self.file),
            &key,
            &nonce,
            &Sha256::digest(&self.raw),
        );
        let mut length = [0; 4];
        plain.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length);
        ensure!(length <= BIGGEST_LIST, "the snapshot is damaged");
        let mut list = vec![0; length as usize];
        plain.read_exact(&mut list)?;
        let list: Vec<Entry> = serde_json::from_slice(&list).context("the snapshot is damaged")?;
        check_names(&list)?;
        for entry in &list {
            let mut file = place(entry)?;
            let mut hash = Sha256::new();
            let mut left = entry.size;
            let mut buffer = vec![0; 1 << 16];
            while left > 0 {
                let most = buffer
                    .len()
                    .min(usize::try_from(left).unwrap_or(usize::MAX));
                let n = plain.read(&mut buffer[..most])?;
                ensure!(
                    n > 0,
                    "the snapshot is damaged: {} is too short",
                    entry.path
                );
                hash.update(&buffer[..n]);
                if let Some(file) = &mut file {
                    file.write_all(&buffer[..n])
                        .with_context(|| format!("writing {}", entry.path))?;
                }
                left -= n as u64;
            }
            ensure!(
                format!("{:x}", hash.finalize()) == entry.sha256,
                "the snapshot is damaged: {} is not what was backed up",
                entry.path
            );
            if let Some(file) = file {
                file.sync_all()?;
            }
        }
        // Only here is it certain that nothing was cut off.
        ensure!(
            plain.read(&mut [0])? == 0,
            "the snapshot is damaged: it holds more than it lists"
        );
        Ok(list)
    }
}

fn check_names(list: &[Entry]) -> Result<()> {
    ensure!(
        list.len() <= MOST_FILES,
        "the snapshot lists too many files"
    );
    let mut seen = BTreeSet::new();
    for entry in list {
        ensure!(
            is_allowed(&entry.path),
            "the snapshot has a file name that is not allowed: {:?}",
            entry.path
        );
        ensure!(
            seen.insert(&entry.path),
            "the snapshot lists {} twice",
            entry.path
        );
    }
    Ok(())
}
