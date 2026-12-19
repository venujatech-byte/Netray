#[path = "../../src/proxy_transaction.rs"]
mod transaction;
use tokio::process::Command;
pub use transaction::{disable_system_proxy, enable_system_proxy};
use transaction::{run, Key, Settings};

fn proxy_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
}

fn targets(socks: u16, http: u16) -> Settings {
    vec![
        (
            ("ProxyServer", "REG_SZ"),
            Some(format!(
                "http=127.0.0.1:{http};https=127.0.0.1:{http};socks=127.0.0.1:{socks}"
            )),
        ),
        (
            ("ProxyOverride", "REG_SZ"),
            Some("<local>;localhost;127.0.0.1".into()),
        ),
        (("ProxyEnable", "REG_DWORD"), Some("1".into())),
    ]
}

async fn powershell(script: &str) -> Result<String, String> {
    run(proxy_command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]))
        .await
}

async fn read_settings() -> Result<Settings, String> {
    let output = powershell(r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)
$key = Get-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
$result = @{}
foreach ($name in 'ProxyEnable','ProxyServer','ProxyOverride') {
    if ($key.GetValueNames() -contains $name) {
        $kind = if ($name -eq 'ProxyEnable') { 'DWord' } else { 'String' }
        if ($key.GetValueKind($name).ToString() -ne $kind) { throw "Unsupported registry type for $name" }
        $result[$name] = [string]$key.GetValue($name)
    }
}
$result | ConvertTo-Json -Compress
"#).await?;
    let mut values: std::collections::HashMap<String, String> =
        serde_json::from_str(&output).map_err(|e| format!("Invalid proxy snapshot: {e}"))?;
    Ok(targets(0, 0)
        .into_iter()
        .map(|(key, _)| (key, values.remove(key.0)))
        .collect())
}

async fn write_setting((name, kind): Key, value: Option<&str>) -> Result<(), String> {
    let path = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    let mut cmd = proxy_command("reg");
    if let Some(value) = value {
        cmd.args(["add", path, "/v", name, "/t", kind, "/d", value, "/f"]);
    } else {
        cmd.args(["delete", path, "/v", name, "/f"]);
    }
    run(&mut cmd).await?;
    Ok(())
}

async fn refresh() -> Result<(), String> {
    powershell(r#"
$ErrorActionPreference='Stop'
$sig = @'
[DllImport("wininet.dll", SetLastError = true, CharSet = CharSet.Auto)]
public static extern bool InternetSetOption(IntPtr hInternet, int dwOption, IntPtr lpBuffer, int dwBufferLength);
'@
$type = Add-Type -MemberDefinition $sig -Name WinINet -Namespace Netray -PassThru
foreach ($option in 39,37) {
    if (!$type::InternetSetOption([IntPtr]::Zero, $option, [IntPtr]::Zero, 0)) { throw 'WinINet refresh failed' }
}
"#).await?;
    Ok(())
}
