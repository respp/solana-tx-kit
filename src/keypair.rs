use std::fmt;

use ed25519_dalek::{Signer, SigningKey};

use crate::Pubkey;

/// An ed25519 keypair. `Debug` only prints the public half,
/// so a stray `{:?}` in a log line never leaks the secret.
pub struct Keypair(SigningKey);

impl Keypair {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }

    /// Reads the 64-byte format `solana-keygen` writes (secret || public).
    pub fn from_keygen_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; 64] = bytes.try_into().ok()?;
        SigningKey::from_keypair_bytes(bytes).ok().map(Self)
    }

    pub fn pubkey(&self) -> Pubkey {
        Pubkey(self.0.verifying_key().to_bytes())
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.0.sign(msg).to_bytes()
    }
}

impl fmt::Debug for Keypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Keypair({})", self.pubkey())
    }
}
