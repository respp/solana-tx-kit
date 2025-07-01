//! send_and_confirm against a scripted fake node: no network, no validator.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};

use solana_tx_kit::rpc::{RpcClient, RpcError, Transport};
use solana_tx_kit::send::{send_and_confirm, SendError, SendOptions};
use solana_tx_kit::{system, Keypair, Pubkey};

/// What the node does with a transaction signed against blockhash N.
#[derive(Clone, Copy)]
enum Fate {
    /// Dropped: never shows up.
    Drop,
    /// Shows up as confirmed after this many status polls.
    ConfirmAfter(u32),
    /// Stays "processed" for this many polls, then confirmed.
    ProcessedThenConfirm(u32),
    /// Lands with a program error.
    Fail,
}

#[derive(Default)]
struct State {
    /// index of the blockhash handed out last
    blockhash_idx: usize,
    height: u64,
    /// signature -> (blockhash index it was signed with, polls so far)
    seen: HashMap<String, (usize, u32)>,
    /// every signature passed to sendTransaction, in order
    broadcasts: Vec<String>,
    /// (block height, signature) of each broadcast
    broadcast_heights: Vec<(u64, String)>,
    already_processed_once: bool,
}

struct FakeNode {
    fates: Vec<Fate>,
    /// how much the height moves on each getBlockHeight
    height_step: u64,
    /// blocks a blockhash stays valid
    validity: u64,
    /// answer the second sendTransaction with "already processed"
    already_processed: bool,
    state: RefCell<State>,
}

impl FakeNode {
    fn new(fates: Vec<Fate>) -> Self {
        Self {
            fates,
            height_step: 1,
            validity: 150,
            already_processed: false,
            state: RefCell::default(),
        }
    }

    fn blockhash(idx: usize) -> [u8; 32] {
        [idx as u8 + 1; 32]
    }
}

fn signature_of(tx_b64: &str) -> (String, [u8; 32]) {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(tx_b64)
        .unwrap();
    assert_eq!(raw[0], 1, "one signer expected in these tests");
    let sig = bs58::encode(&raw[1..65]).into_string();
    // message: 3 header bytes, shortvec key count (< 128 here), keys, blockhash
    let msg = &raw[65..];
    let n_keys = msg[3] as usize;
    let start = 4 + 32 * n_keys;
    (sig, msg[start..start + 32].try_into().unwrap())
}

