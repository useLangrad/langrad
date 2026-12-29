//! The computer's half: one [`Pairing`] or [`Link`] for each connection.

use crate::{
    LINK, MAX_MESSAGE, PAIR, Refusal,
    channel::{Ask, Channel, Control, Item, read, write},
    devices::{Answer, Devices, SESSION, live},
    hex, number, promise, random, unhex,
};
use anyhow::{Context, Result, bail, ensure};
use snow::{Builder, HandshakeState};
use std::mem::replace;

/// A handshake that takes longer is given up.
const HANDSHAKE: i64 = 60;
const OVER: &str = "this connection has ended";

enum Pair {
    Hello(Box<HandshakeState>),
    Promised(Box<HandshakeState>, [u8; 32]),
    Waiting(Channel, String),
    Over,
}

/// A browser that wants to be paired, on one connection.
pub struct Pairing {
    state: Pair,
    room: String,
    began: i64,
}

impl Pairing {
    pub fn new(devices: &Devices, room: &str, now: i64) -> Result<Self> {
        let state = Builder::new(PAIR.parse()?)
            .prologue(room.as_bytes())?
            .local_private_key(&devices.key()?)?
            .build_responder()?;
        Ok(Self {
            state: Pair::Hello(Box::new(state)),
            room: room.to_string(),
            began: now,
        })
    }

    /// Gives the frames to send, in this order. After an error drop the
    /// connection.
    pub fn receive(&mut self, devices: &Devices, frame: &[u8], now: i64) -> Result<Vec<Vec<u8>>> {
        let state = replace(&mut self.state, Pair::Over);
        if !matches!(state, Pair::Waiting(..)) {
            ensure!(live(self.began, self.began + HANDSHAKE, now), OVER);
        }
        match state {
            Pair::Hello(mut state) => {
                ensure!(read(&mut state, frame)?.is_empty(), "not a browser");
                let a = random()?;
                let out = write(&mut state, &promise(&a))?;
                self.state = Pair::Promised(state, a);
                Ok(vec![out])
            }
            Pair::Promised(mut state, a) => {
                let ask = read(&mut state, frame)?;
                let ask: Ask = serde_json::from_slice(&ask).context("not a browser")?;
                let number = number(state.get_handshake_hash(), &a, &unhex(&ask.random)?);
                let key = hex(state.get_remote_static().context("not a browser")?);
                let mut channel = Channel::new(*state)?;
                let id = devices.ask(&self.room, &ask.secret, &key, &ask.name, &number, now)?;
                let Some(id) = id else {
                    return Ok(vec![channel.control(&Control::End(Refusal::WrongCode))?]);
                };
                let out = channel.control(&Control::Reveal(hex(&a)))?;
                self.state = Pair::Waiting(channel, id);
                Ok(vec![out])
            }
            Pair::Waiting(mut channel, id) => {
                // All a waiting browser can do is give up.
                devices.withdraw(&id, now)?;
                match channel.open(frame)? {
                    Item::Control(Control::End(_)) => Ok(vec![]),
                    _ => bail!("a browser that was not approved sent something"),
                }
            }
            Pair::Over => bail!(OVER),
        }
    }

    /// Call this about every second. Gives the user's answer once it is there.
    pub fn poll(&mut self, devices: &Devices, now: i64) -> Result<Vec<Vec<u8>>> {
        let Pair::Waiting(channel, id) = &mut self.state else {
            if !live(self.began, self.began + HANDSHAKE, now) {
                self.state = Pair::Over;
            }
            return Ok(vec![]);
        };
        let answer = match devices.answer(id, now)? {
            Answer::Waiting => return Ok(vec![]),
            Answer::Yes(d) => Control::Paired {
                address: devices.address()?.address,
                scope: d.scope,
                name: d.name,
            },
            Answer::No => Control::End(Refusal::Refused),
        };
        let out = channel.control(&answer)?;
        self.state = Pair::Over;
        Ok(vec![out])
    }

    pub fn over(&self) -> bool {
        matches!(self.state, Pair::Over)
    }

    /// The connection ended: nobody waits for an answer any more.
    pub fn leave(&mut self, devices: &Devices, now: i64) -> Result<()> {
        if let Pair::Waiting(_, id) = replace(&mut self.state, Pair::Over) {
            devices.withdraw(&id, now)?;
        }
        Ok(())
    }
}

enum State {
    Hello(Box<HandshakeState>),
    Asked(Box<HandshakeState>),
    Open {
        channel: Channel,
        device: String,
        expires: i64,
    },
    Over,
}

