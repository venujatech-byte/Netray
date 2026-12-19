#![cfg(unix)]
#[path = "../src/readiness.rs"]
mod readiness;

use serde_json::json;
use std::{env, net::TcpListener, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

#[tokio::test]
#[ignore = "requires NETRAY_TEST_XRAY, openssl, curl and python3"]
async fn verified_https_uses_proxy_even_with_a_catch_all_block() {
    let dir = tempfile::tempdir().unwrap();
    let cert = dir.path().join("peer.pem");
    let key = dir.path().join("key.pem");
    assert!(Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-nodes",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-days",
            "1",
            "-subj",
            "/CN=Test peer",
            "-addext",
            "subjectAltName=DNS:www.gstatic.com",
            "-keyout"
        ])
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .status()
        .await
        .unwrap()
        .success());
    // Test-only trust bundle, limited to curl processes spawned by this integration binary.
    env::set_var("CURL_CA_BUNDLE", &cert);
    let mut peer = Command::new("python3")
        .args([
            "-c",
            r#"
import socket, ssl, sys
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
with socket.socket() as server:
    server.bind(('127.0.0.1', 0))
    server.listen()
    print(server.getsockname()[1], flush=True)
    conn, _ = server.accept()
    conn.settimeout(6)
    assert conn.recv(8192).startswith(b'CONNECT www.gstatic.com:443 ')
    conn.sendall(b'HTTP/1.1 200 Connection Established\r\n\r\n')
    with context.wrap_socket(conn, server_side=True) as tls:
        assert tls.recv(8192).startswith(b'GET /generate_204 ')
        tls.sendall(b'HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n')
"#,
        ])
        .arg(&cert)
        .arg(&key)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(peer.stdout.take().unwrap())
        .read_line(&mut line)
        .await
        .unwrap();
    let port: u16 = line.trim().parse().unwrap();
    let http = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let http_port = http.local_addr().unwrap().port();
    let mut config = json!({
        "inbounds":[],
        "log":{"loglevel":"none"},
        "outbounds":[{"protocol":"blackhole","tag":"deny"},
            {"protocol":"http","tag":"proxy","settings":{"servers":[{"address":"127.0.0.1","port":port}]}}],
        "routing":{"rules":[{"type":"field","network":"tcp,udp","outboundTag":"deny"}]}
    });
    let probe = readiness::prepare(&mut config, http_port).unwrap();
    let probe_port = probe.local_addr().unwrap().port();
    let mut core = Command::new(env::var("NETRAY_TEST_XRAY").unwrap())
        .args(["run", "-c", "stdin:", "-format", "json"])
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    drop((probe, http));
    core.stdin
        .take()
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .await
        .unwrap();
    let result = readiness::verify(http_port, probe_port, false).await;
    core.kill().await.unwrap();
    result.unwrap();
    assert!(peer.wait().await.unwrap().success());
}
