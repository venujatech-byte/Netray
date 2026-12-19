use serde_json::{json, Value};

pub fn validate_listeners(config: &Value) -> Result<(), String> {
    // Xray decodes JSON keys case-insensitively. Reject aliases that could override checked values.
    let canonical = |object: &Value, fields: &[&str]| -> Result<(), String> {
        for key in object.as_object().ok_or("Expected a JSON object")?.keys() {
            if fields.iter().any(|field| key != field && key.eq_ignore_ascii_case(field)) {
                return Err(format!("Use lowercase {key} in Xray listener settings"));
            }
        }
        Ok(())
    };
    canonical(config, &["inbounds", "metrics", "api"])?;
    for (index, inbound) in config["inbounds"].as_array().ok_or("Expected an inbounds array")?.iter().enumerate() {
        canonical(inbound, &["listen", "protocol"])?;
        if inbound["protocol"] == "tun" { continue; }
        let address = inbound["listen"].as_str().unwrap_or_default();
        if !address.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
            return Err(format!("Inbound {} needs an explicit loopback listen address (127.0.0.1 or ::1).", index + 1));
        }
    }
    if !config["metrics"].is_null() {
        canonical(&config["metrics"], &["listen"])?;
        if let Some(listen) = config["metrics"].get("listen") {
            if !listen.as_str().and_then(|s| s.parse::<std::net::SocketAddr>().ok()).is_some_and(|a| a.ip().is_loopback()) {
                return Err("Metrics must listen on a loopback address.".into());
            }
        }
    }
    if config["api"].is_object() { canonical(&config["api"], &["listen"])?; }
    Ok(())
}

pub fn apply_ipv6_policy(config: &mut Value, enabled: bool) {
    if enabled { return; }
    // Keep IPv6 captured by TUN so disabled traffic cannot escape over the physical NIC.
    config["dns"]["queryStrategy"] = json!("UseIPv4");
    if config["outbounds"].is_array() {
        config["outbounds"].as_array_mut().unwrap().push(json!({"tag":"netray-ipv6-block", "protocol":"blackhole"}));
    }
    if config["routing"]["rules"].is_null() { config["routing"]["rules"] = json!([]); }
    if let Some(rules) = config["routing"]["rules"].as_array_mut() {
        rules.insert(0, json!({"type":"field", "ip":["::/0"], "outboundTag":"netray-ipv6-block"}));
    }
}

pub fn apply_lan_policy(config: &mut Value, enabled: bool) {
    if !enabled { return; }
    config["outbounds"].as_array_mut().unwrap().push(json!({"tag":"netray-lan-direct", "protocol":"freedom"}));
    if config["routing"]["rules"].is_null() { config["routing"]["rules"] = json!([]); }
    if let Some(rules) = config["routing"]["rules"].as_array_mut() {
        rules.insert(0, json!({"type":"field", "ip":["10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8", "169.254.0.0/16", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7", "fe80::/10"], "outboundTag":"netray-lan-direct"}));
    }
}

pub fn apply_dns_policy(config: &mut Value, raw: &str, ipv6: bool, override_dns: bool) -> Result<(), String> {
    if !config.is_object() { return Err("Xray config must be an object.".into()); }
    if !config["outbounds"].is_array() { return Err("Xray outbounds must be an array.".into()); }
    for key in ["dns", "routing"] {
        if config[key].is_null() { config[key] = json!({}); }
        if !config[key].is_object() { return Err(format!("Xray {key} must be an object.")); }
    }
    if config["routing"]["rules"].is_null() { config["routing"]["rules"] = json!([]); }
    if !config["routing"]["rules"].is_array() { return Err("Xray routing rules must be an array.".into()); }
    let dns = &mut config["dns"];
    if dns.get("servers").is_some_and(|s| !s.is_array()) {
        return Err("Xray DNS servers must be an array.".into());
    }
    if !ipv6 { dns["queryStrategy"] = json!("UseIPv4"); }
    if !override_dns && dns["servers"].as_array().is_some_and(|servers| !servers.is_empty()) {
        return Ok(());
    }
    let mut servers = Vec::new();
    for part in raw.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()) {
        let address: std::net::IpAddr = part.parse().map_err(|_| format!("Invalid DNS server IP address: {part}"))?;
        if address.is_unspecified() || address.is_multicast() { return Err(format!("Invalid DNS server address: {part}")); }
        if !ipv6 && address.is_ipv6() { continue; }
        let value = address.to_string();
        if !servers.contains(&value) { servers.push(value); }
    }
    if servers.is_empty() { return Err("Enter at least one usable DNS server IP address.".into()); }
    dns["servers"] = json!(servers);
    if override_dns || dns["queryStrategy"].is_null() {
        dns["queryStrategy"] = json!(if ipv6 { "UseIP" } else { "UseIPv4" });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_dns_wins_until_override() {
        let profile = json!({"servers":[{"address":"https://example.org/dns-query","domains":["domain:example.org"]}],"queryStrategy":"UseIPv6","hosts":{"internal":"192.0.2.1"}});
        let mut config = json!({"outbounds":[],"dns":profile});
        apply_dns_policy(&mut config, "1.1.1.1", true, false).unwrap();
        assert_eq!(config["dns"], profile);
        apply_dns_policy(&mut config, "1.1.1.1", true, true).unwrap();
        assert_eq!(config["dns"]["servers"], json!(["1.1.1.1"]));
        assert_eq!(config["dns"]["hosts"], profile["hosts"]);
        assert_eq!(config["dns"]["queryStrategy"], "UseIP");
    }

    #[test]
    fn imports_require_local_listeners() {
        let mut config = json!({"inbounds":[{"protocol":"tun"},{"protocol":"socks"}]});
        assert!(validate_listeners(&config).is_err());
        for address in ["0.0.0.0", "::", "192.168.0.3", "example.org"] {
            config["inbounds"][1]["listen"] = json!(address);
            assert!(validate_listeners(&config).is_err());
        }
        for address in ["127.0.0.1", "::1"] {
            config["inbounds"][1]["listen"] = json!(address);
            validate_listeners(&config).unwrap();
        }
        config["inbounds"][1]["Listen"] = json!("0.0.0.0");
        assert!(validate_listeners(&config).is_err());
    }

    #[test]
    fn disabled_ipv6_stays_blocked_ahead_of_lan_bypass() {
        let mut config = json!({"outbounds":[],"routing":{"rules":[]}});
        apply_lan_policy(&mut config, true);
        apply_ipv6_policy(&mut config, false);
        assert_eq!(config["routing"]["rules"][0]["ip"][0], "::/0");
        assert_eq!(config["routing"]["rules"][1]["outboundTag"], "netray-lan-direct");
    }
    #[test]
    fn dns_validation_and_ipv6_filtering() {
        let mut config = json!({"outbounds":[]});
        assert!(apply_dns_policy(&mut config, "invalid", true, false).is_err());
        assert!(apply_dns_policy(&mut config, "2606:4700:4700::1111", false, false).is_err());
        apply_dns_policy(&mut config, "1.1.1.1, 1.1.1.1, 2606:4700:4700::1111", false, false).unwrap();
        assert_eq!(config["dns"]["servers"], json!(["1.1.1.1"]));
        assert_eq!(config["dns"]["queryStrategy"], "UseIPv4");
    }
}
