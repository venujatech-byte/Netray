use serde_json::Value;
use std::path::Path;

/// Validate via stdin so the dry run never writes profile credentials to disk.
pub async fn test_xray_config(xray_bin: &Path, config_json: &str) -> Result<(), String> {
    // If the config contains a TUN inbound, strip it for dry-run validation.
    // Xray attempts to create the real tun interface during -test mode,
    // which fails with EPERM for non-root users.
    let validation_json = if let Ok(mut val) = serde_json::from_str::<Value>(config_json) {
        if let Some(inbounds) = val.get_mut("inbounds").and_then(|i| i.as_array_mut()) {
            inbounds.retain(|ib| ib.get("protocol").and_then(|p| p.as_str()) != Some("tun"));
        }
        serde_json::to_string(&val).unwrap_or_else(|_| config_json.to_string())
    } else {
        config_json.to_string()
    };

    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;

    let mut cmd = tokio::process::Command::new(xray_bin);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
        if let Some(dir) = xray_bin.parent() {
            cmd.current_dir(dir);
        }
    }
    let mut child = cmd
        .args(["run", "-test", "-c", "stdin:", "-format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to execute Xray test: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("Missing Xray test stdin")?;
    let (write, output) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(
            async move { stdin.write_all(validation_json.as_bytes()).await },
            child.wait_with_output()
        )
    })
    .await
    .map_err(|_| "Xray validation timed out")?;

    match output {
        Ok(out) => {
            if out.status.success() {
                write.map_err(|e| format!("Failed to send test config: {e}"))
            } else {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{}\n{}", stdout, stderr);
                let error_lines: Vec<&str> = combined
                    .lines()
                    .filter(|l| l.contains("failed") || l.contains("error") || l.contains("Error"))
                    .collect();
                if error_lines.is_empty() {
                    Err(combined.trim().to_string())
                } else {
                    Err(error_lines.join("\n"))
                }
            }
        }
        Err(e) => Err(format!("Failed to execute Xray test: {}", e)),
    }
}
