use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex},
};

static PROXY_TAGS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

pub fn set_traffic_outbounds(config: &Value) {
    *PROXY_TAGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = proxy_tags(config);
}

fn proxy_tags(config: &Value) -> HashSet<String> {
    config["outbounds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| {
            !matches!(
                o["protocol"].as_str(),
                Some("freedom" | "blackhole" | "dns" | "loopback" | "direct" | "block") | None
            )
        })
        .filter_map(|o| o["tag"].as_str().map(str::to_owned))
        .collect()
}

pub async fn query_xray_traffic() -> Result<(u64, u64), String> {
    let tags = PROXY_TAGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let mut command = tokio::process::Command::new(super::find_xray_binary()?);
    let server = format!("127.0.0.1:{}", super::xray_stats_port());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command
        .args([
            "api",
            "statsquery",
            "-s",
            &server,
            "-pattern",
            "outbound>>>",
            "-reset",
        ])
        .output()
        .await
        .map_err(|error| format!("Could not query Xray traffic stats: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let response: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Invalid Xray stats response: {error}"))?;
    Ok(proxied_bytes(&response, &tags))
}

fn proxied_bytes(response: &Value, tags: &HashSet<String>) -> (u64, u64) {
    let mut uploaded = 0u64;
    let mut downloaded = 0u64;
    for stat in response["stat"].as_array().into_iter().flatten() {
        let name = stat["name"].as_str().unwrap_or_default();
        let tag = name.split(">>>").nth(1).unwrap_or_default();
        if !name.starts_with("outbound>>>") || !tags.contains(tag) {
            continue;
        }
        if name.ends_with(">>>uplink") {
            uploaded = uploaded.saturating_add(stat["value"].as_u64().unwrap_or(0));
        } else if name.ends_with(">>>downlink") {
            downloaded = downloaded.saturating_add(stat["value"].as_u64().unwrap_or(0));
        }
    }
    (uploaded, downloaded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_counts_proxied_outbound_protocols() {
        let tags = proxy_tags(&json!({"outbounds":[
            {"tag":"netray-lan-direct","protocol":"freedom"},
            {"tag":"office","protocol":"freedom"},
            {"tag":"dns","protocol":"dns"},
            {"tag":"exit","protocol":"vless"}
        ]}));
        let stats = json!({"stat":[
            {"name":"outbound>>>netray-lan-direct>>>traffic>>>downlink","value":1048694},
            {"name":"outbound>>>office>>>traffic>>>uplink","value":13},
            {"name":"outbound>>>dns>>>traffic>>>uplink","value":99},
            {"name":"outbound>>>exit>>>traffic>>>uplink","value":7},
            {"name":"outbound>>>exit>>>traffic>>>downlink","value":19}
        ]});
        assert_eq!(proxied_bytes(&stats, &tags), (7, 19));
    }
}
