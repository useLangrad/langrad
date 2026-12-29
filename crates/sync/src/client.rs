//! The browser's half. It keeps no files: the page stores [`Paired`].

use crate::{
    LINK, PAIR, Refusal, Scope,
    channel::{Ask, Channel, Control, Item, read, write},
    halves, hex, number, promise, random, unhex,
};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState};
use std::mem::replace;

/// What a browser keeps after pairing. It holds the browser's private key:
/// whoever has it has the browser's access until it is revoked.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Paired {
    pub address: String,
    pub scope: Scope,
    pub name: String,
    key: String,
    computer: String,
}

pub enum PairStep {
    /// Pass this on
    Send(Vec<u8>),
    /// Show this number and wait
    Compare(String),
    Paired(Paired),
    Refused(Refusal),
}

enum Pair {
    Hello(Box<HandshakeState>),
    Asked {
        channel: Channel,
        promise: [u8; 32],
        random: [u8; 32],
        transcript: Vec<u8>,
        computer: String,
    },
    Waiting {
        channel: Channel,
        computer: String,
    },
    Over,
}

/// Pairs once. After any error start again with a new code; never do so without
/// the user, because each try is one chance for whoever is in the middle.
pub struct PairClient {
    state: Pair,
    key: String,
    secret: String,
    name: String,
}

const OVER: &str = "this has ended; start again";

impl PairClient {
    /// Also gives the first frame to send.
    pub fn start(code: &str, name: &str) -> Result<(Self, Vec<u8>)> {
        let (room, secret) = halves(code)?;
        let key = Builder::new(PAIR.parse()?).generate_keypair()?.private;
        let mut state = Builder::new(PAIR.parse()?)
            .prologue(room.as_bytes())?
            .local_private_key(&key)?
            .build_initiator()?;
        let first = write(&mut state, b"")?;
        let client = Self {
            state: Pair::Hello(Box::new(state)),
            key: hex(&key),
            secret,
            name: name.chars().take(100).collect(),
        };
        Ok((client, first))
    }

    pub fn receive(&mut self, frame: &[u8]) -> Result<PairStep> {
        // An error on the way leaves it over.
        match replace(&mut self.state, Pair::Over) {
            Pair::Hello(mut state) => {
                let promise = read(&mut state, frame)?;
                let Ok(promise) = promise.try_into() else {
                    bail!("this is not a computer that can be paired");
                };
                let random = random()?;
                let ask = Ask {
                    secret: self.secret.clone(),
                    name: self.name.clone(),
                    random: hex(&random),
                };
                let out = write(&mut state, &serde_json::to_vec(&ask)?)?;
                self.state = Pair::Asked {
                    promise,
                    random,
                    transcript: state.get_handshake_hash().to_vec(),
                    computer: hex(state.get_remote_static().unwrap_or_default()),
                    channel: Channel::new(*state)?,
                };
                Ok(PairStep::Send(out))
            }
            Pair::Asked {
                mut channel,
                promise: promised,
                random,
                transcript,
                computer,
            } => match channel.open(frame)? {
                Item::Control(Control::Reveal(a)) => {
                    let a = unhex(&a)?;
                    ensure!(
                        promise(&a) == promised,
                        "the computer could not prove who it is; make a new code"
                    );
                    self.state = Pair::Waiting { channel, computer };
                    Ok(PairStep::Compare(number(&transcript, &a, &random)))
                }
                Item::Control(Control::End(why)) => Ok(PairStep::Refused(why)),
                _ => bail!("unexpected answer from the computer; make a new code"),
            },
            Pair::Waiting {
                mut channel,
                computer,
            } => match channel.open(frame)? {
                Item::Control(Control::Paired {
                    address,
                    scope,
                    name,
                }) => Ok(PairStep::Paired(Paired {
                    address,
                    scope,
                    name,
                    key: self.key.clone(),
                    computer,
                })),
                Item::Control(Control::End(why)) => Ok(PairStep::Refused(why)),
                _ => bail!("unexpected answer from the computer; make a new code"),
            },
            Pair::Over => bail!(OVER),
        }
    }

    /// Take the question back. Gives the last frame to send.
    pub fn cancel(&mut self) -> Result<Vec<u8>> {
        match replace(&mut self.state, Pair::Over) {
            Pair::Waiting { mut channel, .. } | Pair::Asked { mut channel, .. } => {
                channel.control(&Control::End(Refusal::Closed))
            }
            _ => bail!(OVER),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum LinkStep {
    /// Pass this on
    Send(Vec<u8>),
    /// Messages can be sent now. Start a new session before this one expires.
    Ready {
        scope: Scope,
        expires: i64,
    },
    Message(Vec<u8>),
    /// Part of a longer message
    Nothing,
    Closed(Refusal),
}

enum State {
    Hello(Box<HandshakeState>),
    Proved(Channel),
    Open(Channel),
    Over,
}

/// One session of a paired browser.
pub struct LinkClient(State);

impl LinkClient {
    /// Also gives the first frame to send.
    pub fn start(paired: &Paired) -> Result<(Self, Vec<u8>)> {
        let mut state = Builder::new(LINK.parse()?)
            .prologue(paired.address.as_bytes())?
            .local_private_key(&unhex(&paired.key)?)?
            .remote_public_key(&unhex(&paired.computer)?)?
            .build_initiator()?;
        let first = write(&mut state, b"")?;
        Ok((Self(State::Hello(Box::new(state))), first))
    }

    pub fn receive(&mut self, frame: &[u8]) -> Result<LinkStep> {
        match replace(&mut self.0, State::Over) {
            State::Hello(mut state) => {
                read(&mut state, frame)?;
                let out = write(&mut state, b"")?;
                self.0 = State::Proved(Channel::new(*state)?);
                Ok(LinkStep::Send(out))
            }
            State::Proved(mut channel) => match channel.open(frame)? {
                Item::Control(Control::Ready { scope, expires }) => {
                    self.0 = State::Open(channel);
                    Ok(LinkStep::Ready { scope, expires })
                }
                Item::Control(Control::End(why)) => Ok(LinkStep::Closed(why)),
                _ => bail!("unexpected answer from the computer; connect again"),
            },
            State::Open(mut channel) => {
                let step = match channel.open(frame)? {
                    Item::Message(m) => LinkStep::Message(m),
                    Item::Part => LinkStep::Nothing,
                    Item::Control(Control::End(why)) => return Ok(LinkStep::Closed(why)),
                    _ => bail!("unexpected answer from the computer; connect again"),
                };
                self.0 = State::Open(channel);
                Ok(step)
            }
            State::Over => bail!(OVER),
        }
    }

    /// The frames to send, in this order.
    pub fn send(&mut self, message: &[u8]) -> Result<Vec<Vec<u8>>> {
        match &mut self.0 {
            State::Open(channel) => channel.seal(message),
            State::Over => bail!(OVER),
            _ => bail!("not connected yet; wait until the computer is ready"),
        }
    }

    /// Ends the session. Gives the last frame to send.
    pub fn close(&mut self) -> Result<Vec<u8>> {
        match replace(&mut self.0, State::Over) {
            State::Open(mut channel) | State::Proved(mut channel) => {
                channel.control(&Control::End(Refusal::Closed))
            }
            _ => bail!(OVER),
        }
    }
}
