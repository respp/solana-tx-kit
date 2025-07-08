# solana-tx-kit

Build, sign and send Solana transactions from Rust, byte by byte, without pulling in the full Solana SDK.

It covers the off-chain half of a Solana integration: compile instructions into a legacy message, sign it with ed25519, send it over JSON-RPC and wait until it lands. The retry loop only re-signs a transaction once its blockhash has expired, so a retry can never land the same transfer twice.

## What's in it

| Module | What it does |
|---|---|
| `shortvec` | Solana's compact-u16 length prefix, with canonical-encoding checks |
| `pubkey` | 32-byte address, base58 in and out |
| `message` | Compiles instructions: merges duplicate keys, orders them (payer, writable signers, readonly signers, writable, readonly), builds the header and the wire bytes |
| `system` | System Program `transfer` instruction |
| `keypair` / `transaction` | ed25519 signing (`ed25519-dalek`), strict verification, `solana-keygen` 64-byte format, base64 wire encoding |
| `rpc` | Small blocking JSON-RPC client (`getLatestBlockhash`, `getBlockHeight`, `sendTransaction`, `getSignatureStatuses`) behind a `Transport` trait |
| `send` | `send_and_confirm`: re-broadcast, poll, re-sign only after expiry |

## Usage

```rust
use solana_tx_kit::rpc::{HttpTransport, RpcClient};
use solana_tx_kit::send::{send_and_confirm, SendOptions};
use solana_tx_kit::{system, Keypair};

let payer = Keypair::from_keygen_bytes(&std::fs::read("id.bin")?).unwrap();
let to = "9xQeWvG816bUx9EPjHmaT23yvVM2ZWbrrpZb9PusVFin".parse()?;
let rpc = RpcClient::new(HttpTransport::new("http://127.0.0.1:8899"));

let ix = system::transfer(&payer.pubkey(), &to, 1_000_000);
let landed = send_and_confirm(&rpc, &[ix], &[&payer], &SendOptions::default())?;
println!("{} after {} blockhash(es)", landed.signature, landed.blockhash_attempts);
```

`from_keygen_bytes` takes the raw 64 bytes; the JSON file `solana-keygen` writes is an array of those bytes, so parse it first.

## Running the tests

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

No validator, no network, no keys. The tests are:

- **Unit tests** for shortvec (every u16 round-trips, non-canonical input is rejected), key ordering and merging, the transfer data layout, signing, tampering, missing or extra signers, and that `Debug` on a keypair never prints the secret.
- **`tests/conformance.rs`**: the same transfer, and a two-instruction message with mixed signers and duplicate keys, built with this crate and with the official `solana-message` / `solana-transaction` crates. The message bytes and the signed transaction bytes have to be identical. Those crates are dev-dependencies only.
- **`tests/send.rs`**: `send_and_confirm` against a scripted fake node: lands first try, dropped transaction re-signed only after the deadline, a transaction that stays `processed` past its deadline is never re-signed, program errors are returned and not retried, gives up after N blockhashes, "already processed" is not treated as an error.
- **`tests/http.rs`**: the real `HttpTransport` against a one-shot local HTTP server.

CI (GitHub Actions) runs the same three commands.

## Design decisions

- **Re-sign only after expiry.** Same signed bytes can land at most once, so re-broadcasting them is always safe. A new signature is a new transaction. It is only built when the node reports the block height past `lastValidBlockHeight` and the old signature is still unknown. If the old one is `processed`, the loop keeps waiting instead.
- **Check against the official crates, don't trust my reading of the spec.** Key order inside each group is by key bytes, because the SDK keeps keys in a `BTreeMap`. The conformance tests are what pin that down.
- **Blocking client behind a trait.** The fake node in the tests implements `Transport`, so the retry logic is tested without a validator. An async version would be the same loop with `.await`.
- **Preflight stays on.** The node simulates before accepting, so obviously broken transactions fail before they cost a fee.

## What's missing

Versioned (v0) messages and address lookup tables, priority fees, an async client and a run against `solana-test-validator` are not done.

## License

MIT
