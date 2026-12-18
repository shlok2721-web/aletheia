//! Encrypted storage for the secret vault.
//!
//! Design (deliberately boring, all well-reviewed primitives):
//!
//! * **KDF** — Argon2id (64 MiB, 3 passes) turns the passphrase into a
//!   256-bit key. The parameters and a random 128-bit salt are stored in the
//!   file header, so they can be raised later without breaking old vaults.
//! * **Cipher** — XChaCha20-Poly1305 (AEAD). A fresh random 192-bit nonce is
//!   drawn for *every* save, so nonce reuse is not a practical concern. The
//!   whole header is authenticated as associated data: changing the KDF
//!   parameters or salt on disk makes decryption fail.
//! * **No password check value** — a wrong passphrase and a damaged file both
//!   simply fail the AEAD tag, so the file never leaks a verifier.
//! * **Length hiding** — the plaintext is padded to a multiple of 4 KiB.
//! * **Hygiene** — keys and plaintext live in `Zeroizing` buffers; writes go
//!   to a `0600` temp file, are `fsync`ed, and atomically renamed over the
//!   vault (the previous version is kept as `vault.bin.bak`).
//!
//! File layout: `"ALVT" | version(1) | m_kib(4) | t(4) | p(4) | salt(16) |
//! nonce(24) | ciphertext+tag`. Integers are little-endian.
//!
//! What this cannot do: protect a vault from malware on an unlocked
//! machine, from keyloggers, or from plaintext that the OS swaps to disk
//! while a note is open. Use full-disk encryption as well.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 4] = b"ALVT";
const FORMAT_VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;
const HEADER_LEN: usize = 4 + 1 + 4 + 4 + 4 + SALT_LEN;

const M_KIB: u32 = 64 * 1024;
const T_COST: u32 = 3;
const P_COST: u32 = 1;
const PAD_TO: usize = 4096;

/// Minimum passphrase length accepted when *creating* a vault.
pub const MIN_PASSPHRASE_CHARS: usize = 10;

#[derive(Clone, Serialize, Deserialize)]
pub struct VaultNote {
    pub id: String,
    pub title: String,
    pub body: String,
    pub created: i64,
    pub modified: i64,
}

#[derive(Serialize, Deserialize, Default)]
struct Plain {
    notes: Vec<VaultNote>,
}

#[derive(Debug)]
pub enum VaultError {
    Io(std::io::Error),
    /// Wrong passphrase *or* a damaged file (indistinguishable by design).
    Denied,
    Corrupt(&'static str),
    Crypto,
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VaultError::Io(e) => write!(f, "Could not access the vault file: {e}"),
            VaultError::Denied => write!(f, "Wrong passphrase, or the vault is damaged."),
            VaultError::Corrupt(why) => write!(f, "Vault file is not valid ({why})."),
            VaultError::Crypto => write!(f, "Encryption failed."),
        }
    }
}

impl From<std::io::Error> for VaultError {
    fn from(e: std::io::Error) -> Self {
        VaultError::Io(e)
    }
}

pub struct Vault {
    path: PathBuf,
    key: Zeroizing<[u8; KEY_LEN]>,
    salt: [u8; SALT_LEN],
    m_kib: u32,
    t_cost: u32,
    p_cost: u32,
    pub notes: Vec<VaultNote>,
}

pub fn vault_path() -> PathBuf {
    glib::user_data_dir().join("aletheia").join("vault.bin")
}

pub fn exists(path: &Path) -> bool {
    path.is_file()
}

fn derive_key(
    passphrase: &[u8],
    salt: &[u8; SALT_LEN],
    m_kib: u32,
    t: u32,
    p: u32,
) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError> {
    let params = Params::new(m_kib, t, p, Some(KEY_LEN)).map_err(|_| VaultError::Crypto)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(passphrase, salt, &mut key[..])
        .map_err(|_| VaultError::Crypto)?;
    Ok(key)
}

impl Vault {
    /// Create a brand-new, empty vault and write it to `path`.
    pub fn create(path: &Path, passphrase: &str) -> Result<Vault, VaultError> {
        let mut salt = [0u8; SALT_LEN];
        OsRng.fill_bytes(&mut salt);
        let key = derive_key(passphrase.as_bytes(), &salt, M_KIB, T_COST, P_COST)?;
        let vault = Vault {
            path: path.to_path_buf(),
            key,
            salt,
            m_kib: M_KIB,
            t_cost: T_COST,
            p_cost: P_COST,
            notes: Vec::new(),
        };
        vault.save()?;
        Ok(vault)
    }

