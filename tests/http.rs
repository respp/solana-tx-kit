//! HttpTransport against a one-shot local HTTP server (std only).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use solana_tx_kit::rpc::{HttpTransport, RpcClient};

/// Serves one request with `body` and hands back the request body it got.
fn serve_once(body: &'static str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut len = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
        }
        let mut req = vec![0; len];
        reader.read_exact(&mut req).unwrap();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        String::from_utf8(req).unwrap()
    });
    (url, handle)
}

#[test]
fn parses_latest_blockhash_over_http() {
    let (url, server) = serve_once(
        r#"{"jsonrpc":"2.0","id":1,"result":{"context":{"slot":300},"value":{"blockhash":"4uQeVj5tqViQh7yWWGStvkEG1Zmhx6uasJtWCJziofM","lastValidBlockHeight":3090}}}"#,
    );
    let rpc = RpcClient::new(HttpTransport::new(url));
    let latest = rpc.get_latest_blockhash().unwrap();

    assert_eq!(latest.last_valid_block_height, 3090);
    assert_eq!(
        bs58::encode(latest.blockhash).into_string(),
        "4uQeVj5tqViQh7yWWGStvkEG1Zmhx6uasJtWCJziofM"
    );
    let sent: serde_json::Value = serde_json::from_str(&server.join().unwrap()).unwrap();
    assert_eq!(sent["method"], "getLatestBlockhash");
    assert_eq!(sent["params"][0]["commitment"], "confirmed");
}

#[test]
fn rpc_error_body_becomes_rpc_error() {
    let (url, server) = serve_once(
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"Blockhash not found"}}"#,
    );
    let rpc = RpcClient::new(HttpTransport::new(url));
    let err = rpc.send_transaction("AQ==").unwrap_err().to_string();
    assert_eq!(err, "rpc error -32002: Blockhash not found");
    server.join().unwrap();
}
