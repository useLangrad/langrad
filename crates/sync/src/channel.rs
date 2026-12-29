//! The sealed channel after a handshake: whole messages in, frames out.

use crate::{MAX_FRAME, MAX_MESSAGE, Refusal, Scope};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use snow::{HandshakeState, TransportState};

const TAG: usize = 16;
/// What fits in a frame beside the tag and the kind.
const PART: usize = MAX_FRAME - TAG - 1;

const MORE: u8 = 0;
const LAST: u8 = 1;
const CONTROL: u8 = 2;

/// What the two halves tell each other, apart from the user's messages.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    /// Opens the promise of the second handshake message
    Reveal(String),
    Paired {
        address: String,
        scope: Scope,
        name: String,
    },
    Ready {
        scope: Scope,
        expires: i64,
    },
    End(Refusal),
}

#[derive(Debug, PartialEq)]
pub enum Item {
    Message(Vec<u8>),
    Control(Control),
    Part,
}

pub struct Channel {
    state: TransportState,
    parts: Vec<u8>,
    broken: bool,
}

const BROKEN: &str = "a message was changed, lost or repeated on the way; connect again";

impl Channel {
    pub fn new(handshake: HandshakeState) -> Result<Self> {
        Ok(Self {
            state: handshake.into_transport_mode()?,
            parts: Vec::new(),
            broken: false,
        })
    }

    fn frame(&mut self, kind: u8, part: &[u8]) -> Result<Vec<u8>> {
        ensure!(!self.broken, BROKEN);
        let plain = [&[kind], part].concat();
        let mut out = vec![0; plain.len() + TAG];
        let n = self.state.write_message(&plain, &mut out)?;
        out.truncate(n);
        Ok(out)
    }

    /// Send the frames in this order, each exactly once.
    pub fn seal(&mut self, message: &[u8]) -> Result<Vec<Vec<u8>>> {
        ensure!(
            message.len() <= MAX_MESSAGE,
            "this message is too large to send"
        );
        let mut frames = Vec::new();
        let mut rest = message;
        while rest.len() > PART {
            let (part, after) = rest.split_at(PART);
            frames.push(self.frame(MORE, part)?);
            rest = after;
        }
        frames.push(self.frame(LAST, rest)?);
        Ok(frames)
    }

    pub fn control(&mut self, c: &Control) -> Result<Vec<u8>> {
        self.frame(CONTROL, &serde_json::to_vec(c)?)
    }

    /// Frames count themselves, so only the next one in order opens. After the
    /// first that does not, the channel is useless.
    pub fn open(&mut self, frame: &[u8]) -> Result<Item> {
        ensure!(!self.broken, BROKEN);
        let item = self.read(frame);
        if item.is_err() {
            self.broken = true;
            self.parts = Vec::new();
        }
        item
    }

    fn read(&mut self, frame: &[u8]) -> Result<Item> {
        ensure!(frame.len() <= MAX_FRAME, "a frame is too large");
        let mut plain = vec![0; frame.len()];
        let n = self
            .state
            .read_message(frame, &mut plain)
            .ok()
            .context(BROKEN)?;
        let (kind, part) = plain[..n].split_first().context(BROKEN)?;
        match *kind {
            MORE | LAST => {
                // Empty parts would keep the reader busy for nothing.
                ensure!(*kind == LAST || part.len() == PART, BROKEN);
                ensure!(
                    self.parts.len() + part.len() <= MAX_MESSAGE,
                    "a message is too large"
                );
                self.parts.extend_from_slice(part);
                Ok(if *kind == LAST {
                    Item::Message(std::mem::take(&mut self.parts))
                } else {
                    Item::Part
                })
            }
            CONTROL => {
                ensure!(self.parts.is_empty(), BROKEN);
                Ok(Item::Control(
                    serde_json::from_slice(part).ok().context(BROKEN)?,
                ))
            }
            _ => bail!(BROKEN),
        }
    }
}

/// One handshake message with a small payload.
pub fn write(state: &mut HandshakeState, payload: &[u8]) -> Result<Vec<u8>> {
    let mut out = vec![0; payload.len() + 256];
    let n = state.write_message(payload, &mut out)?;
    out.truncate(n);
    Ok(out)
}

