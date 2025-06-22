//! Minimal JSON-RPC client: the four calls a transfer needs.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("transport: {0}")]
    Transport(String),
    #[error("rpc error {code}: {message}")]
    Rpc { code: i64, message: String },
    #[error("unexpected response: {0}")]
    BadResponse(String),
}

/// Sends one JSON-RPC request body and returns the parsed response body.
/// Swappable so tests can script the node.
pub trait Transport {
    fn call(&self, body: &Value) -> Result<Value, RpcError>;
}

pub struct HttpTransport {
    url: String,
    agent: ureq::Agent,
}

impl HttpTransport {
    pub fn new(url: impl Into<String>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(15))
            .build();
        Self {
            url: url.into(),
            agent,
        }
    }
}

impl Transport for HttpTransport {
    fn call(&self, body: &Value) -> Result<Value, RpcError> {
        let resp = self
            .agent
            .post(&self.url)
            .send_json(body.clone())
            .map_err(|e| RpcError::Transport(e.to_string()))?;
        resp.into_json()
            .map_err(|e| RpcError::Transport(e.to_string()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestBlockhash {
    pub blockhash: [u8; 32],
    /// After this block height the transaction can no longer land.
    pub last_valid_block_height: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureStatus {
    /// The node has not seen it (yet, or ever).
    Unknown,
    Processed,
    Confirmed,
    Finalized,
    /// It landed but the program returned an error. Fees were still paid.
    Failed(String),
}

pub struct RpcClient<T: Transport> {
    transport: T,
    next_id: AtomicU64,
    commitment: &'static str,
}

impl<T: Transport> RpcClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            next_id: AtomicU64::new(1),
            commitment: "confirmed",
        }
    }

    fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let mut resp = self.transport.call(&body)?;
        if let Some(err) = resp.get("error") {
            return Err(RpcError::Rpc {
                code: err["code"].as_i64().unwrap_or_default(),
                message: err["message"].as_str().unwrap_or_default().to_string(),
            });
        }
        match resp.get_mut("result") {
            Some(v) => Ok(v.take()),
            None => Err(RpcError::BadResponse(format!("{method}: no result"))),
        }
    }

    pub fn get_latest_blockhash(&self) -> Result<LatestBlockhash, RpcError> {
        let v = self.request(
            "getLatestBlockhash",
            json!([{"commitment": self.commitment}]),
        )?;
        let bad = || RpcError::BadResponse(format!("getLatestBlockhash: {v}"));
        let hash = v["value"]["blockhash"].as_str().ok_or_else(bad)?;
        let blockhash: [u8; 32] = bs58::decode(hash)
            .into_vec()
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or_else(bad)?;
        let last_valid_block_height = v["value"]["lastValidBlockHeight"]
            .as_u64()
            .ok_or_else(bad)?;
        Ok(LatestBlockhash {
            blockhash,
            last_valid_block_height,
        })
    }

    pub fn get_block_height(&self) -> Result<u64, RpcError> {
        let v = self.request("getBlockHeight", json!([{"commitment": self.commitment}]))?;
        v.as_u64()
            .ok_or_else(|| RpcError::BadResponse(format!("getBlockHeight: {v}")))
    }

    /// Returns the signature the node reports back.
    pub fn send_transaction(&self, tx_base64: &str) -> Result<String, RpcError> {
        // skipPreflight stays false: the node simulates first and rejects
        // obviously broken transactions before they cost a fee
        let v = self.request(
            "sendTransaction",
            json!([tx_base64, {"encoding": "base64", "preflightCommitment": self.commitment}]),
        )?;
        v.as_str()
            .map(str::to_string)
            .ok_or_else(|| RpcError::BadResponse(format!("sendTransaction: {v}")))
    }

    pub fn get_signature_status(&self, signature: &str) -> Result<SignatureStatus, RpcError> {
        let v = self.request("getSignatureStatuses", json!([[signature]]))?;
        let entry = &v["value"][0];
        if entry.is_null() {
            return Ok(SignatureStatus::Unknown);
        }
        if !entry["err"].is_null() {
            return Ok(SignatureStatus::Failed(entry["err"].to_string()));
        }
        Ok(match entry["confirmationStatus"].as_str() {
            Some("finalized") => SignatureStatus::Finalized,
            Some("confirmed") => SignatureStatus::Confirmed,
            _ => SignatureStatus::Processed,
        })
    }
}
