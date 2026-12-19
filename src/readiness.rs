use serde_json::{json, Value};
use std::{
    net::TcpListener,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    process::Command,
    time::{sleep, timeout},
};

const HOSTS: [&str; 2] = ["www.gstatic.com", "connectivitycheck.gstatic.com"];
const PROBE: &str = "netray-verification";
const DENY: &str = "netray-verification-deny";

/// Reserve a private listener until launch. Only the two HTTPS checks may use it.
pub fn prepare(config: &mut Value, http_port: u16) -> Result<TcpListener, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let inbounds = config["inbounds"]
        .as_array_mut()
        .ok_or("Missing inbounds")?;
    if inbounds
        .iter()
        .any(|i| i["tag"] == PROBE || i["port"] == port)
    {
        return Err("Verification listener conflicts with a profile inbound".into());
    }
    match inbounds.iter().find(|i| i["port"] == http_port) {
        Some(i) if i["protocol"] != "http" || i["listen"] != "127.0.0.1" => {
            return Err("Local HTTP proxy port conflicts with an imported listener".into())
        }
        None => inbounds.push(
            json!({"listen":"127.0.0.1","port":http_port,"protocol":"http","tag":"netray-http"}),
        ),
        _ => {}
    }
    inbounds.push(json!({"tag":PROBE,"listen":"127.0.0.1","port":port,"protocol":"http"}));
    let outbounds = config["outbounds"]
        .as_array_mut()
        .ok_or("Missing outbounds")?;
    let index = outbounds
        .iter()
        .position(|o| o["tag"] == "proxy")
        .or_else(|| outbounds.iter().position(is_proxy))
        .ok_or("No proxy outbound to verify")?;
    if !is_proxy(&outbounds[index]) {
        return Err("The selected proxy outbound is direct or blocked".into());
    }
    if outbounds[index]["tag"].is_null() {
        outbounds[index]["tag"] = json!("netray-primary");
    }
    let tag = outbounds[index]["tag"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Invalid proxy tag")?
        .to_string();
    if outbounds.iter().any(|o| o["tag"] == DENY)
        || outbounds.iter().filter(|o| o["tag"] == tag).count() != 1
    {
        return Err("Conflicting outbound tags in verification config".into());
    }
    outbounds.push(json!({"tag":DENY,"protocol":"blackhole"}));
    let rules = config["routing"]["rules"]
        .as_array_mut()
        .ok_or("Missing routing rules")?;
    rules.splice(0..0,[
        json!({"type":"field","inboundTag":[PROBE],"domain":HOSTS.map(|h|format!("full:{h}")),"port":443,"outboundTag":tag}),
        json!({"type":"field","inboundTag":[PROBE],"outboundTag":DENY}),
    ]);
    Ok(listener)
}

pub fn is_proxy(o: &Value) -> bool {
    !matches!(
        o["protocol"].as_str(),
        Some("freedom" | "blackhole" | "dns" | "loopback" | "direct" | "block") | None
    )
}

async fn check_https(port: u16, host: &str) -> Result<u128, String> {
    let mut curl = Command::new("curl");
    #[cfg(windows)]
    curl.creation_flags(0x08000000);
    let started = Instant::now();
    let output = curl
        .kill_on_drop(true)
        .args([
            "-q",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--max-time",
            "5",
            "--proxy",
            &format!("http://127.0.0.1:{port}"),
            "--noproxy",
            "",
            "--output",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
            "--write-out",
            "%{http_code}",
            &format!("https://{host}/generate_204"),
        ])
        .output()
        .await
        .map_err(|e| format!("Cannot start curl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "HTTPS check failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if output.stdout != b"204" {
        return Err(format!(
            "Expected HTTPS 204, received {}",
            String::from_utf8_lossy(&output.stdout)
        ));
    }
    Ok(started.elapsed().as_millis())
}

#[cfg(not(windows))]
async fn adapter_up() -> bool {
    tokio::fs::read_to_string("/sys/class/net/netray0/flags")
        .await
        .ok()
        .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
        .is_some_and(|flags| flags & 1 != 0)
}

#[cfg(windows)]
async fn adapter_up() -> bool {
    Command::new("powershell").creation_flags(0x08000000).kill_on_drop(true)
        .args(["-NoProfile","-NonInteractive","-Command",
            "if ((Get-NetAdapter -Name wintun -ErrorAction SilentlyContinue).Status -ne 'Up') { exit 1 }"])
        .status().await.is_ok_and(|s|s.success())
}

pub async fn verify(http: u16, probe: u16, tun: bool) -> Result<u128, String> {
    timeout(Duration::from_secs(20), async {
        loop {
            if TcpStream::connect(("127.0.0.1", http)).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .map_err(|_| "Local HTTP proxy did not start")?;
    let mut last = String::new();
    for host in HOSTS.into_iter().cycle().take(4) {
        match timeout(Duration::from_secs(6), check_https(probe, host)).await {
            Ok(Ok(ms)) => {
                if tun {
                    timeout(Duration::from_secs(8), async {
                        while !adapter_up().await {
                            sleep(Duration::from_millis(500)).await;
                        }
                    })
                    .await
                    .map_err(|_| "Proxy verified but the TUN adapter is not up")?;
                }
                return Ok(ms);
            }
            Ok(Err(e)) => last = e,
            Err(_) => last = "HTTPS verification timed out".into(),
        }
        sleep(Duration::from_millis(250)).await;
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verification_precedes_bypass_without_overriding_user_traffic() {
        let mut config = json!({"inbounds":[],"outbounds":[{"tag":"direct","protocol":"freedom"},{"tag":"edge","protocol":"vless"}],
            "routing":{"rules":[{"type":"field","port":443,"outboundTag":"direct"}]}});
        let _port = prepare(&mut config, 10809).unwrap();
        let rules = &config["routing"]["rules"];
        assert_eq!(rules[0]["inboundTag"], json!([PROBE]));
        assert_eq!(rules[0]["outboundTag"], "edge");
        assert_eq!(rules[1]["outboundTag"], DENY);
        assert_eq!(rules[2]["outboundTag"], "direct");
        config["outbounds"][0]["tag"] = json!("proxy");
        config["inbounds"] = json!([]);
        assert!(prepare(&mut config, 10809).is_err());
    }

    #[tokio::test]
    async fn failed_connect_cannot_report_ready_and_attempts_end() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let peer = tokio::spawn(async move {
            listener.accept().await.unwrap();
            for host in HOSTS.into_iter().cycle().take(4) {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0; 1024];
                let n = socket.read(&mut buf).await.unwrap();
                assert!(
                    String::from_utf8_lossy(&buf[..n]).starts_with(&format!("CONNECT {host}:443 "))
                );
                socket
                    .write_all(b"HTTP/1.1 503 Unavailable\r\n\r\n")
                    .await
                    .unwrap();
            }
        });
        let result = timeout(Duration::from_secs(10), verify(port, port, false))
            .await
            .unwrap();
        assert!(result.is_err());
        timeout(Duration::from_secs(2), peer)
            .await
            .unwrap()
            .unwrap();
    }
}
