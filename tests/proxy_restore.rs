#![cfg(target_os = "linux")]
#[path = "../src/sysproxy.rs"]
mod sysproxy;

#[tokio::test]
async fn restore_gnome_proxy_without_changing_desktop_settings() {
    use std::{env, fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("gsettings");
    fs::write(
        &file,
        r#"#!/bin/sh
path="$PATH/$2.$3"
if [ "$1" = get ]; then
    if [ -f "$path" ]; then /bin/cat "$path"; else echo "'prior'"; fi
elif [ "$2.$3" = "$FAIL" ]; then exit 1
else printf '%s' "$4" > "$path"
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    env::set_var("PATH", dir.path());
    let mode = dir.path().join("org.gnome.system.proxy.mode");
    let host = dir.path().join("org.gnome.system.proxy.socks.host");
    fs::write(&mode, "'auto'").unwrap();
    env::set_var("FAIL", "org.gnome.system.proxy.http.host");
    assert!(sysproxy::enable_system_proxy(10808, 10809).await.is_err());
    assert_eq!(fs::read_to_string(&host).unwrap(), "'prior'");
    env::remove_var("FAIL");
    sysproxy::enable_system_proxy(10808, 10809).await.unwrap();
    assert_eq!(fs::read_to_string(&mode).unwrap(), "'manual'");
    fs::write(&host, "'external'").unwrap();
    sysproxy::disable_system_proxy().await.unwrap();
    assert_eq!(fs::read_to_string(mode).unwrap(), "'auto'");
    assert_eq!(fs::read_to_string(host).unwrap(), "'external'");
}