pub fn read(state: &mut HandshakeState, frame: &[u8]) -> Result<Vec<u8>> {
    ensure!(frame.len() <= 2048, "a frame is too large");
    let mut out = vec![0; frame.len()];
    let n = state
        .read_message(frame, &mut out)
        .ok()
        .context("the other side could not prove who it is; connect again")?;
    out.truncate(n);
    Ok(out)
}

/// The third pairing message.
#[derive(Serialize, Deserialize)]
pub struct Ask {
    pub secret: String,
    pub name: String,
    pub random: String,
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use snow::Builder;

    pub fn pair() -> (Channel, Channel) {
        let new = || Builder::new("Noise_NN_25519_ChaChaPoly_SHA256".parse().unwrap());
        let mut a = new().build_initiator().unwrap();
        let mut b = new().build_responder().unwrap();
        let m = write(&mut a, b"").unwrap();
        read(&mut b, &m).unwrap();
        let m = write(&mut b, b"").unwrap();
        read(&mut a, &m).unwrap();
        (Channel::new(a).unwrap(), Channel::new(b).unwrap())
    }

    #[test]
    fn messages_of_every_size_arrive_whole() {
        let (mut a, mut b) = pair();
        for size in [0, 1, PART - 1, PART, PART + 1, 3 * PART, MAX_MESSAGE] {
            let message: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let frames = a.seal(&message).unwrap();
            let (last, first) = frames.split_last().unwrap();
            for f in first {
                assert_eq!(f.len(), MAX_FRAME);
                assert_eq!(b.open(f).unwrap(), Item::Part);
            }
            assert!(b.open(last).unwrap() == Item::Message(message));
        }
        assert!(a.seal(&vec![0; MAX_MESSAGE + 1]).is_err());
        // Refusing to send breaks nothing.
        let f = a.seal(b"still works").unwrap();
        assert_eq!(b.open(&f[0]).unwrap(), Item::Message(b"still works".into()));
    }

    #[test]
    fn replayed_reordered_cut_and_changed_frames_end_the_channel() {
        type Attack = fn(&mut Channel, Vec<Vec<u8>>) -> Vec<u8>;
        let attacks: [(&str, Attack); 6] = [
            ("replayed", |b, f| {
                b.open(&f[0]).unwrap();
                f[0].clone()
            }),
            ("reordered", |_, f| f[1].clone()),
            ("cut", |_, f| f[0][..f[0].len() - 1].to_vec()),
            ("changed", |_, mut f| {
                f[0][0] ^= 1;
                f[0].clone()
            }),
            ("empty", |_, _| vec![]),
            ("too large", |_, _| vec![0; MAX_FRAME + 1]),
        ];
        for (name, attack) in attacks {
            let (mut a, mut b) = pair();
            let frames = vec![
                a.seal(b"one").unwrap().remove(0),
                a.seal(b"two").unwrap().remove(0),
            ];
            let bad = attack(&mut b, frames.clone());
            assert!(b.open(&bad).is_err(), "{name}");
            assert!(b.open(&frames[0]).is_err(), "{name}: used after that");
            assert!(b.open(&frames[1]).is_err(), "{name}: used after that");
            assert!(b.seal(b"x").is_err(), "{name}");
        }
    }

    #[test]
    fn a_paired_device_cannot_send_endless_or_odd_messages() {
        let (mut a, mut b) = pair();
        let mut result = Ok(Item::Part);
        for _ in 0..=MAX_MESSAGE / PART {
            let f = a.frame(MORE, &[0; PART]).unwrap();
            result = b.open(&f);
        }
        assert!(result.unwrap_err().to_string().contains("too large"));

        type Bad = fn(&mut Channel) -> Vec<u8>;
        let bad: [Bad; 4] = [
            |a| a.frame(MORE, b"").unwrap(),
            |a| a.frame(9, b"x").unwrap(),
            |a| a.frame(CONTROL, b"{\"other\":1}").unwrap(),
            |a| a.frame(CONTROL, &[b'['; 30_000]).unwrap(),
        ];
        for (i, bad) in bad.iter().enumerate() {
            let (mut a, mut b) = pair();
            assert!(b.open(&bad(&mut a)).is_err(), "{i}");
        }
        // The end of a session cannot be slipped into half a message.
        let (mut a, mut b) = pair();
        b.open(&a.frame(MORE, &[0; PART]).unwrap()).unwrap();
        let end = a.control(&Control::End(Refusal::Closed)).unwrap();
        assert!(b.open(&end).is_err());
    }
}
