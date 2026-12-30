//! What the library `crypto` is built on. The algorithms come from the RustCrypto and dalek projects.

use crate::ir::Builtin;
use crate::runtime::Value;
use argon2::password_hash::{phc::PasswordHash, PasswordVerifier};
use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hmac::Mac;
use sha2::Digest;
use std::rc::Rc;

/// Random numbers from the operating system, which nobody can predict.
#[derive(Default)]
pub struct Random {
    /// Asking for many at once is much faster.
    ready: Vec<u64>,
}

impl Random {
    pub fn next(&mut self) -> u64 {
        if self.ready.is_empty() {
            let mut b = [0u8; 2048];
            getrandom::fill(&mut b).expect("the operating system has random numbers");
            self.ready.extend(b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().expect("8 bytes"))));
        }
        self.ready.pop().expect("just filled")
    }
}

fn sized<const N: usize>(b: &[u8], what: &str) -> Result<[u8; N], String> {
    b.try_into().map_err(|_| format!("{what} must have {N} bytes, not {}", b.len()))
}

pub fn call(b: Builtin, first: &Value, more: &[Value]) -> Result<Value, String> {
    let raw = |b: Vec<u8>| Value::Bytes(Rc::new(b));
    Ok(match (b, first, more) {
        (Builtin::Hash, Value::Str(kind), [Value::Bytes(data)]) => raw(match kind.as_str() {
            "sha256" => sha2::Sha256::digest(&**data).to_vec(),
            "sha512" => sha2::Sha512::digest(&**data).to_vec(),
            "sha1" => sha1::Sha1::digest(&**data).to_vec(),
            "md5" => md5::Md5::digest(&**data).to_vec(),
            kind => unreachable!("the library has no hash {kind}"),
        }),
        (Builtin::Hmac, Value::Bytes(key), [Value::Bytes(data)]) => {
            let mut mac = <hmac::Hmac<sha2::Sha256> as KeyInit>::new_from_slice(key).expect("any length works");
            mac.update(data);
            raw(mac.finalize().into_bytes().to_vec())
        }
        // Takes the same time wherever the first difference is, so it can't be used to guess a secret.
        (Builtin::Same, Value::Bytes(a), [Value::Bytes(b)]) => {
            let differences = a.iter().zip(b.iter()).fold(0, |d, (a, b)| std::hint::black_box(d | (a ^ b)));
            Value::Bool(a.len() == b.len() && differences == 0)
        }
        // The default settings are the ones that OWASP recommends: 19 MiB and two rounds.
        (Builtin::Argon2, Value::Str(password), [Value::Bytes(salt)]) => {
            let mut key = [0u8; 32];
            Argon2::default().hash_password_into(password.as_bytes(), salt, &mut key).map_err(|e| e.to_string())?;
            raw(key.to_vec())
        }
        (Builtin::CheckArgon2, Value::Str(password), [Value::Str(hash)]) => Value::Bool(
            PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok()),
        ),
        (Builtin::Seal | Builtin::Open, Value::Bytes(key), [Value::Bytes(nonce), Value::Bytes(data)]) => {
            let cipher = XChaCha20Poly1305::new(&Key::from(sized::<32>(key, "the key")?));
            let nonce = XNonce::from(sized::<24>(nonce, "the nonce")?);
            match b {
                Builtin::Seal => raw(cipher.encrypt(&nonce, data.as_slice()).map_err(|_| "this is too much to encrypt")?),
                _ => cipher.decrypt(&nonce, data.as_slice()).map_or(Value::None, |b| Value::Some(Rc::new(raw(b)))),
            }
        }
        (Builtin::PublicKey, Value::Bytes(key), []) => {
            raw(SigningKey::from_bytes(&sized(key, "the key")?).verifying_key().to_bytes().to_vec())
        }
        (Builtin::Sign, Value::Bytes(key), [Value::Bytes(data)]) => {
            raw(SigningKey::from_bytes(&sized(key, "the key")?).sign(data).to_bytes().to_vec())
        }
        (Builtin::Verify, Value::Bytes(key), [Value::Bytes(data), Value::Bytes(signature)]) => {
            let known = sized(key, "").ok().and_then(|k| VerifyingKey::from_bytes(&k).ok());
            let signature = Signature::from_slice(signature).ok();
            Value::Bool(known.zip(signature).is_some_and(|(k, s)| k.verify_strict(data, &s).is_ok()))
        }
        _ => unreachable!("builtins have checked signatures"),
    })
}
