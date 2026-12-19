#[path = "proxy_transaction.rs"]
mod transaction;
use tokio::process::Command;
pub use transaction::{disable_system_proxy, enable_system_proxy};
use transaction::{run, Key, Settings};

fn targets(socks: u16, http: u16) -> Settings {
    let mut settings = Vec::new();
    for (schema, port) in [
        ("org.gnome.system.proxy.socks", socks),
        ("org.gnome.system.proxy.http", http),
        ("org.gnome.system.proxy.https", http),
    ] {
        settings.push(((schema, "host"), Some("'127.0.0.1'".to_owned())));
        settings.push(((schema, "port"), Some(port.to_string())));
    }
    settings.push((
        ("org.gnome.system.proxy", "mode"),
        Some("'manual'".to_owned()),
    ));
    settings
}

async fn read_settings() -> Result<Settings, String> {
    let mut result = Vec::new();
    for ((schema, key), _) in targets(0, 0) {
        let value = run(Command::new("gsettings").args(["get", schema, key])).await?;
        if value.trim().is_empty() {
            return Err(format!("Missing {schema} {key}"));
        }
        result.push(((schema, key), Some(value.trim().to_owned())));
    }
    Ok(result)
}

async fn write_setting((schema, key): Key, value: Option<&str>) -> Result<(), String> {
    run(Command::new("gsettings").args([
        "set",
        schema,
        key,
        value.ok_or("Missing GNOME proxy value")?,
    ]))
    .await?;
    Ok(())
}

async fn refresh() -> Result<(), String> {
    Ok(())
}