impl Transport for &FakeNode {
    fn call(&self, body: &Value) -> Result<Value, RpcError> {
        let mut st = self.state.borrow_mut();
        let method = body["method"].as_str().unwrap();
        let result = match method {
            "getLatestBlockhash" => {
                if !st.seen.is_empty() || st.height > 0 {
                    st.blockhash_idx += 1;
                }
                let idx = st.blockhash_idx;
                json!({"context": {"slot": 1}, "value": {
                    "blockhash": bs58::encode(FakeNode::blockhash(idx)).into_string(),
                    "lastValidBlockHeight": st.height + self.validity,
                }})
            }
            "getBlockHeight" => {
                st.height += self.height_step;
                json!(st.height)
            }
            "sendTransaction" => {
                let (sig, hash) = signature_of(body["params"][0].as_str().unwrap());
                let idx = (0..=st.blockhash_idx)
                    .find(|i| FakeNode::blockhash(*i) == hash)
                    .expect("signed with a blockhash the node never gave out");
                let height = st.height;
                st.broadcasts.push(sig.clone());
                st.broadcast_heights.push((height, sig.clone()));
                if self.already_processed
                    && st.seen.contains_key(&sig)
                    && !st.already_processed_once
                {
                    st.already_processed_once = true;
                    return Ok(json!({"jsonrpc": "2.0", "id": body["id"], "error": {
                        "code": -32002,
                        "message": "Transaction simulation failed: This transaction has already been processed",
                    }}));
                }
                st.seen.entry(sig.clone()).or_insert((idx, 0));
                json!(sig)
            }
            "getSignatureStatuses" => {
                let sig = body["params"][0][0].as_str().unwrap().to_string();
                let status = match st.seen.get_mut(&sig) {
                    None => Value::Null,
                    Some((idx, polls)) => {
                        *polls += 1;
                        let fate = self.fates.get(*idx).copied().unwrap_or(Fate::Drop);
                        match fate {
                            Fate::Drop => Value::Null,
                            Fate::ConfirmAfter(n) if *polls >= n => {
                                json!({"err": null, "confirmationStatus": "confirmed"})
                            }
                            Fate::ConfirmAfter(_) => Value::Null,
                            Fate::ProcessedThenConfirm(n) if *polls > n => {
                                json!({"err": null, "confirmationStatus": "confirmed"})
                            }
                            Fate::ProcessedThenConfirm(_) => {
                                json!({"err": null, "confirmationStatus": "processed"})
                            }
                            Fate::Fail => json!({
                                "err": {"InstructionError": [0, {"Custom": 1}]},
                                "confirmationStatus": "confirmed",
                            }),
                        }
                    }
                };
                json!({"context": {"slot": 1}, "value": [status]})
            }
            other => panic!("unexpected method {other}"),
        };
        Ok(json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
    }
}

fn opts(attempts: u32) -> SendOptions {
    SendOptions {
        max_blockhash_attempts: attempts,
        poll_interval: Duration::ZERO,
    }
}

fn transfer(payer: &Keypair) -> Vec<solana_tx_kit::Instruction> {
    vec![system::transfer(&payer.pubkey(), &Pubkey([9; 32]), 10_000)]
}

fn distinct(v: &[String]) -> usize {
    let mut v = v.to_vec();
    v.sort();
    v.dedup();
    v.len()
}

#[test]
fn lands_with_the_first_blockhash() {
    let node = FakeNode::new(vec![Fate::ConfirmAfter(3)]);
    let payer = Keypair::from_seed([1; 32]);
    let landed = send_and_confirm(
        &RpcClient::new(&node),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap();

    assert_eq!(landed.blockhash_attempts, 1);
    assert_eq!(landed.broadcasts, 3); // re-broadcast on every poll
    assert_eq!(distinct(&node.state.borrow().broadcasts), 1);
}

#[test]
fn resigns_only_after_the_blockhash_expires() {
    let mut node = FakeNode::new(vec![Fate::Drop, Fate::ConfirmAfter(1)]);
    node.validity = 5;
    let payer = Keypair::from_seed([1; 32]);
    let landed = send_and_confirm(
        &RpcClient::new(&node),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap();

    assert_eq!(landed.blockhash_attempts, 2);
    let st = node.state.borrow();
    assert_eq!(distinct(&st.broadcasts), 2);
    // the first signature is never sent once the height passed its deadline
    let first = &st.broadcasts[0];
    for (height, sig) in &st.broadcast_heights {
        if sig == first {
            assert!(*height <= 5, "old tx re-sent at height {height}");
        }
    }
    assert_eq!(landed.signature, *st.broadcasts.last().unwrap());
}

#[test]
fn never_resigns_while_the_old_one_is_processed() {
    // stays "processed" well past its deadline, then confirms
    let mut node = FakeNode::new(vec![Fate::ProcessedThenConfirm(10), Fate::ConfirmAfter(1)]);
    node.validity = 2;
    let payer = Keypair::from_seed([1; 32]);
    let landed = send_and_confirm(
        &RpcClient::new(&node),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap();

    assert_eq!(landed.blockhash_attempts, 1);
    let st = node.state.borrow();
    assert!(st.height > 2, "the deadline was never crossed");
    assert_eq!(distinct(&st.broadcasts), 1);
}

#[test]
fn program_error_is_returned_not_retried() {
    let node = FakeNode::new(vec![Fate::Fail, Fate::ConfirmAfter(1)]);
    let payer = Keypair::from_seed([1; 32]);
    let err = send_and_confirm(
        &RpcClient::new(&node),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap_err();

    assert!(matches!(err, SendError::Failed { ref err, .. } if err.contains("Custom")));
    assert_eq!(distinct(&node.state.borrow().broadcasts), 1);
}

#[test]
fn gives_up_after_max_blockhash_attempts() {
    let mut node = FakeNode::new(vec![Fate::Drop; 5]);
    node.validity = 3;
    let payer = Keypair::from_seed([1; 32]);
    let err = send_and_confirm(
        &RpcClient::new(&node),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap_err();

    assert!(matches!(err, SendError::Expired(3)));
    assert_eq!(distinct(&node.state.borrow().broadcasts), 3);
}

#[test]
fn already_processed_is_not_an_error() {
    let mut node = FakeNode::new(vec![Fate::ConfirmAfter(3)]);
    node.already_processed = true;
    let payer = Keypair::from_seed([1; 32]);
    let landed = send_and_confirm(
        &RpcClient::new(&node),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap();
    assert_eq!(landed.blockhash_attempts, 1);
}

#[test]
fn rpc_errors_surface() {
    struct Down;
    impl Transport for Down {
        fn call(&self, body: &Value) -> Result<Value, RpcError> {
            Ok(json!({"jsonrpc": "2.0", "id": body["id"], "error": {
                "code": -32005, "message": "Node is behind by 42 slots"}}))
        }
    }
    let payer = Keypair::from_seed([1; 32]);
    let err = send_and_confirm(
        &RpcClient::new(Down),
        &transfer(&payer),
        &[&payer],
        &opts(3),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        SendError::Rpc(RpcError::Rpc { code: -32005, .. })
    ));
}
