use std::fmt;
use std::str::FromStr;

/// A 32-byte account address, shown in base58.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pubkey(pub [u8; 32]);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParsePubkeyError {
    #[error("invalid base58")]
    Base58,
    #[error("expected 32 bytes, got {0}")]
    Length(usize),
}

impl Pubkey {
    pub const fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn to_bytes(self) -> [u8; 32] {
        self.0
    }
}

impl FromStr for Pubkey {
    type Err = ParsePubkeyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let raw = bs58::decode(s)
            .into_vec()
            .map_err(|_| ParsePubkeyError::Base58)?;
        let bytes: [u8; 32] = raw
            .as_slice()
            .try_into()
            .map_err(|_| ParsePubkeyError::Length(raw.len()))?;
        Ok(Self(bytes))
    }
}

impl fmt::Display for Pubkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&bs58::encode(self.0).into_string())
    }
}

impl fmt::Debug for Pubkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Pubkey({self})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_program_is_all_zeros() {
        let pk: Pubkey = "11111111111111111111111111111111".parse().unwrap();
        assert_eq!(pk.0, [0u8; 32]);
        assert_eq!(pk.to_string(), "11111111111111111111111111111111");
    }

    #[test]
    fn rejects_wrong_length() {
        assert_eq!("1111".parse::<Pubkey>(), Err(ParsePubkeyError::Length(4)));
        assert_eq!("0OIl".parse::<Pubkey>(), Err(ParsePubkeyError::Base58));
    }
}
