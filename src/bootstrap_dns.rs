use serde_json::{json, Value};
use std::{net::IpAddr, time::Duration};
use tokio::net::lookup_host;

pub async fn pin_proxy_address(config: &mut Value) -> Result<(), String> {
    let outbounds = config["outbounds"]
        .as_array()
        .ok_or("Xray config has no outbounds")?;
    let proxy = outbounds
        .iter()
        .find(|outbound| outbound["tag"] == "proxy")
        .or_else(|| {
            outbounds.iter().find(|outbound| {
                !matches!(
                    outbound["protocol"].as_str(),
                    Some("dns" | "freedom" | "blackhole") | None
                )
            })
        })
        .ok_or("Xray config has no proxy outbound")?;
    let settings = &proxy["settings"];
    let mut endpoints = Vec::new();
    if proxy["protocol"] == "wireguard" {
        let peers = settings["peers"]
            .as_array()
            .ok_or("WireGuard peers are missing")?;
        for peer in peers {
            let endpoint = peer["endpoint"]
                .as_str()
                .ok_or("Missing WireGuard peer endpoint")?;
            let (host, port) = endpoint
                .rsplit_once(':')
                .ok_or("WireGuard endpoint needs a port")?;
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|&p| p != 0)
                .ok_or("Invalid WireGuard port")?;
            endpoints.push((host, port));
        }
    } else {
        let servers = settings["vnext"]
            .as_array()
            .or_else(|| settings["servers"].as_array());
        let servers = servers
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(settings));
        for server in servers {
            let host = server["address"]
                .as_str()
                .ok_or("Proxy server address is missing")?;
            let port = match server.get("port") {
                None => 443,
                Some(p) => p
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .filter(|&n| n > 0)
                    .ok_or("Invalid proxy port")?,
            };
            endpoints.push((host, port));
        }
    }
    if endpoints.is_empty() {
        return Err("Proxy outbound has no endpoints".into());
    }
    let mut pins = serde_json::Map::new();
    for (host, port) in endpoints {
        let host = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        if host.is_empty() {
            return Err("Proxy server address is missing".into());
        }
        if host.parse::<IpAddr>().is_ok()
            || config["dns"]["hosts"].get(host).is_some()
            || pins.contains_key(host)
        {
            continue;
        }
        let addresses = tokio::time::timeout(Duration::from_secs(5), lookup_host((host, port)))
            .await
            .map_err(|_| format!("System DNS timed out resolving proxy server '{host}'."))?
            .map_err(|error| {
                format!("System DNS could not resolve proxy server '{host}': {error}")
            })?
            .map(|address| address.ip().to_string())
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(format!(
                "System DNS returned no addresses for proxy server '{host}'."
            ));
        }
        pins.insert(host.to_owned(), json!(addresses));
    }
    if pins.is_empty() {
        return Ok(());
    }
    let hosts = config["dns"]
        .as_object_mut()
        .ok_or("TUN DNS configuration is missing")?
        .entry("hosts")
        .or_insert_with(|| json!({}));
    let hosts = hosts
        .as_object_mut()
        .ok_or("Xray DNS hosts must be an object")?;
    hosts.extend(pins);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wireguard_peers_and_flat_endpoints() {
        let mut config = json!({"dns":{},"outbounds":[{"protocol":"wireguard","settings":{"peers":[
            {"endpoint":"[2001:db8::1]:51820"},{"endpoint":"192.0.2.1:51820"},{"endpoint":"localhost:51820"}
        ]}}]});
        pin_proxy_address(&mut config).await.unwrap();
        assert_eq!(config["dns"]["hosts"].as_object().unwrap().len(), 1);
        assert!(config["dns"]["hosts"]["localhost"].is_array());
        config["outbounds"][0]["settings"]["peers"][0]["endpoint"] = json!("localhost:99999");
        assert!(pin_proxy_address(&mut config).await.is_err());
        config["outbounds"][0] =
            json!({"protocol":"vless","settings":{"address":"[::1]","port":443}});
        pin_proxy_address(&mut config).await.unwrap();
    }

    #[tokio::test]
    async fn maps_proxy_hostname_before_tun_dns_starts() {
        let mut config = json!({"outbounds": [{"tag":"proxy","protocol":"vless","settings":{
            "vnext":[{"address":"localhost","port":443}]
        }}], "dns":{"servers":["https://1.1.1.1/dns-query"]}});
        pin_proxy_address(&mut config).await.unwrap();
        assert!(!config["dns"]["hosts"]["localhost"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(config["dns"]["servers"][0], "https://1.1.1.1/dns-query");
    }

    #[tokio::test]
    async fn preserves_a_user_override_for_the_proxy_host() {
        let mut config = json!({"outbounds": [{"tag":"proxy","protocol":"vless","settings":{
            "vnext":[{"address":"localhost","port":443}]
        }}], "dns":{"hosts":{"localhost":"192.0.2.10"}}});
        pin_proxy_address(&mut config).await.unwrap();
        assert_eq!(config["dns"]["hosts"]["localhost"], "192.0.2.10");
    }

    #[tokio::test]
    async fn leaves_ip_endpoints_and_existing_dns_hosts_alone() {
        let mut config = json!({"outbounds": [{"tag":"proxy","protocol":"vless","settings":{
            "vnext":[{"address":"203.0.113.1","port":443}]
        }}], "dns":{"hosts":{"existing.test":"192.0.2.1"}}});
        pin_proxy_address(&mut config).await.unwrap();
        assert_eq!(config["dns"]["hosts"]["existing.test"], "192.0.2.1");
    }
}
