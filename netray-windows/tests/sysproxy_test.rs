#![cfg(unix)]
use netray_windows::sysproxy;
use std::{env, fs, os::unix::fs::PermissionsExt};

#[tokio::test]
async fn proxy_rolls_back_and_restores_only_owned_registry_values() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["reg", "powershell"] {
        let file = dir.path().join(name);
        fs::write(
            &file,
            r#"#!/usr/bin/python3
import json,os,sys
root=os.environ["PATH"]
path=root+"/state"
state=json.load(open(path))
if sys.argv[0].endswith("reg"):
    key=sys.argv[4]
    if key==os.getenv("FAIL_KEY"): sys.exit(1)
    if sys.argv[1]=="delete": del state[key]
    else: state[key]=sys.argv[8]
    json.dump(state,open(path,"w"))
elif "Get-Item" in sys.argv[-1]: print(json.dumps(state))
elif os.getenv("FAIL_REFRESH"): sys.exit(1)
"#,
        )
        .unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = dir.path().join("state");
    let original = serde_json::json!({"ProxyServer":"corp:80","ProxyEnable":"0"});
    fs::write(&path, original.to_string()).unwrap();
    let state = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    env::set_var("PATH", dir.path());
    env::set_var("FAIL_KEY", "ProxyOverride");
    assert!(sysproxy::enable_system_proxy(10808, 10809).await.is_err());
    assert_eq!(state(), original);
    env::remove_var("FAIL_KEY");
    env::set_var("FAIL_REFRESH", "1");
    assert!(sysproxy::enable_system_proxy(10808, 10809).await.is_err());
    assert_eq!(state(), original);
    env::remove_var("FAIL_REFRESH");
    sysproxy::enable_system_proxy(10808, 10809).await.unwrap();
    assert_eq!(state()["ProxyEnable"], "1");
    assert_eq!(
        state()["ProxyServer"],
        "http=127.0.0.1:10809;https=127.0.0.1:10809;socks=127.0.0.1:10808"
    );
    let mut changed = state();
    changed["ProxyServer"] = serde_json::json!("other:443");
    fs::write(&path, changed.to_string()).unwrap();
    sysproxy::disable_system_proxy().await.unwrap();
    assert_eq!(
        state(),
        serde_json::json!({"ProxyServer":"other:443","ProxyEnable":"0"})
    );
}
