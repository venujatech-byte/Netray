// Run against fake commands only. Never change the developer's Windows registry.
#![cfg(unix)]

use netray_windows::sysproxy;
use std::{env, fs, os::unix::fs::PermissionsExt};

#[tokio::test]
async fn proxy_enables_last_and_stops_on_registry_failure() {
    let dir = env::temp_dir().join(format!("netray-reg-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (name, script) in [
        ("reg", r#"echo "$4 $8" >> "$PATH/calls"
[ "$4" != "$FAIL_KEY" ]"#),
        ("powershell", "exit 0"),
    ] {
        let file = dir.join(name);
        fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    // This integration test has its own process.
    env::set_var("PATH", &dir);
    env::set_var("FAIL_KEY", "ProxyOverride");
    let calls = dir.join("calls");
    assert!(sysproxy::enable_system_proxy(10808, 10809).await.is_err());
    assert!(!fs::read_to_string(&calls).unwrap().contains("ProxyEnable"));
    env::remove_var("FAIL_KEY");
    fs::write(&calls, "").unwrap();
    sysproxy::enable_system_proxy(10808, 10809).await.unwrap();
    sysproxy::disable_system_proxy().await.unwrap();
    assert_eq!(fs::read_to_string(calls).unwrap(), concat!(
        "ProxyServer http=127.0.0.1:10809;https=127.0.0.1:10809;socks=127.0.0.1:10808\n",
        "ProxyOverride <local>;localhost;127.0.0.1\n",
        "ProxyEnable 1\nProxyEnable 0\n",
    ));
    env::set_var("FAIL_KEY", "ProxyEnable");
    assert!(sysproxy::disable_system_proxy().await.is_err());
    fs::remove_dir_all(dir).unwrap();
}
