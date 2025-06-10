//! Legacy Solana message: header, account keys, blockhash, instructions.

use crate::shortvec;
use crate::Pubkey;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountMeta {
    pub pubkey: Pubkey,
    pub is_signer: bool,
    pub is_writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub program_id: Pubkey,
    pub accounts: Vec<AccountMeta>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MessageHeader {
    pub num_required_signatures: u8,
    pub num_readonly_signed_accounts: u8,
    pub num_readonly_unsigned_accounts: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledInstruction {
    pub program_id_index: u8,
    pub accounts: Vec<u8>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub header: MessageHeader,
    pub account_keys: Vec<Pubkey>,
    pub recent_blockhash: [u8; 32],
    pub instructions: Vec<CompiledInstruction>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CompileError {
    #[error("too many accounts: {0} (max 256)")]
    TooManyAccounts(usize),
    #[error("{0} bytes of instruction data or accounts do not fit a u16 length")]
    TooLong(usize),
}

/// One account with its merged flags while compiling.
struct KeyEntry {
    pubkey: Pubkey,
    is_signer: bool,
    is_writable: bool,
}

impl Message {
    /// Compiles instructions into a message paid by `payer`.
    ///
    /// Keys are ordered the way the runtime expects:
    /// writable signers (payer first), readonly signers,
    /// writable non-signers, readonly non-signers.
    /// Inside each group keys are sorted by their bytes.
    pub fn new(
        instructions: &[Instruction],
        payer: &Pubkey,
        recent_blockhash: [u8; 32],
    ) -> Result<Self, CompileError> {
        let mut entries: Vec<KeyEntry> = vec![KeyEntry {
            pubkey: *payer,
            is_signer: true,
            is_writable: true,
        }];
        let mut upsert = |pubkey: Pubkey, is_signer: bool, is_writable: bool| {
            match entries.iter_mut().find(|e| e.pubkey == pubkey) {
                Some(e) => {
                    // the same key can show up with different flags: keep the strongest
                    e.is_signer |= is_signer;
                    e.is_writable |= is_writable;
                }
                None => entries.push(KeyEntry {
                    pubkey,
                    is_signer,
                    is_writable,
                }),
            }
        };
        for ix in instructions {
            for meta in &ix.accounts {
                upsert(meta.pubkey, meta.is_signer, meta.is_writable);
            }
            upsert(ix.program_id, false, false);
        }

        // payer stays at index 0; the rest go by group, then by key bytes
        // (the official SDK keeps them in a BTreeMap, so we match that order)
        entries[1..].sort_by_key(|e| {
            let group = match (e.is_signer, e.is_writable) {
                (true, true) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (false, false) => 3,
            };
            (group, e.pubkey)
        });

        if entries.len() > 256 {
            return Err(CompileError::TooManyAccounts(entries.len()));
        }

        let header = MessageHeader {
            num_required_signatures: entries.iter().filter(|e| e.is_signer).count() as u8,
            num_readonly_signed_accounts: entries
                .iter()
                .filter(|e| e.is_signer && !e.is_writable)
                .count() as u8,
            num_readonly_unsigned_accounts: entries
                .iter()
                .filter(|e| !e.is_signer && !e.is_writable)
                .count() as u8,
        };
        let account_keys: Vec<Pubkey> = entries.iter().map(|e| e.pubkey).collect();
        let index_of = |pk: &Pubkey| account_keys.iter().position(|k| k == pk).unwrap() as u8;

        let mut compiled = Vec::with_capacity(instructions.len());
        for ix in instructions {
            if ix.data.len() > u16::MAX as usize {
                return Err(CompileError::TooLong(ix.data.len()));
            }
            compiled.push(CompiledInstruction {
                program_id_index: index_of(&ix.program_id),
                accounts: ix.accounts.iter().map(|m| index_of(&m.pubkey)).collect(),
                data: ix.data.clone(),
            });
        }

        Ok(Self {
            header,
            account_keys,
            recent_blockhash,
            instructions: compiled,
        })
    }

    /// Wire bytes. This is exactly what every signer signs.
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(256);
        out.push(self.header.num_required_signatures);
        out.push(self.header.num_readonly_signed_accounts);
        out.push(self.header.num_readonly_unsigned_accounts);

        shortvec::encode_len(self.account_keys.len() as u16, &mut out);
        for key in &self.account_keys {
            out.extend_from_slice(&key.0);
        }
        out.extend_from_slice(&self.recent_blockhash);

        shortvec::encode_len(self.instructions.len() as u16, &mut out);
        for ix in &self.instructions {
            out.push(ix.program_id_index);
            shortvec::encode_len(ix.accounts.len() as u16, &mut out);
            out.extend_from_slice(&ix.accounts);
            shortvec::encode_len(ix.data.len() as u16, &mut out);
            out.extend_from_slice(&ix.data);
        }
        out
    }

    pub fn signers(&self) -> &[Pubkey] {
        &self.account_keys[..self.header.num_required_signatures as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pk(n: u8) -> Pubkey {
        Pubkey([n; 32])
    }

    fn meta(n: u8, is_signer: bool, is_writable: bool) -> AccountMeta {
        AccountMeta {
            pubkey: pk(n),
            is_signer,
            is_writable,
        }
    }

    #[test]
    fn orders_keys_and_counts_header() {
        let ix = Instruction {
            program_id: pk(9),
            accounts: vec![
                meta(5, false, false), // readonly
                meta(4, false, true),  // writable
                meta(3, true, false),  // readonly signer
                meta(2, true, true),   // writable signer
            ],
            data: vec![1, 2, 3],
        };
        let msg = Message::new(&[ix], &pk(1), [7; 32]).unwrap();

        assert_eq!(
            msg.account_keys,
            vec![pk(1), pk(2), pk(3), pk(4), pk(5), pk(9)]
        );
        assert_eq!(
            msg.header,
            MessageHeader {
                num_required_signatures: 3,
                num_readonly_signed_accounts: 1,
                num_readonly_unsigned_accounts: 2,
            }
        );
        assert_eq!(msg.instructions[0].program_id_index, 5);
        assert_eq!(msg.instructions[0].accounts, vec![4, 3, 2, 1]);
        assert_eq!(msg.signers(), &[pk(1), pk(2), pk(3)]);
    }

    #[test]
    fn merges_duplicate_keys_with_strongest_flags() {
        let a = Instruction {
            program_id: pk(9),
            accounts: vec![meta(4, false, false)],
            data: vec![],
        };
        let b = Instruction {
            program_id: pk(9),
            accounts: vec![meta(4, true, true)],
            data: vec![],
        };
        let msg = Message::new(&[a, b], &pk(1), [0; 32]).unwrap();
        assert_eq!(msg.account_keys, vec![pk(1), pk(4), pk(9)]);
        assert_eq!(msg.header.num_required_signatures, 2);
        assert_eq!(msg.header.num_readonly_signed_accounts, 0);
    }

    #[test]
    fn payer_listed_again_stays_first() {
        let ix = Instruction {
            program_id: pk(9),
            accounts: vec![meta(2, true, true), meta(1, false, false)],
            data: vec![],
        };
        let msg = Message::new(&[ix], &pk(1), [0; 32]).unwrap();
        assert_eq!(msg.account_keys[0], pk(1));
        assert_eq!(msg.instructions[0].accounts, vec![1, 0]);
    }

    #[test]
    fn rejects_more_than_256_accounts() {
        let accounts = (0..300u16)
            .map(|i| {
                let mut b = [0u8; 32];
                b[..2].copy_from_slice(&i.to_le_bytes());
                b[31] = 1;
                AccountMeta {
                    pubkey: Pubkey(b),
                    is_signer: false,
                    is_writable: false,
                }
            })
            .collect();
        let ix = Instruction {
            program_id: pk(9),
            accounts,
            data: vec![],
        };
        assert!(matches!(
            Message::new(&[ix], &pk(1), [0; 32]),
            Err(CompileError::TooManyAccounts(_))
        ));
    }
}
