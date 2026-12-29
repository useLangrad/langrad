//! Pairing of a browser with this computer, the sealed channel between them,
//! and merging of edits.
//!
//! Everything here is bytes in, bytes out. A relay that nobody has to trust
//! carries the bytes. The browser uses [`PairClient`] and [`LinkClient`], also
//! as WebAssembly; the computer uses `Devices`, `Pairing` and `Link`.
//!
//! # Pairing
//!
//! The computer shows a code such as `K7QMR-4XTPW`. The first half only names
//! the meeting place at the relay. The second half is told to the computer
//! inside the sealed channel. The code is not a key and no key is made from
//! it, so nothing the relay sees or stores lets it test guesses. A key made
//! from a short code (a Noise `psk`) would be open to that.
//!
//! The channel is `Noise_XX_25519_ChaChaPoly_SHA256`: neither side knows the
//! other yet, and both send their lasting public key. XX alone does not stop
//! a relay that sits in the middle with keys of its own, so both sides show a
//! number of six digits and the user compares them:
//!
//! 1. browser to computer: `e`
//! 2. computer to browser: `e, ee, s, es` and SHA-256 of a random value `a`
//! 3. browser to computer: `s, se` and the code, a name and a random value `b`
//! 4. computer to browser: `a`
//!
//! The number is made from the transcript of the handshake, `a` and `b`. The
//! computer is bound to `a` before it sees `b`, and the browser is bound to
//! its key and `b` before it sees `a`. So a relay in the middle cannot search
//! for keys that make the two numbers equal: it has one try in a million for
//! each code the user types, and fails in front of the user. This is the
//! numeric comparison known from Bluetooth and ZRTP. It protects only a user
//! who really compares.
//!
//! The code allows one question, and only a yes on the computer to that
//! question, with that number, adds the browser.
//!
//! # Use
//!
//! `Noise_XK_25519_ChaChaPoly_SHA256`, with the computer's key pinned in the
//! browser and the browser's key pinned on the computer. The browser proves
//! itself in the third message, which cannot be a replay, and nothing is done
//! before that. Each session has new keys, so a key stolen later does not open
//! recorded sessions.
//!
//! # What a hostile relay can do
//!
//! It sees the meeting place, times, sizes and network addresses. It can delay
//! or stop everything, and use up a code with wrong tries. If it pretends to be
//! the computer during pairing, it learns the name of the browser and the code,
//! and can then ask with it: the computer shows that question, with another
//! number than the browser.
//!
//! It cannot read or change a message, or get one accepted that was replayed,
//! reordered, cut or sent to another session: the first such message ends the
//! session. A relay that simply stops cannot be told from a lost connection,
//! but a message that did not arrive whole is never handed over, and an
//! orderly end is a sealed message of its own.

mod channel;
mod client;
#[cfg(not(target_family = "wasm"))]
mod devices;
#[cfg(not(target_family = "wasm"))]
mod host;
pub mod merge;
#[cfg(all(test, not(target_family = "wasm")))]
mod tests;

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub use client::{LinkClient, LinkStep, PairClient, PairStep, Paired};
#[cfg(not(target_family = "wasm"))]
pub use devices::{Address, Asking, Code, Device, Devices, Event};
#[cfg(not(target_family = "wasm"))]
pub use host::{Got, Link, Pairing};

/// The largest frame the relay carries.
pub const MAX_FRAME: usize = 32 * 1024;
/// The largest message, sent in as many frames as it needs.
pub const MAX_MESSAGE: usize = 2 * 1024 * 1024;

const PAIR: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const LINK: &str = "Noise_XK_25519_ChaChaPoly_SHA256";

/// What the user lets a device do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Look,
    /// Also ask questions and start work
    Work,
}

/// What a command needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Look,
    Work,
    /// Changing a project, paying, sending, publishing, settings: only on the
    /// computer itself, never from a device
    Computer,
}

impl Scope {
    pub fn allows(self, need: Need) -> bool {
        match need {
            Need::Look => true,
            Need::Work => self == Self::Work,
            Need::Computer => false,
        }
    }
}

/// Why the computer ended a pairing or a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Refusal {
    WrongCode,
    Refused,
    Ended,
    Closed,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::WrongCode => {
                "The code is wrong or no longer valid. Make a new one on the computer."
            }
            Self::Refused => "The computer did not approve this browser.",
            Self::Ended => {
                "This browser no longer has access. Pair it again with a new code from the computer."
            }
            Self::Closed => "The session has ended. Connect again.",
        })
    }
}

/// Letters and digits that are not mistaken for each other.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const HALF: usize = 5;

/// Both halves of a code, however it was typed.
fn halves(code: &str) -> Result<(String, String)> {
    let mut all = String::new();
    for c in code.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        ensure!(
            all.len() < 2 * HALF && c.is_ascii() && LETTERS.contains(&(c as u8)),
            "this is not a code; type the 10 letters and digits shown on the computer"
        );
        all.push(c);
    }
    ensure!(
        all.len() == 2 * HALF,
        "the code has 10 letters and digits; type all of them"
    );
    let secret = all.split_off(HALF);
    Ok((all, secret))
}

/// Where a browser with this code meets the computer. The relay may know it.
pub fn room(code: &str) -> Result<String> {
    Ok(halves(code)?.0)
}

/// Where a computer is reached. Only who has the secret can wait there.
pub fn address_of(secret: &str) -> String {
    hex(&digest("langrad address", &[secret.as_bytes()])[..16])
}

/// Each part has a fixed length, except for a single last one.
fn digest(purpose: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(purpose);
    h.update([0]);
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn promise(a: &[u8; 32]) -> [u8; 32] {
    digest("langrad promise", &[a])
}

/// The number both sides show.
fn number(transcript: &[u8], a: &[u8; 32], b: &[u8; 32]) -> String {
    let d = digest("langrad number", &[a, b, transcript]);
    let n = u64::from_be_bytes(d[..8].try_into().expect("8 bytes")) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| anyhow!("no source of random numbers: {e}"))?;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<[u8; 32]> {
    let wrong = || anyhow!("a key is damaged; pair the browser again");
    ensure!(
        s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()),
        wrong()
    );
    let mut b = [0; 32];
    for (i, b) in b.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| wrong())?;
    }
    Ok(b)
}
