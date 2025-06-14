use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};

use crate::message::Message;
use crate::shortvec;
use crate::{Keypair, Pubkey};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SignError {
    #[error("message needs a signature from {0}, which was not given")]
    MissingSigner(Pubkey),
    #[error("{0} is not a signer of this message")]
    UnexpectedSigner(Pubkey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    pub signatures: Vec<[u8; 64]>,
    pub message: Message,
}

impl Transaction {
    /// Signs the message with every required signer.
    /// Signatures go in the same order as the signer keys in the message.
    pub fn sign(message: Message, keypairs: &[&Keypair]) -> Result<Self, SignError> {
        for kp in keypairs {
            if !message.signers().contains(&kp.pubkey()) {
                return Err(SignError::UnexpectedSigner(kp.pubkey()));
            }
        }
        let bytes = message.serialize();
        let signatures = message
            .signers()
            .iter()
            .map(|signer| {
                keypairs
                    .iter()
                    .find(|kp| kp.pubkey() == *signer)
                    .map(|kp| kp.sign(&bytes))
                    .ok_or(SignError::MissingSigner(*signer))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            signatures,
            message,
        })
    }

    /// Checks every signature against its key, like the validator does
    /// before running anything.
    pub fn verify(&self) -> bool {
        let bytes = self.message.serialize();
        let signers = self.message.signers();
        if signers.len() != self.signatures.len() {
            return false;
        }
        signers.iter().zip(&self.signatures).all(|(pk, sig)| {
            VerifyingKey::from_bytes(&pk.0)
                .map(|vk| {
                    vk.verify_strict(&bytes, &Signature::from_bytes(sig))
                        .is_ok()
                })
                .unwrap_or(false)
        })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        shortvec::encode_len(self.signatures.len() as u16, &mut out);
        for sig in &self.signatures {
            out.extend_from_slice(sig);
        }
        out.extend_from_slice(&self.message.serialize());
        out
    }

    /// What `sendTransaction` takes with `encoding: "base64"`.
    pub fn to_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(self.serialize())
    }

    /// The first signature in base58 is the transaction id.
    pub fn id(&self) -> String {
        bs58::encode(self.signatures[0]).into_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system;

    fn transfer_msg(from: &Keypair) -> Message {
        let ix = system::transfer(&from.pubkey(), &Pubkey([2; 32]), 5_000);
        Message::new(&[ix], &from.pubkey(), [9; 32]).unwrap()
    }

    #[test]
    fn signed_transfer_verifies() {
        let kp = Keypair::from_seed([1; 32]);
        let tx = Transaction::sign(transfer_msg(&kp), &[&kp]).unwrap();
        assert_eq!(tx.signatures.len(), 1);
        assert!(tx.verify());
    }

    #[test]
    fn tampered_amount_fails_verification() {
        let kp = Keypair::from_seed([1; 32]);
        let mut tx = Transaction::sign(transfer_msg(&kp), &[&kp]).unwrap();
        // bump the lamports after signing
        tx.message.instructions[0].data[4] ^= 1;
        assert!(!tx.verify());
    }

    #[test]
    fn missing_and_unexpected_signers() {
        let payer = Keypair::from_seed([1; 32]);
        let other = Keypair::from_seed([3; 32]);
        let msg = transfer_msg(&payer);
        assert_eq!(
            Transaction::sign(msg.clone(), &[]),
            Err(SignError::MissingSigner(payer.pubkey()))
        );
        assert_eq!(
            Transaction::sign(msg, &[&payer, &other]),
            Err(SignError::UnexpectedSigner(other.pubkey()))
        );
    }

    #[test]
    fn wire_layout() {
        let kp = Keypair::from_seed([1; 32]);
        let tx = Transaction::sign(transfer_msg(&kp), &[&kp]).unwrap();
        let bytes = tx.serialize();
        assert_eq!(bytes[0], 1); // one signature
        assert_eq!(&bytes[1..65], &tx.signatures[0]);
        assert_eq!(&bytes[65..], tx.message.serialize().as_slice());
    }

    #[test]
    fn debug_does_not_print_the_secret() {
        let seed = [42u8; 32];
        let kp = Keypair::from_seed(seed);
        let shown = format!("{kp:?}");
        assert!(shown.contains(&kp.pubkey().to_string()));
        assert!(!shown.contains(&bs58::encode(seed).into_string()));
        assert!(!shown.contains("42, 42"));
    }

    #[test]
    fn reads_solana_keygen_format() {
        let kp = Keypair::from_seed([7; 32]);
        let mut raw = [7u8; 32].to_vec();
        raw.extend_from_slice(&kp.pubkey().0);
        let back = Keypair::from_keygen_bytes(&raw).unwrap();
        assert_eq!(back.pubkey(), kp.pubkey());
        // public half that does not match the secret
        raw[63] ^= 1;
        assert!(Keypair::from_keygen_bytes(&raw).is_none());
    }
}
