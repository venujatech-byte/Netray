use super::{read_settings, refresh, targets, write_setting};
use tokio::sync::Mutex;

pub(super) type Key = (&'static str, &'static str);
pub(super) type Settings = Vec<(Key, Option<String>)>;

struct Change {
    key: Key,
    prior: Option<String>,
    applied: Option<String>,
}

// Both desktops permit one active worker. Retain failed restores for the next attempt.
static OWNED: Mutex<Vec<Change>> = Mutex::const_new(Vec::new());

async fn restore(changes: &mut Vec<Change>) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let current = read_settings().await?;
    let mut errors = Vec::new();
    for i in (0..changes.len()).rev() {
        let change = &changes[i];
        if current
            .iter()
            .any(|(k, v)| *k == change.key && *v == change.applied)
        {
            if let Err(e) = write_setting(change.key, change.prior.as_deref()).await {
                errors.push(e);
                continue;
            }
        }
        changes.remove(i);
    }
    if let Err(e) = refresh().await {
        errors.push(e);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(". "))
    }
}

pub async fn enable_system_proxy(socks: u16, http: u16) -> Result<(), String> {
    let mut changes = OWNED.lock().await;
    restore(&mut changes).await?;
    let before = read_settings().await?;
    let setup = async {
        for (key, applied) in targets(socks, http) {
            let prior = before
                .iter()
                .find(|(k, _)| *k == key)
                .ok_or("Incomplete proxy snapshot")?
                .1
                .clone();
            if prior == applied {
                continue;
            }
            changes.push(Change {
                key,
                prior,
                applied: applied.clone(),
            });
            write_setting(key, applied.as_deref()).await?;
        }
        refresh().await
    }
    .await;
    if let Err(e) = setup {
        return match restore(&mut changes).await {
            Ok(()) => Err(e),
            Err(rollback) => Err(format!("{e}. Proxy rollback failed: {rollback}")),
        };
    }
    Ok(())
}

pub async fn disable_system_proxy() -> Result<(), String> {
    restore(&mut *OWNED.lock().await).await
}

pub(super) async fn run(cmd: &mut tokio::process::Command) -> Result<String, String> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        cmd.kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| "Proxy command timed out".to_string())?
    .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "Proxy command failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
