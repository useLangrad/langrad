//! The few places where keys and encryption are used. See the top of the crate
//! for how they fit together.

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{
        Aead, Payload,
        stream::{DecryptorBE32, EncryptorBE32},
    },
};
use anyhow::{Context, Result, anyhow, ensure};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufRead, Read, Write},
    time::Instant,
};
use unicode_normalization::UnicodeNormalization;
use zeroize::{Zeroize, Zeroizing};

pub type Key = Zeroizing<[u8; 32]>;

/// The fewest rounds ever used or accepted, and the most accepted, so that a
/// changed file cannot keep the computer busy for hours.
pub const FEWEST_ROUNDS: u32 = 600_000;
const MOST_ROUNDS: u32 = 20_000_000;
const SHORTEST_PASSPHRASE: usize = 12;
/// Plain bytes in every chunk but the last
pub const CHUNK: usize = 1 << 20;
const TAG: usize = 16;

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("this computer gave no random bytes: {e}"))?;
    Ok(bytes)
}

pub fn new_key() -> Result<Key> {
    Ok(Zeroizing::new(random()?))
}

pub fn new_id() -> Result<String> {
    Ok(hex::encode(random::<16>()?))
}

/// Ids become file names, so only what `new_id` makes is accepted.
pub fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn derive(secret: &[u8], purpose: &str) -> Key {
    let mut key = Key::default();
    Hkdf::<Sha256>::new(None, secret)
        .expand(format!("langrad backup 1: {purpose}").as_bytes(), &mut *key)
        .expect("32 bytes can always be derived");
    key
}

/// Something small, encrypted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Sealed {
    nonce: String,
    data: String,
}

/// Each purpose has its own key derived from `secret`. `about` is not hidden,
/// but opening works only with the same text.
pub fn seal(secret: &[u8], purpose: &str, about: &str, plain: &[u8]) -> Result<Sealed> {
    let nonce: [u8; 12] = random()?;
    let data = Aes256Gcm::new((&*derive(secret, purpose)).into())
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: about.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("encrypting failed"))?;
    Ok(Sealed {
        nonce: hex::encode(nonce),
        data: hex::encode(data),
    })
}

/// Nothing if the key is wrong or anything was changed.
pub fn unseal(
    secret: &[u8],
    purpose: &str,
    about: &str,
    sealed: &Sealed,
) -> Option<Zeroizing<Vec<u8>>> {
    let nonce: [u8; 12] = hex::decode(&sealed.nonce).ok()?.try_into().ok()?;
    let data = hex::decode(&sealed.data).ok()?;
    Aes256Gcm::new((&*derive(secret, purpose)).into())
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &data,
                aad: about.as_bytes(),
            },
        )
        .ok()
        .map(Zeroizing::new)
}

pub fn unseal_key(secret: &[u8], purpose: &str, about: &str, sealed: &Sealed) -> Option<Key> {
    let plain = unseal(secret, purpose, about, sealed)?;
    Some(Zeroizing::new(plain.as_slice().try_into().ok()?))
}

pub fn check_passphrase(passphrase: &str) -> Result<()> {
    ensure!(
        passphrase.chars().count() >= SHORTEST_PASSPHRASE,
        "choose a passphrase of at least {SHORTEST_PASSPHRASE} characters; several unrelated words work well"
    );
    let first = passphrase.chars().next();
    ensure!(
        passphrase.chars().any(|c| Some(c) != first),
        "the passphrase repeats a single character; choose another"
    );
    Ok(())
}

pub fn from_passphrase(passphrase: &str, salt: &str, rounds: u32) -> Result<Key> {
    ensure!(
        (FEWEST_ROUNDS..=MOST_ROUNDS).contains(&rounds),
        "the key file of the backup has values this app never writes; it was changed or damaged"
    );
    let salt = hex::decode(salt).context("the key file of the backup is damaged")?;
    // The same letters can be typed as different bytes on different systems.
    let text = Zeroizing::new(passphrase.nfkc().collect::<String>());
    let mut key = Key::default();
    pbkdf2::pbkdf2_hmac::<Sha256>(text.as_bytes(), &salt, rounds, &mut *key);
    Ok(key)
}

/// As many rounds as take this computer about a second.
pub fn measured_rounds() -> u32 {
    const SAMPLE: u32 = 100_000;
    let start = Instant::now();
    let mut out = [0; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(b"measuring", b"measuring", SAMPLE, &mut out);
    std::hint::black_box(out);
    let rounds = f64::from(SAMPLE) / start.elapsed().as_secs_f64().max(1e-6);
    (rounds as u32).clamp(FEWEST_ROUNDS, MOST_ROUNDS / 2)
}

// Without I, L, O and U, which are easy to misread.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn check_letters(code: &str) -> String {
    let digest = Sha256::digest(code.as_bytes());
    digest[..4]
        .iter()
        .map(|b| LETTERS[usize::from(b % 32)] as char)
        .collect()
}