    /// Decrypt the vault at `path`. Slow on purpose (the KDF).
    pub fn unlock(path: &Path, passphrase: &str) -> Result<Vault, VaultError> {
        let data = std::fs::read(path)?;
        if data.len() < HEADER_LEN + NONCE_LEN + 16 {
            return Err(VaultError::Corrupt("too short"));
        }
        if &data[..4] != MAGIC {
            return Err(VaultError::Corrupt("bad signature"));
        }
        if data[4] != FORMAT_VERSION {
            return Err(VaultError::Corrupt("unsupported version"));
        }
        let rd = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        let (m_kib, t_cost, p_cost) = (rd(5), rd(9), rd(13));
        // Refuse absurd parameters from a tampered header (memory-DoS guard).
        if !(8 * 1024..=1024 * 1024).contains(&m_kib)
            || !(1..=12).contains(&t_cost)
            || !(1..=8).contains(&p_cost)
        {
            return Err(VaultError::Corrupt("unreasonable KDF parameters"));
        }
        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&data[17..17 + SALT_LEN]);
        let key = derive_key(passphrase.as_bytes(), &salt, m_kib, t_cost, p_cost)?;

        let nonce = XNonce::from_slice(&data[HEADER_LEN..HEADER_LEN + NONCE_LEN]);
        let cipher = XChaCha20Poly1305::new(Key::from_slice(&key[..]));
        let plain = Zeroizing::new(
            cipher
                .decrypt(
                    nonce,
                    Payload {
                        msg: &data[HEADER_LEN + NONCE_LEN..],
                        aad: &data[..HEADER_LEN],
                    },
                )
                .map_err(|_| VaultError::Denied)?,
        );
        let parsed: Plain =
            serde_json::from_slice(&plain).map_err(|_| VaultError::Corrupt("bad contents"))?;
        Ok(Vault {
            path: path.to_path_buf(),
            key,
            salt,
            m_kib,
            t_cost,
            p_cost,
            notes: parsed.notes,
        })
    }

    fn header(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[..4].copy_from_slice(MAGIC);
        h[4] = FORMAT_VERSION;
        h[5..9].copy_from_slice(&self.m_kib.to_le_bytes());
        h[9..13].copy_from_slice(&self.t_cost.to_le_bytes());
        h[13..17].copy_from_slice(&self.p_cost.to_le_bytes());
        h[17..].copy_from_slice(&self.salt);
        h
    }

    /// Encrypt with a fresh nonce and atomically replace the file.
    pub fn save(&self) -> Result<(), VaultError> {
        let json = Zeroizing::new(
            serde_json::to_vec(&Plain {
                notes: self.notes.clone(),
            })
            .map_err(|_| VaultError::Crypto)?,
        );
        let mut padded = Zeroizing::new(json.to_vec());
        let target = padded.len().div_ceil(PAD_TO).max(1) * PAD_TO;
        padded.resize(target, b' '); // trailing JSON whitespace is ignored

        let mut nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let header = self.header();
        let cipher = XChaCha20Poly1305::new(Key::from_slice(&self.key[..]));
        let ct = cipher
            .encrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &padded,
                    aad: &header,
                },
            )
            .map_err(|_| VaultError::Crypto)?;

        let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + ct.len());
        out.extend_from_slice(&header);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ct);
        write_atomic(&self.path, &out)
    }

    /// Re-key with a new passphrase (new salt, fresh KDF parameters).
    pub fn change_passphrase(&mut self, new_passphrase: &str) -> Result<(), VaultError> {
        let mut salt = [0u8; SALT_LEN];
        OsRng.fill_bytes(&mut salt);
        let key = derive_key(new_passphrase.as_bytes(), &salt, M_KIB, T_COST, P_COST)?;
        self.key = key;
        self.salt = salt;
        self.m_kib = M_KIB;
        self.t_cost = T_COST;
        self.p_cost = P_COST;
        self.save()
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.salt.zeroize();
        for n in &mut self.notes {
            n.title.zeroize();
            n.body.zeroize();
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if path.is_file() {
        let _ = std::fs::copy(path, path.with_extension("bin.bak"));
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aletheia-vault-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("vault.bin")
    }

    #[test]
    fn round_trip_and_wrong_passphrase() {
        let path = temp("rt");
        let mut v = Vault::create(&path, "correct horse battery").unwrap();
        v.notes.push(VaultNote {
            id: "1".into(),
            title: "t".into(),
            body: "secret body".into(),
            created: 1,
            modified: 2,
        });
        v.save().unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"secret"));
        let v2 = Vault::unlock(&path, "correct horse battery").unwrap();
        assert_eq!(v2.notes[0].body, "secret body");
        assert!(matches!(
            Vault::unlock(&path, "wrong passphrase!"),
            Err(VaultError::Denied)
        ));
    }

    #[test]
    fn tampering_is_detected() {
        let path = temp("tamper");
        Vault::create(&path, "correct horse battery").unwrap();
        let mut raw = std::fs::read(&path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        std::fs::write(&path, &raw).unwrap();
        assert!(Vault::unlock(&path, "correct horse battery").is_err());
    }
}
