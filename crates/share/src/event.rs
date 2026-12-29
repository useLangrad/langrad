//! Signed events in the form that Nostr relays pass on (NIP-01), and sealing.

use anyhow::{Context, Result, ensure};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hkdf::Hkdf;
use k256::{
    PublicKey, SecretKey,
    ecdh::diffie_hellman,
    schnorr::{Signature, SigningKey, VerifyingKey},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    pub id: String,
    pub pubkey: String,
    pub created_at: u64,
    pub kind: u32,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub sig: String,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    ensure!(
        text.len().is_multiple_of(2)
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "not hexadecimal"
    );
    (0..text.len() / 2)
        .map(|i| Ok(u8::from_str_radix(&text[2 * i..2 * i + 2], 16)?))
        .collect()
}

fn verifying(public: &str) -> Result<VerifyingKey> {
    ensure!(public.len() == 64, "not a key");
    VerifyingKey::from_bytes(&unhex(public)?)
        .ok()
        .context("not a key")
}

pub(crate) fn is_key(text: &str) -> bool {
    verifying(text).is_ok()
}

/// The public key as it stands in links, for a saved secret
pub fn public_key(secret: &str) -> Result<String> {
    Ok(Key::from_hex(secret)?.public())
}

impl Event {
    fn digest(&self) -> [u8; 32] {
        let all = json!([
            0,
            self.pubkey,
            self.created_at,
            self.kind,
            self.tags,
            self.content
        ]);
        Sha256::digest(all.to_string()).into()
    }

    /// The number and the signature must fit everything in the event.
    pub fn check(&self) -> Result<()> {
        let digest = self.digest();
        ensure!(hex(&digest) == self.id, "this event was changed");
        let sig = Signature::try_from(unhex(&self.sig)?.as_slice())
            .ok()
            .context("not a signature")?;
        verifying(&self.pubkey)?
            .verify_raw(&digest, &sig)
            .ok()
            .context("wrong signature")
    }

    pub fn tag(&self, name: &str) -> Option<&String> {
        let mut found = self
            .tags
            .iter()
            .filter(|t| t.first().is_some_and(|n| n == name));
        found.next()?.get(1)
    }
}

/// A secret key. It is never shown by accident.
pub struct Key(SigningKey);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Key of {}", self.public())
    }
}

impl Key {
    pub fn from_bytes(bytes: &[u8; 32]) -> Result<Self> {
        Ok(Self(
            SigningKey::from_bytes(bytes)
                .ok()
                .context("this number cannot be a key; make another")?,
        ))
    }

    pub fn from_hex(text: &str) -> Result<Self> {
        let raw = unhex(text.trim())?;
        Self::from_bytes(raw.as_slice().try_into().context("not a key")?)
    }

    /// For saving in a private file
    pub fn secret(&self) -> String {
        hex(&self.0.to_bytes())
    }

    pub fn public(&self) -> String {
        hex(&self.0.verifying_key().to_bytes())
    }

    pub fn sign(
        &self,
        kind: u32,
        tags: Vec<Vec<String>>,
        content: String,
        created_at: u64,
        random: &[u8; 32],
    ) -> Result<Event> {
        let mut e = Event {
            id: String::new(),
            pubkey: self.public(),
            created_at,
            kind,
            tags,
            content,
            sig: String::new(),
        };
        let digest = e.digest();
        e.id = hex(&digest);
        let sig = self
            .0
            .sign_raw(&digest, random)
            .ok()
            .context("signing failed")?;
        e.sig = hex(&sig.to_bytes());
        Ok(e)
    }

    /// The same secret on both sides, from one's own key and the other's
    /// public key
    fn cipher(&self, other: &str) -> Result<XChaCha20Poly1305> {
        let secret = SecretKey::from(self.0.as_nonzero_scalar());
        let public = PublicKey::from(verifying(other)?);
        let shared = diffie_hellman(secret.to_nonzero_scalar(), public.as_affine());
        let mut key = [0; 32];
        Hkdf::<Sha256>::new(Some(b"langrad share 1"), shared.raw_secret_bytes())
            .expand(b"message", &mut key)
            .ok()
            .context("no key")?;
        Ok(XChaCha20Poly1305::new(&key.into()))
    }

    /// Bound to the direction, so a message cannot be sent back as an answer.
    pub(crate) fn seal(&self, to: &str, text: &[u8], nonce: &[u8; 24]) -> Result<String> {
        let way = format!("{}>{to}", self.public());
        let part = Payload {
            msg: text,
            aad: way.as_bytes(),
        };
        let body = self
            .cipher(to)?
            .encrypt(XNonce::from_slice(nonce), part)
            .ok()
            .context("sealing failed")?;
        Ok(format!("{}{}", hex(nonce), hex(&body)))
    }

    pub(crate) fn open(&self, from: &str, sealed: &str) -> Result<Vec<u8>> {
        let raw = unhex(sealed)?;
        ensure!(raw.len() > 24, "wrong message");
        let (nonce, body) = raw.split_at(24);
        let way = format!("{from}>{}", self.public());
        let part = Payload {
            msg: body,
            aad: way.as_bytes(),
        };
        self.cipher(from)?
            .decrypt(XNonce::from_slice(nonce), part)
            .ok()
            .context("this message was not sealed for us")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// First example of BIP-340, which defines these signatures
    #[test]
    fn signatures_follow_the_standard() {
        let mut secret = [0; 32];
        secret[31] = 3;
        let key = Key::from_bytes(&secret).unwrap();
        assert_eq!(
            key.public(),
            "f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9"
        );
        let sig = key.0.sign_raw(&[0; 32], &[0; 32]).unwrap();
        assert!(hex(&sig.to_bytes()).starts_with("e907831f80848d1069a5371b402410364bdf1c5f"));
    }

    #[test]
    fn secrets_are_not_printed() {
        let key = Key::from_bytes(&[5; 32]).unwrap();
        assert!(!format!("{key:?}").contains(&key.secret()));
        assert!(Key::from_hex(&key.secret()).is_ok());
        assert!(Key::from_bytes(&[0; 32]).is_err());
    }
}