/// 160 random bits as 32 letters, and 4 more that reveal a typing mistake.
pub fn new_recovery_code() -> Result<Zeroizing<String>> {
    let random = Zeroizing::new(random::<32>()?);
    // 256 is a multiple of 32, so every letter is equally likely.
    let mut code: String = random
        .iter()
        .map(|b| LETTERS[usize::from(b % 32)] as char)
        .collect();
    code.push_str(&check_letters(&code));
    let grouped: Vec<_> = code
        .as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).expect("only ASCII letters"))
        .collect();
    let grouped = Zeroizing::new(grouped.join("-"));
    code.zeroize();
    Ok(grouped)
}

/// The code without spaces and dashes, with easily confused letters put right.
pub fn read_recovery_code(typed: &str) -> Result<Zeroizing<String>> {
    let code: Zeroizing<String> = Zeroizing::new(
        typed
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            })
            .collect(),
    );
    ensure!(
        code.len() == 36 && code.bytes().all(|b| LETTERS.contains(&b)),
        "a recovery code has 9 groups of 4 letters or digits; check it for mistakes"
    );
    ensure!(
        check_letters(&code[..32]) == code[32..],
        "the recovery code has a typing mistake"
    );
    Ok(code)
}

/// Encrypts what is written to it, chunk by chunk.
pub struct Encrypt<W: Write> {
    out: W,
    cipher: EncryptorBE32<Aes256Gcm>,
    about: Vec<u8>,
    waiting: Zeroizing<Vec<u8>>,
}

impl<W: Write> Encrypt<W> {
    pub fn new(out: W, key: &Key, nonce: &[u8; 7], about: &[u8]) -> Self {
        let cipher = Aes256Gcm::new((&**key).into());
        Self {
            out,
            cipher: EncryptorBE32::from_aead(cipher, nonce.into()),
            about: about.to_vec(),
            waiting: Zeroizing::new(Vec::with_capacity(CHUNK)),
        }
    }

    /// Write the last chunk, which is marked as such.
    pub fn finish(mut self) -> Result<W> {
        let last = Payload {
            msg: self.waiting.as_slice(),
            aad: &self.about,
        };
        let data = self
            .cipher
            .encrypt_last(last)
            .map_err(|_| anyhow!("encrypting failed"))?;
        self.out.write_all(&data)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Encrypt<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // Only once more bytes follow is it known not to be the last chunk.
        if self.waiting.len() == CHUNK && !bytes.is_empty() {
            let next = Payload {
                msg: self.waiting.as_slice(),
                aad: &self.about,
            };
            let data = self
                .cipher
                .encrypt_next(next)
                .map_err(|_| io::Error::other("encrypting failed"))?;
            self.out.write_all(&data)?;
            self.waiting.clear();
        }
        let n = bytes.len().min(CHUNK - self.waiting.len());
        self.waiting.extend_from_slice(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads what `Encrypt` wrote. It ends only after the marked last chunk;
/// anything changed, moved, missing or added is an error before that.
pub struct Decrypt<R: BufRead> {
    input: R,
    cipher: Option<DecryptorBE32<Aes256Gcm>>,
    about: Vec<u8>,
    plain: Zeroizing<Vec<u8>>,
    at: usize,
}

impl<R: BufRead> Decrypt<R> {
    pub fn new(input: R, key: &Key, nonce: &[u8; 7], about: &[u8]) -> Self {
        let cipher = Aes256Gcm::new((&**key).into());
        Self {
            input,
            cipher: Some(DecryptorBE32::from_aead(cipher, nonce.into())),
            about: about.to_vec(),
            plain: Zeroizing::default(),
            at: 0,
        }
    }

    fn next(&mut self) -> io::Result<()> {
        let Some(mut cipher) = self.cipher.take() else {
            return Ok(());
        };
        let mut data = Vec::with_capacity(CHUNK + TAG);
        (&mut self.input)
            .take((CHUNK + TAG) as u64)
            .read_to_end(&mut data)?;
        let last = self.input.fill_buf()?.is_empty();
        let chunk = Payload {
            msg: data.as_slice(),
            aad: &self.about,
        };
        let plain = if last {
            cipher.decrypt_last(chunk)
        } else {
            let plain = cipher.decrypt_next(chunk);
            self.cipher = Some(cipher);
            plain
        };
        self.plain = Zeroizing::new(
            plain.map_err(|_| io::Error::other("the snapshot was changed, damaged or cut off"))?,
        );
        self.at = 0;
        Ok(())
    }
}

impl<R: BufRead> Read for Decrypt<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.at == self.plain.len() && !to.is_empty() {
            self.plain.clear();
            self.at = 0;
            self.next()?;
        }
        let n = to.len().min(self.plain.len() - self.at);
        to[..n].copy_from_slice(&self.plain[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