/// One session of a paired browser, on one connection. The user can take the
/// access away at any moment, so it is looked up for every message.
pub struct Link {
    state: State,
    began: i64,
}

/// What came out of a frame.
#[derive(Debug, Default, PartialEq)]
pub struct Got {
    /// Frames to send, in this order
    pub send: Vec<Vec<u8>>,
    /// A whole message from the device
    pub message: Option<Vec<u8>>,
}

impl Link {
    pub fn new(devices: &Devices, now: i64) -> Result<Self> {
        let state = Builder::new(LINK.parse()?)
            .prologue(devices.address()?.address.as_bytes())?
            .local_private_key(&devices.key()?)?
            .build_responder()?;
        Ok(Self {
            state: State::Hello(Box::new(state)),
            began: now,
        })
    }

    /// After an error drop the connection.
    pub fn receive(&mut self, devices: &Devices, frame: &[u8], now: i64) -> Result<Got> {
        if let State::Open { .. } = self.state {
            let send = self.poll(devices, now)?;
            if !send.is_empty() {
                return Ok(Got {
                    send,
                    message: None,
                });
            }
        } else {
            ensure!(live(self.began, self.began + HANDSHAKE, now), OVER);
        }
        match replace(&mut self.state, State::Over) {
            State::Hello(mut state) => {
                ensure!(read(&mut state, frame)?.is_empty(), "not a browser");
                let out = write(&mut state, b"")?;
                self.state = State::Asked(state);
                Ok(Got {
                    send: vec![out],
                    message: None,
                })
            }
            State::Asked(mut state) => {
                ensure!(read(&mut state, frame)?.is_empty(), "not a browser");
                let key = hex(state.get_remote_static().context("not a browser")?);
                let mut channel = Channel::new(*state)?;
                let out = match devices.begin(&key, now)? {
                    Err(why) => channel.control(&Control::End(why))?,
                    Ok(d) => {
                        let expires = now + SESSION;
                        let ready = Control::Ready {
                            scope: d.scope,
                            expires,
                        };
                        let out = channel.control(&ready)?;
                        self.state = State::Open {
                            channel,
                            device: d.id,
                            expires,
                        };
                        out
                    }
                };
                Ok(Got {
                    send: vec![out],
                    message: None,
                })
            }
            State::Open {
                mut channel,
                device,
                expires,
            } => {
                let message = match channel.open(frame)? {
                    Item::Message(m) => Some(m),
                    Item::Part => None,
                    Item::Control(Control::End(_)) => return Ok(Got::default()),
                    Item::Control(_) => bail!("unexpected message from a device"),
                };
                devices.saw(&device, now)?;
                self.state = State::Open {
                    channel,
                    device,
                    expires,
                };
                Ok(Got {
                    send: vec![],
                    message,
                })
            }
            State::Over => bail!(OVER),
        }
    }

    /// The frames to send, in this order. If the access was taken away, they
    /// only say so and the message is not in them.
    pub fn send(&mut self, devices: &Devices, message: &[u8], now: i64) -> Result<Vec<Vec<u8>>> {
        ensure!(
            message.len() <= MAX_MESSAGE,
            "this message is too large to send"
        );
        let end = self.poll(devices, now)?;
        if !end.is_empty() {
            return Ok(end);
        }
        match &mut self.state {
            State::Open { channel, .. } => channel.seal(message),
            _ => bail!(OVER),
        }
    }

    /// Call this about every second. Ends the session once the device was
    /// revoked or the session is too old, and gives the frame that says so.
    pub fn poll(&mut self, devices: &Devices, now: i64) -> Result<Vec<Vec<u8>>> {
        let State::Open {
            channel,
            device,
            expires,
        } = &mut self.state
        else {
            if !live(self.began, self.began + HANDSHAKE, now) {
                self.state = State::Over;
            }
            return Ok(vec![]);
        };
        let why = if !devices.access(device, now)? {
            Refusal::Ended
        } else if !live(self.began, *expires, now) {
            Refusal::Closed
        } else {
            return Ok(vec![]);
        };
        let out = channel.control(&Control::End(why));
        self.state = State::Over;
        Ok(vec![out?])
    }

    /// The device, once it has proved itself.
    pub fn device(&self) -> Option<&str> {
        match &self.state {
            State::Open { device, .. } => Some(device),
            _ => None,
        }
    }

    pub fn over(&self) -> bool {
        matches!(self.state, State::Over)
    }
}
