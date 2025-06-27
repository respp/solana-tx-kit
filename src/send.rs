//! Send a transaction and wait until it lands, without paying twice.
//!
//! The rule that makes retries safe: a transaction is only re-signed
//! (new blockhash, new signature) once the node says the old blockhash
//! is past `lastValidBlockHeight`. Before that, the same signed bytes
//! are re-broadcast, and the same bytes can only ever land once.

use std::time::Duration;

use crate::message::{CompileError, Instruction, Message};
use crate::rpc::{RpcClient, RpcError, SignatureStatus, Transport};
use crate::transaction::{SignError, Transaction};
use crate::Keypair;

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error(transparent)]
    Compile(#[from] CompileError),
    #[error(transparent)]
    Sign(#[from] SignError),
    #[error("transaction {signature} landed but failed: {err}")]
    Failed { signature: String, err: String },
    #[error("blockhash expired {0} times in a row, giving up")]
    Expired(u32),
    #[error("node returned signature {got}, expected {expected}")]
    SignatureMismatch { expected: String, got: String },
}

#[derive(Debug, Clone)]
pub struct SendOptions {
    /// How many fresh blockhashes to try before giving up.
    pub max_blockhash_attempts: u32,
    pub poll_interval: Duration,
}

impl Default for SendOptions {
    fn default() -> Self {
        Self {
            max_blockhash_attempts: 3,
            poll_interval: Duration::from_millis(500),
        }
    }
}

/// What happened, so callers can log it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub signature: String,
    /// 1 if the first blockhash was enough.
    pub blockhash_attempts: u32,
    pub broadcasts: u32,
}

pub fn send_and_confirm<T: Transport>(
    rpc: &RpcClient<T>,
    instructions: &[Instruction],
    signers: &[&Keypair],
    opts: &SendOptions,
) -> Result<Landed, SendError> {
    let payer = signers
        .first()
        .ok_or(SignError::MissingSigner(crate::Pubkey([0; 32])))?
        .pubkey();
    let mut broadcasts = 0;

    for attempt in 1..=opts.max_blockhash_attempts {
        let latest = rpc.get_latest_blockhash()?;
        let message = Message::new(instructions, &payer, latest.blockhash)?;
        let tx = Transaction::sign(message, signers)?;
        let wire = tx.to_base64();
        let signature = tx.id();

        let mut expired = false;
        loop {
            // past the deadline the node would reject the bytes anyway
            if !expired {
                match rpc.send_transaction(&wire) {
                    Ok(got) if got != signature => {
                        return Err(SendError::SignatureMismatch {
                            expected: signature,
                            got,
                        });
                    }
                    Ok(_) => broadcasts += 1,
                    // an earlier broadcast already landed: keep polling
                    Err(RpcError::Rpc { message, .. })
                        if message.contains("already been processed") => {}
                    Err(e) => return Err(e.into()),
                }
            }

            std::thread::sleep(opts.poll_interval);

            match rpc.get_signature_status(&signature)? {
                SignatureStatus::Confirmed | SignatureStatus::Finalized => {
                    return Ok(Landed {
                        signature,
                        blockhash_attempts: attempt,
                        broadcasts,
                    });
                }
                SignatureStatus::Failed(err) => {
                    return Err(SendError::Failed { signature, err });
                }
                // only "unknown" after the deadline means it is safe to
                // re-sign; "processed" can still win, and re-signing then
                // could pay twice
                SignatureStatus::Unknown if expired => break,
                SignatureStatus::Unknown | SignatureStatus::Processed => {}
            }

            // checked after the status, so the last look above already
            // covers a transaction that landed right at the edge
            if rpc.get_block_height()? > latest.last_valid_block_height {
                expired = true;
            }
        }
    }
    Err(SendError::Expired(opts.max_blockhash_attempts))
}
