use serde_json::{json, Value};
use std::collections::HashMap;

fn transport_key(network: &str) -> Option<&'static str> {
    match network {
        "httpupgrade" => Some("httpupgradeSettings"),
        "xhttp" | "splithttp" => Some("xhttpSettings"),
        _ => None,
    }
}

pub fn apply(stream: &mut Value, query: &HashMap<String, String>) {
    if stream["security"] == "tls" {
        if let Some(raw) = query.get("alpn") {
            let list: Vec<_> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "none")
                .collect();
            if !list.is_empty() {
                stream["tlsSettings"]["alpn"] = json!(list);
            }
        }
    }
    if let Some(key) = stream["network"].as_str().and_then(transport_key) {
        let mut settings = json!({"path":query.get("path").map(String::as_str).unwrap_or("/")});
        if let Some(host) = query.get("host") {
            settings["host"] = json!(host);
        }
        if key == "xhttpSettings" {
            if let Some(mode) = query.get("mode") {
                settings["mode"] = json!(mode);
            }
        }
        stream[key] = settings;
    }
}

pub fn append_query(stream: &Value, query: &mut Vec<String>) {
    let mut append = |name: &str, value: &str| {
        query.push(
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair(name, value)
                .finish(),
        );
    };
    if let Some(list) = stream["tlsSettings"]["alpn"].as_array() {
        append(
            "alpn",
            &list
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let Some(key) = stream["network"].as_str().and_then(transport_key) {
        for name in ["host", "path", "mode"] {
            if let Some(value) = stream[key][name].as_str() {
                append(name, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{generate_share_link, parse_and_generate_xray_config};
    use super::*;

    const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

    #[test]
    fn preserves_tls_and_transport_options() {
        for network in ["tcp", "httpupgrade", "xhttp"] {
            let link = format!("vless://{UUID}@example.org:443?security=tls&type={network}&alpn=h2%2Chttp%2F1.1&host=edge.example.org&path=%2Fa%3Fb%3D1%26c%3D2&mode=packet-up");
            let parse = |uri: &str| -> Value {
                serde_json::from_str(
                    &parse_and_generate_xray_config(uri, 10808, 10809, false).unwrap(),
                )
                .unwrap()
            };
            let config = parse(&link);
            let stream = &config["outbounds"][0]["streamSettings"];
            assert_eq!(stream["tlsSettings"]["alpn"], json!(["h2", "http/1.1"]));
            if let Some(key) = transport_key(network) {
                assert_eq!(stream[key]["host"], "edge.example.org");
                assert_eq!(stream[key]["path"], "/a?b=1&c=2");
            }
            let exported = generate_share_link(&config.to_string(), "sample");
            let roundtrip = parse(&exported);
            assert_eq!(&roundtrip["outbounds"][0]["streamSettings"], stream);
        }
    }

    #[tokio::test]
    #[ignore = "requires NETRAY_TEST_XRAY"]
    async fn real_vless_transport_peer() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let binary = std::env::var("NETRAY_TEST_XRAY").unwrap();
        for network in ["httpupgrade", "xhttp"] {
            let destination = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = destination.local_addr().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let mut stream = json!({"network":network});
            stream[transport_key(network).unwrap()] =
                json!({"host":"edge.example.org","path":"/peer"});
            let peer = json!({
                "log":{"loglevel":"none"},"inbounds":[{"protocol":"vless","listen":"127.0.0.1","port":port,
                    "settings":{"clients":[{"id":UUID}],"decryption":"none"},"streamSettings":stream}],
                "outbounds":[{"protocol":"freedom","settings":{"redirect":address.to_string(),"finalRules":[{"action":"allow","ip":["127.0.0.1"],"port":address.port()}]}}]
            });
            let responder = tokio::spawn(async move {
                let (mut socket, _) = destination.accept().await.unwrap();
                let mut buf = [0; 1024];
                assert!(socket.read(&mut buf).await.unwrap() > 0);
                socket
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            });
            drop(listener);
            let mut child = tokio::process::Command::new(&binary)
                .args(["run", "-c", "stdin:", "-format", "json"])
                .stdin(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(peer.to_string().as_bytes())
                .await
                .unwrap();
            let uri = format!(
                "vless://{UUID}@127.0.0.1:{port}?type={network}&host=edge.example.org&path=%2Fpeer"
            );
            let config = parse_and_generate_xray_config(&uri, 10808, 10809, false).unwrap();
            let result = super::super::latency::measure(
                std::path::Path::new(&binary),
                serde_json::from_str(&config).unwrap(),
            )
            .await;
            child.kill().await.unwrap();
            result.unwrap();
            responder.await.unwrap();
        }
    }
}
