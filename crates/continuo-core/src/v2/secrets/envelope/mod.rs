//! Business files use X25519 only. The single scrypt envelope contains only
//! the independent recovery identity. No error from a crypto parser crosses
//! this boundary.
use super::{blocked, invalid, MAX};
use crate::Result;
use age::{
    armor::ArmoredReader,
    secrecy::{ExposeSecret, SecretString},
    x25519::{Identity, Recipient},
    Decryptor, Encryptor,
};
use rand::{rngs::OsRng, Rng};
use std::io::{Read, Write};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<Vec<u8>>;

/// A private channel supplied by the interactive host. Never put its return
/// values in a request, confirmation summary, journal, or response.
pub trait LocalInput {
    fn retype(&self, displayed_once: &SecretString) -> Result<SecretString>;
    fn passphrase(&self) -> Result<SecretString>;
    fn value(&self, id: &str) -> Result<Secret>;
}

pub(super) fn public(s: &str) -> Result<Recipient> {
    let key: Recipient = s.parse().map_err(|_| invalid())?;
    if key.to_string() != s {
        return Err(invalid());
    }
    Ok(key)
}
pub(super) fn identity(bytes: &[u8]) -> Result<Identity> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(blocked)
}

pub(super) fn check_wrapped(bytes: &[u8]) -> Result<()> {
    let decryptor = Decryptor::new(ArmoredReader::new(bytes)).map_err(|_| invalid())?;
    if !decryptor.is_scrypt() {
        return Err(invalid());
    }
    Ok(())
}

fn seal(cipher: Encryptor, data: &[u8]) -> Result<Vec<u8>> {
    if data.len() > MAX {
        return Err(invalid());
    }
    let mut out = cipher.wrap_output(Vec::new()).map_err(|_| blocked())?;
    out.write_all(data).map_err(|_| blocked())?;
    out.finish().map_err(|_| blocked())
}
pub(super) fn encrypt(data: &[u8], recipients: &[Recipient]) -> Result<Vec<u8>> {
    let enc = Encryptor::with_recipients(recipients.iter().map(|r| r as &dyn age::Recipient))
        .map_err(|_| blocked())?;
    seal(enc, data)
}
fn open(data: &[u8], id: &dyn age::Identity, scrypt: bool) -> Result<Secret> {
    let dec = Decryptor::new(ArmoredReader::new(data)).map_err(|_| blocked())?;
    if dec.is_scrypt() != scrypt {
        return Err(blocked());
    }
    let stream = dec.decrypt(std::iter::once(id)).map_err(|_| blocked())?;
    let mut clear = Zeroizing::new(Vec::with_capacity(data.len().min(MAX) + 1));
    stream
        .take(data.len().min(MAX) as u64 + 1)
        .read_to_end(&mut clear)
        .map_err(|_| blocked())?;
    if clear.len() > MAX {
        return Err(invalid());
    }
    Ok(clear)
}
pub(super) fn decrypt(data: &[u8], id: &Identity) -> Result<Secret> {
    open(data, id, false)
}

fn phrase() -> SecretString {
    // Six independently generated pronounceable words, each made of four
    // consonant/vowel pairs. Uniform OS randomness for each letter.
    let mut s = String::with_capacity(53);
    for i in 0..6 {
        if i > 0 {
            s.push('-');
        }
        for _ in 0..4 {
            for alphabet in [b"bcdfghjklmnprstv".as_slice(), b"aeiou"] {
                s.push(alphabet[OsRng.gen_range(0..alphabet.len())] as char);
            }
        }
    }
    s.into()
}
pub(super) fn create(input: &dyn LocalInput) -> Result<(String, Vec<u8>)> {
    let password = phrase();
    let again = input.retype(&password).map_err(|_| blocked())?;
    if again.expose_secret() != password.expose_secret() {
        return Err(blocked());
    }
    let key = Identity::generate();
    let wrapped = seal(
        Encryptor::with_user_passphrase(password),
        key.to_string().expose_secret().as_bytes(),
    )?;
    Ok((key.to_public().to_string(), wrapped))
}
pub(super) fn recover(input: &dyn LocalInput, data: &[u8], expected: &str) -> Result<Identity> {
    let scrypt = age::scrypt::Identity::new(input.passphrase().map_err(|_| blocked())?);
    check_wrapped(data)
        .map_err(|_| crate::v2::contract::Code::Blocked.err("恢复私钥包装格式损坏"))?;
    let key = identity(
        &open(data, &scrypt, true)
            .map_err(|_| crate::v2::contract::Code::Blocked.err("恢复口令或私钥包装验证失败"))?,
    )?;
    if key.to_public().to_string() != expected {
        return Err(blocked());
    }
    Ok(key)
}
