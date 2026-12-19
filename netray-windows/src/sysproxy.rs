use tokio::process::Command;

fn proxy_command(program: &str) -> Command {
    #[allow(unused_mut)] // Mutated only by the Windows creation flags.
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
}

/// Enable Windows system-wide proxy routing via Registry (reg.exe)
pub async fn enable_system_proxy(socks_port: u16, http_port: u16) -> Result<(), String> {
    let reg_path = r#"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings"#;
    let proxy_server = format!("http=127.0.0.1:{};https=127.0.0.1:{};socks=127.0.0.1:{}", http_port, http_port, socks_port);

    // Enable only after the target and bypass list have been written successfully.
    for (name, kind, value) in [
        ("ProxyServer", "REG_SZ", proxy_server.as_str()),
        ("ProxyOverride", "REG_SZ", "<local>;localhost;127.0.0.1"),
        ("ProxyEnable", "REG_DWORD", "1"),
    ] {
        let output = proxy_command("reg")
            .args(["add", reg_path, "/v", name, "/t", kind, "/d", value, "/f"])
            .output().await.map_err(|error| format!("Could not run reg: {error}"))?;
        if !output.status.success() {
            return Err(format!("Could not set {name}: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
    }

    // 4. Force WinINet / Internet Settings refresh via PowerShell or rundll32
    let _ = proxy_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "
            $sig = @'
            [DllImport(\"wininet.dll\", SetLastError = true, CharSet = CharSet.Auto)]
            public static extern bool InternetSetOption(IntPtr hInternet, int dwOption, IntPtr lpBuffer, int dwBufferLength);
'@
            try {
                $type = Add-Type -MemberDefinition $sig -Name WinINet -Namespace Netray -PassThru
                $type::InternetSetOption([IntPtr]::Zero, 39, [IntPtr]::Zero, 0) | Out-Null
                $type::InternetSetOption([IntPtr]::Zero, 37, [IntPtr]::Zero, 0) | Out-Null
            } catch {}
        "])
        .output()
        .await;

    Ok(())
}

/// Disable Windows system-wide proxy and restore direct internet
pub async fn disable_system_proxy() -> Result<(), String> {
    let reg_path = r#"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings"#;

    let output = proxy_command("reg")
        .args(["add", reg_path, "/v", "ProxyEnable", "/t", "REG_DWORD", "/d", "0", "/f"])
        .output()
        .await.map_err(|error| format!("Could not disable system proxy: {error}"))?;
    if !output.status.success() {
        return Err(format!("Could not disable system proxy: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }

    let _ = proxy_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "
            $sig = @'
            [DllImport(\"wininet.dll\", SetLastError = true, CharSet = CharSet.Auto)]
            public static extern bool InternetSetOption(IntPtr hInternet, int dwOption, IntPtr lpBuffer, int dwBufferLength);
'@
            try {
                $type = Add-Type -MemberDefinition $sig -Name WinINet -Namespace Netray -PassThru
                $type::InternetSetOption([IntPtr]::Zero, 39, [IntPtr]::Zero, 0) | Out-Null
                $type::InternetSetOption([IntPtr]::Zero, 37, [IntPtr]::Zero, 0) | Out-Null
            } catch {}
        "])
        .output()
        .await;
    Ok(())
}

#[cfg(test)]
mod tests {


    #[test]
    fn test_proxy_format() {
        let socks_port = 10808;
        let http_port = 10809;
        let proxy_server = format!("http=127.0.0.1:{};https=127.0.0.1:{};socks=127.0.0.1:{}", http_port, http_port, socks_port);
        assert_eq!(proxy_server, "http=127.0.0.1:10809;https=127.0.0.1:10809;socks=127.0.0.1:10808");
    }
}
