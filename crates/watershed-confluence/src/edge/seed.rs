//! The edge seed: the one reader account and the admin token.
//!
//! The confluence makes the seed file in its run directory on the first
//! start, with owner-only permissions, and reads it on each later start.
//! The values never come from the README or a request. The origin keeps
//! only the SHA-256 of each secret and compares digests in constant time.

use std::fmt;
use std::io::{Read as _, Write as _};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// The name of the seed file in the run directory.
pub const SEED_FILE: &str = "edge-seed.json";
/// The name of the seeded reader.
pub const SEED_READER: &str = "hydrologist";
/// The bytes of randomness in a new password or token.
const SECRET_BYTES: usize = 24;

/// Why the seed cannot be read or made.
#[derive(Debug, thiserror::Error)]
pub enum SeedError {
    /// The file cannot be read or written.
    #[error("edge seed file: {0}")]
    Io(#[from] std::io::Error),
    /// The file is not a seed.
    #[error("edge seed file is not valid: {0}")]
    Parse(#[from] serde_json::Error),
    /// A value in the seed is empty.
    #[error("edge seed: `{0}` is empty")]
    Empty(&'static str),
}

/// The SHA-256 of a secret. Two digests compare in constant time.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretDigest([u8; 32]);

impl SecretDigest {
    /// The digest of `secret`.
    #[must_use]
    pub fn of(secret: &str) -> Self {
        Self(Sha256::digest(secret.as_bytes()).into())
    }

    /// `true` when `given` has this digest. The time does not depend on
    /// where the digests differ.
    #[must_use]
    pub fn matches(&self, given: &str) -> bool {
        let given = Self::of(given);
        self.0
            .iter()
            .zip(given.0.iter())
            .fold(0_u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

impl fmt::Debug for SecretDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretDigest(..)")
    }
}

/// The one reader who can sign in.
#[derive(Debug, Clone)]
pub struct Account {
    user: String,
    password: SecretDigest,
}

impl Account {
    /// The account `user` with `password`.
    #[must_use]
    pub fn new(user: impl Into<String>, password: &str) -> Self {
        Self {
            user: user.into(),
            password: SecretDigest::of(password),
        }
    }

    /// The reader's name.
    #[must_use]
    pub fn user(&self) -> &str {
        &self.user
    }

    /// `true` when `user` and `password` are this account's.
    #[must_use]
    pub fn check(&self, user: &str, password: &str) -> bool {
        // Check the password first, so a wrong name takes the same time.
        let password_ok = self.password.matches(password);
        password_ok && user == self.user
    }
}

/// The token that the operator sends to change the publish target.
#[derive(Debug, Clone)]
pub struct AdminToken(SecretDigest);

impl AdminToken {
    /// The token `token`.
    #[must_use]
    pub fn new(token: &str) -> Self {
        Self(SecretDigest::of(token))
    }

    /// `true` when `given` is the token.
    #[must_use]
    pub fn check(&self, given: &str) -> bool {
        self.0.matches(given)
    }
}

/// The values in the seed file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seed {
    /// The reader's name.
    pub reader: String,
    /// The reader's password.
    pub password: String,
    /// The admin token for `POST /api/edge/target`.
    pub admin_token: String,
}

impl fmt::Debug for Seed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The secrets stay out of logs.
        f.debug_struct("Seed")
            .field("reader", &self.reader)
            .finish_non_exhaustive()
    }
}

impl Seed {
    /// A new seed for [`SEED_READER`], with random secrets.
    ///
    /// # Errors
    ///
    /// [`SeedError::Io`] when the system has no randomness to read.
    pub fn generate() -> Result<Self, SeedError> {
        Ok(Self {
            reader: SEED_READER.to_owned(),
            password: random_hex()?,
            admin_token: random_hex()?,
        })
    }

    /// Read the seed at `path`. Make it first if it does not exist.
    ///
    /// # Errors
    ///
    /// A [`SeedError`] when the file cannot be read, made or parsed, or a
    /// value is empty.
    pub fn load_or_create(path: &Path) -> Result<Self, SeedError> {
        let seed = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let seed = Self::generate()?;
                seed.write_new(path)?;
                seed
            }
            Err(err) => return Err(err.into()),
        };
        seed.validate()?;
        Ok(seed)
    }

    /// The reader account.
    #[must_use]
    pub fn account(&self) -> Account {
        Account::new(self.reader.clone(), &self.password)
    }

    /// The admin token.
    #[must_use]
    pub fn admin(&self) -> AdminToken {
        AdminToken::new(&self.admin_token)
    }

    fn validate(&self) -> Result<(), SeedError> {
        for (name, value) in [
            ("reader", &self.reader),
            ("password", &self.password),
            ("admin_token", &self.admin_token),
        ] {
            if value.is_empty() {
                return Err(SeedError::Empty(name));
            }
        }
        Ok(())
    }

    /// Write the seed to a new file that only the owner can read.
    fn write_new(&self, path: &Path) -> Result<(), SeedError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(path)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

/// Random bytes from the system, as hex.
fn random_hex() -> Result<String, SeedError> {
    let mut bytes = [0_u8; SECRET_BYTES];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex::encode(bytes))
}
