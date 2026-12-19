//! In-App Auto-Updater & Version Checker for Netray
//!
//! Checks GitHub CI Releases for newer versions of Netray, notifies the user in UI,
//! and provides one-click in-app download, staging, binary replacement, and application restart.

#[path = "update_integrity.rs"]
mod integrity;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const GITHUB_REPO: &str = "venujatech-byte/Netray";
pub const RELEASES_API_URL: &str = "https://api.github.com/repos/venujatech-byte/Netray/releases/latest";

pub fn clean_markdown_inline(line: &str) -> String {
    line.replace("**", "").replace("__", "").replace('`', "")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub release_name: String,
    pub release_notes: String,
    pub download_url: String,
    pub expected_sha256: String,
    pub asset_name: String,
    pub published_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    Available(ReleaseInfo),
    UpToDate(String),
    Downloading { version: String, status: String },
    Downloaded { info: ReleaseInfo, staged_binary: PathBuf },
    Applying,
    ReadyToRestart { version: String },
    Error(String),
}

/// Parses a semver-like string ("0.1.26" or "v0.1.26") into (major, minor, patch).
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let clean = v.trim().trim_start_matches(|c| c == 'v' || c == 'V');
    let mut parts = clean.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split('-').next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// Returns true if `remote` is strictly newer than `local`.
pub fn is_newer_version(remote: &str, local: &str) -> bool {
    match (parse_version(remote), parse_version(local)) {
        (Some(r), Some(l)) => r > l,
        _ => false,
    }
}

/// Parses the JSON payload from GitHub releases/latest into a ReleaseInfo matching the current OS.
pub fn parse_github_release_json(json_str: &str, target_os: &str) -> Result<ReleaseInfo, String> {
    let val: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid GitHub API response: {e}"))?;

    let tag_name = val["tag_name"]
        .as_str()
        .ok_or("Release is missing tag_name")?
        .to_string();
    let release_name = val["name"].as_str().unwrap_or(&tag_name).to_string();
    let release_notes = val["body"].as_str().unwrap_or("").to_string();
    let published_at = val["published_at"].as_str().unwrap_or("").to_string();
    let version = tag_name
        .trim_start_matches(|c| c == 'v' || c == 'V')
        .to_string();

    let assets = val["assets"]
        .as_array()
        .ok_or("Release has no assets array")?;

    let (asset_name, download_url) = find_matching_asset(assets, target_os)?;

    Ok(ReleaseInfo {
        version,
        tag_name,
        release_name,
        release_notes,
        expected_sha256: integrity::github_digest(assets, &asset_name, &download_url)?,
        download_url,
        asset_name,
        published_at,
    })
}

fn find_matching_asset(
    assets: &[serde_json::Value],
    target_os: &str,
) -> Result<(String, String), String> {
    for asset in assets {
        let name = asset["name"].as_str().unwrap_or("");
        let url = asset["browser_download_url"].as_str().unwrap_or("");
        if url.is_empty() {
            continue;
        }

        let name_lower = name.to_lowercase();
        if target_os == "windows" {
            // e.g. netray-windows-0.1.26.zip
            if name_lower.contains("windows") && name_lower.ends_with(".zip") {
                return Ok((name.to_string(), url.to_string()));
            }
        } else if !target_os.starts_with("linux") {
            if name_lower.contains("linux") && name_lower.ends_with(".tar.gz") {
                return Ok((name.to_string(), url.to_string()));
            }
        }
    }

    if target_os.starts_with("linux-") {
        let arch = match std::env::consts::ARCH { "x86_64" => "x86_64", "aarch64" => "aarch64", _ => "" };
        let suffix = match target_os {
            "linux-fedora" if !arch.is_empty() => format!(".{arch}.rpm"),
            "linux-arch" if !arch.is_empty() => format!("-{arch}.pkg.tar.zst"),
            "linux-debian" => match arch { "x86_64" => ".amd64.deb".to_string(), "aarch64" => ".arm64.deb".to_string(), _ => String::new() },
            _ => String::new(),
        };
        if !suffix.is_empty() {
            if let Some(asset) = assets.iter().find(|asset| {
                let name = asset["name"].as_str().unwrap_or("").to_lowercase();
                let url = asset["browser_download_url"].as_str().unwrap_or("");
                name.starts_with("netray-") && name.ends_with(&suffix) && !url.is_empty()
            }) {
                return Ok((
                    asset["name"].as_str().unwrap().to_string(),
                    asset["browser_download_url"].as_str().unwrap().to_string(),
                ));
            }
        }
    }

    // Fallback: search for any .zip on Windows or .tar.gz on Linux
    for asset in assets {
        let name = asset["name"].as_str().unwrap_or("");
        let url = asset["browser_download_url"].as_str().unwrap_or("");
        if url.is_empty() {
            continue;
        }
        let name_lower = name.to_lowercase();
        if target_os == "windows" && name_lower.ends_with(".zip") {
            return Ok((name.to_string(), url.to_string()));
        } else if target_os != "windows" && name_lower.ends_with(".tar.gz") {
            return Ok((name.to_string(), url.to_string()));
        }
    }

    Err(format!(
        "No compatible release package found for target OS: {target_os}"
    ))
}

/// Checks GitHub for the latest release and returns ReleaseInfo if a newer version is available.
pub async fn check_for_updates(current_version: &str) -> Result<Option<ReleaseInfo>, String> {
    tokio::task::spawn_blocking({
        let curr = current_version.to_string();
        move || {
            let target_os = if cfg!(target_os = "windows") {
                "windows"
            } else {
                linux_package_target()
            };

            #[allow(unused_mut)]
            let mut cmd = std::process::Command::new("curl");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let output = cmd
                .args([
                    "-q", "--proto", "=https", "--proto-redir", "=https", "-fsL",
                    "-m",
                    "10",
                    "-H",
                    "User-Agent: Netray-App",
                    RELEASES_API_URL,
                ])
                .output()
                .map_err(|e| format!("Could not reach GitHub update server: {e}"))?;

            if !output.status.success() {
                return Err(format!(
                    "GitHub API request failed with status {:?}",
                    output.status.code()
                ));
            }

            let body = String::from_utf8_lossy(&output.stdout);
            let release = parse_github_release_json(&body, target_os)?;

            if is_newer_version(&release.version, &curr) {
                Ok(Some(release))
            } else {
                Ok(None)
            }
        }
    })
    .await
    .unwrap_or_else(|e| Err(format!("Task execution error: {e}")))
}

/// Downloads and extracts the update package into a staging directory, returning the staged binary path.
pub async fn download_and_extract_update(info: ReleaseInfo) -> Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || {
        let staging = integrity::staging_dir(&info.asset_name, &info.download_url)?;
        let update_dir = staging.path();

        let archive_path = update_dir.join(&info.asset_name);

        // 1. Download via curl
        #[allow(unused_mut)]
        let mut curl_cmd = std::process::Command::new("curl");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            curl_cmd.creation_flags(0x08000000);
        }
        let curl_status = curl_cmd
            .args([
                "-q", "--proto", "=https", "--proto-redir", "=https", "-fsL",
                "-m",
                "180",
                "-o",
                &archive_path.to_string_lossy(),
                &info.download_url,
            ])
            .status()
            .map_err(|e| format!("Failed to download update artifact: {e}"))?;

        if !curl_status.success() || !archive_path.exists() {
            return Err("Failed to download release archive from GitHub.".to_string());
        }

        integrity::verify_file_sha256(&archive_path, &info.expected_sha256)?;
        if is_linux_package(&archive_path) {
            let _ = staging.keep();
            return Ok(archive_path);
        }

        // 2. Extract
        let extract_dir = update_dir.join("extracted");
        std::fs::create_dir_all(&extract_dir)
            .map_err(|e| format!("Failed to create extract dir: {e}"))?;

        extract_archive(&archive_path, &extract_dir)?;

        // 3. Locate new binary
        let binary_name = if cfg!(target_os = "windows") {
            "netray-windows.exe"
        } else {
            "netray"
        };

        let found_binary = find_file_recursive(&extract_dir, binary_name)
            .or_else(|| {
                if cfg!(target_os = "windows") {
                    find_file_recursive(&extract_dir, "netray.exe")
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                format!("Updated executable '{binary_name}' was not found in release archive.")
            })?;

        // 4. Also copy updated auxiliary assets (xray, geoip.dat, geosite.dat) next to the staged binary
        copy_auxiliary_assets(&extract_dir, &found_binary);

        let _ = staging.keep();
        Ok(found_binary)
    })
    .await
    .unwrap_or_else(|e| Err(format!("Task execution error: {e}")))
}

fn extract_archive(archive_path: &Path, extract_dir: &Path) -> Result<(), String> {
    let archive_str = archive_path.to_string_lossy();
    let extract_str = extract_dir.to_string_lossy();

    #[cfg(target_os = "windows")]
    {
        // Try native tar.exe (available in Windows 10/11)
        #[allow(unused_mut)]
        let mut tar_cmd = std::process::Command::new("tar");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            tar_cmd.creation_flags(0x08000000);
        }
        let tar_res = tar_cmd
            .args(["-xf", &archive_str, "-C", &extract_str])
            .status();

        if matches!(tar_res, Ok(s) if s.success()) {
            return Ok(());
        }

        // Fallback: PowerShell Expand-Archive
        let ps_script = format!(
            "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
            archive_str.replace('\'', "''"),
            extract_str.replace('\'', "''")
        );
        #[allow(unused_mut)]
        let mut ps_cmd = std::process::Command::new("powershell");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            ps_cmd.creation_flags(0x08000000);
        }
        let ps_res = ps_cmd
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .status()
            .map_err(|e| format!("Extraction failed: {e}"))?;

        if !ps_res.success() {
            return Err("PowerShell Expand-Archive failed to extract update package.".to_string());
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let status = if archive_str.ends_with(".tar.gz") || archive_str.ends_with(".tgz") {
            std::process::Command::new("tar")
                .args(["-xzf", &archive_str, "-C", &extract_str])
                .status()
        } else if archive_str.ends_with(".zip") {
            std::process::Command::new("unzip")
                .args(["-oq", &archive_str, "-d", &extract_str])
                .status()
        } else {
            return Err("Unsupported archive extension for Linux update.".to_string());
        };

        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("Archive extraction exited with code {:?}", s.code())),
            Err(e) => Err(format!("Failed to invoke extraction command: {e}")),
        }
    }
}

fn find_file_recursive(dir: &Path, file_name: &str) -> Option<PathBuf> {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.eq_ignore_ascii_case(file_name) {
                        return Some(path);
                    }
                }
            } else if path.is_dir() {
                if let Some(found) = find_file_recursive(&path, file_name) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn copy_auxiliary_assets(extract_dir: &Path, staged_binary: &Path) {
    let target_dir = match staged_binary.parent() {
        Some(d) => d,
        None => return,
    };

    let files_to_sync = [
        "xray",
        "xray.exe",
        "wintun.dll",
        "geoip.dat",
        "geosite.dat",
    ];

    for file_name in files_to_sync {
        if let Some(src) = find_file_recursive(extract_dir, file_name) {
            let dest = target_dir.join(file_name);
            if src != dest {
                let _ = std::fs::copy(&src, &dest);
            }
        }
    }
}

/// Relaunches the target executable with administrator privileges
pub fn relaunch_as_admin(exe_path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("powershell");
        cmd.creation_flags(0x08000000);
        let path_str = exe_path.to_string_lossy();
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Start-Process -FilePath '{}' -Verb RunAs", path_str),
        ]);
        cmd.spawn()
            .map_err(|e| format!("Failed to spawn elevated process: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut cmd = std::process::Command::new(exe_path);
        cmd.spawn()
            .map_err(|e| format!("Failed to spawn process: {e}"))?;
        Ok(())
    }
}

/// Checks whether the target directory allows direct file creation/modification by current process
pub fn is_path_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".netray_write_probe_{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(probe);
            true
        }
        Err(_) => false,
    }
}

/// Replaces the current running application executable with the staged binary and relaunches the app.
pub fn apply_update_and_restart(
    staged_binary: &Path,
    pending_notes: Option<&crate::storage::PendingReleaseNotes>,
) -> Result<(), String> {
    if let Some(notes) = pending_notes {
        let _ = crate::storage::save_pending_release_notes(notes);
    }

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Cannot determine current executable path: {e}"))?;

    let current_dir = current_exe
        .parent()
        .ok_or("Current executable has no parent directory")?;

    #[cfg(target_os = "windows")]
    {
        // On Windows NTFS, a running .exe cannot be overwritten in-place,
        // but it CAN be renamed!
        let old_exe = current_exe.with_extension("old");
        let _ = std::fs::remove_file(&old_exe);

        std::fs::rename(&current_exe, &old_exe)
            .map_err(|e| format!("Failed to rotate running executable to .old: {e}"))?;

        if let Err(e) = std::fs::copy(staged_binary, &current_exe) {
            // Rollback on failure
            let _ = std::fs::rename(&old_exe, &current_exe);
            return Err(format!("Failed to install new executable: {e}"));
        }

        // Copy auxiliary files (xray.exe, wintun.dll, dat files) if present
        if let Some(staged_dir) = staged_binary.parent() {
            for name in &["xray.exe", "wintun.dll", "geoip.dat", "geosite.dat"] {
                let src = staged_dir.join(name);
                if src.exists() {
                    let _ = std::fs::copy(&src, current_dir.join(name));
                }
            }
        }

        // Relaunch the updated executable with administrator elevation
        relaunch_as_admin(&current_exe)
            .map_err(|e| format!("Failed to relaunch updated Netray as administrator: {e}"))?;

        std::process::exit(0);
    }

    #[cfg(not(target_os = "windows"))]
    {
        if is_linux_package(staged_binary) {
            let app_pid = std::process::id();
            let helper_script = staged_binary.parent().ok_or("Missing staging directory")?.join(format!("netray_upgrade_{app_pid}.sh"));
            let root_install_script = staged_binary.parent().ok_or("Missing staging directory")?.join(format!("netray_root_{app_pid}.sh"));
            std::fs::write(&root_install_script, generate_package_install_script(staged_binary))
                .map_err(|e| format!("Failed to prepare package install script: {e}"))?;
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&root_install_script, std::fs::Permissions::from_mode(0o755));
            std::fs::write(&helper_script, generate_user_upgrade_helper(app_pid, &root_install_script, &current_exe))
                .map_err(|e| format!("Failed to write update helper script: {e}"))?;
            let _ = std::fs::set_permissions(&helper_script, std::fs::Permissions::from_mode(0o755));
            std::process::Command::new("/bin/sh").arg(&helper_script).spawn()
                .map_err(|e| format!("Failed to launch package upgrade helper: {e}"))?;
            std::process::exit(0);
        }

        let can_write_directly = is_path_writable(current_dir);

        if can_write_directly {
            // User has direct write permissions (e.g. portable build in home folder)
            let new_dest = current_exe.with_extension("new");
            std::fs::copy(staged_binary, &new_dest)
                .map_err(|e| format!("Failed to copy new binary: {e}"))?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&new_dest, std::fs::Permissions::from_mode(0o755));
            }

            std::fs::rename(&new_dest, &current_exe)
                .map_err(|e| format!("Failed to replace running executable: {e}"))?;

            if let Some(staged_dir) = staged_binary.parent() {
                for name in &["xray", "geoip.dat", "geosite.dat"] {
                    let src = staged_dir.join(name);
                    if src.exists() {
                        let dest = current_dir.join(name);
                        let _ = std::fs::copy(&src, &dest);
                        #[cfg(unix)]
                        if name == &"xray" {
                            use std::os::unix::fs::PermissionsExt;
                            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
                        }
                    }
                }
            }

            std::process::Command::new(&current_exe)
                .spawn()
                .map_err(|e| format!("Failed to relaunch updated Netray: {e}"))?;

            std::process::exit(0);
        } else {
            // System-level installation (/usr/bin/netray or root directory).
            // Elevate via Polkit (pkexec) or sudo, and relaunch after old process exits.
            let app_pid = std::process::id();
            let staged_dir = staged_binary
                .parent()
                .ok_or("Staged binary has no parent directory")?;

            let helper_script = staged_binary.parent().ok_or("Missing staging directory")?.join(format!("netray_upgrade_{}.sh", app_pid));
            let root_install_script = staged_binary.parent().ok_or("Missing staging directory")?.join(format!("netray_root_{}.sh", app_pid));

            let root_script_content = generate_root_install_script(
                staged_binary,
                &current_exe,
                staged_dir,
                current_dir,
            );

            std::fs::write(&root_install_script, &root_script_content)
                .map_err(|e| format!("Failed to prepare root install script: {e}"))?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&root_install_script, std::fs::Permissions::from_mode(0o755));
            }

            let helper_script_content = generate_user_upgrade_helper(
                app_pid,
                &root_install_script,
                &current_exe,
            );

            std::fs::write(&helper_script, &helper_script_content)
                .map_err(|e| format!("Failed to write update helper script: {e}"))?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&helper_script, std::fs::Permissions::from_mode(0o755));
            }

            std::process::Command::new("/bin/sh")
                .arg(&helper_script)
                .spawn()
                .map_err(|e| format!("Failed to launch upgrade helper: {e}"))?;

            std::process::exit(0);
        }
    }
}

fn linux_package_target() -> &'static str {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let values: Vec<String> = release.lines()
        .filter_map(|line| line.split_once('=').map(|(key, value)| {
            if key == "ID" || key == "ID_LIKE" { Some(value.trim_matches('"').to_ascii_lowercase()) } else { None }
        }).flatten())
        .collect();
    if values.iter().any(|id| id == "fedora" || id == "rhel" || id == "centos" || id.split_whitespace().any(|like| like == "fedora" || like == "rhel")) { "linux-fedora" }
    else if values.iter().any(|id| id == "arch" || id.split_whitespace().any(|like| like == "arch")) { "linux-arch" }
    else if values.iter().any(|id| id == "debian" || id == "ubuntu" || id.split_whitespace().any(|like| like == "debian" || like == "ubuntu")) { "linux-debian" }
    else { "linux" }
}

fn is_linux_package(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
    name.ends_with(".rpm") || name.ends_with(".deb") || name.ends_with(".pkg.tar.zst")
}

fn generate_package_install_script(package: &Path) -> String {
    let package = package.to_string_lossy().replace('\'', "'\\''");
    let install = if package.ends_with(".rpm") { format!("dnf install -y '{package}'") }
        else if package.ends_with(".deb") { format!("apt-get install -y '{package}'") }
        else { format!("pacman -U --noconfirm '{package}'") };
    format!("#!/bin/sh\nset -e\n{install}\n")
}

/// Generates the root script that executes with elevated privileges to copy binaries.
pub fn generate_root_install_script(
    staged_binary: &Path,
    target_exe: &Path,
    staged_dir: &Path,
    target_dir: &Path,
) -> String {
    format!(
        r#"#!/bin/sh
set -e
cp -f "{staged_binary}" "{target_exe}"
chmod 755 "{target_exe}"
if [ -f "{staged_dir}/xray" ] && [ -d "{target_dir}" ]; then
    cp -f "{staged_dir}/xray" "{target_dir}/xray" 2>/dev/null || true
    chmod 755 "{target_dir}/xray" 2>/dev/null || true
fi
if [ -f "{staged_dir}/geoip.dat" ] && [ -d "{target_dir}" ]; then
    cp -f "{staged_dir}/geoip.dat" "{target_dir}/geoip.dat" 2>/dev/null || true
fi
if [ -f "{staged_dir}/geosite.dat" ] && [ -d "{target_dir}" ]; then
    cp -f "{staged_dir}/geosite.dat" "{target_dir}/geosite.dat" 2>/dev/null || true
fi
exit 0
"#,
        staged_binary = staged_binary.to_string_lossy(),
        target_exe = target_exe.to_string_lossy(),
        staged_dir = staged_dir.to_string_lossy(),
        target_dir = target_dir.to_string_lossy(),
    )
}

/// Generates the user helper script that waits for Netray to exit, elevates via pkexec/sudo, and relaunches.
pub fn generate_user_upgrade_helper(
    app_pid: u32,
    root_script: &Path,
    target_exe: &Path,
) -> String {
    format!(
        r#"#!/bin/sh
PID="{app_pid}"
ROOT_SCRIPT="{root_script}"
TARGET_EXE="{target_exe}"

# Wait for running Netray instance to exit
while kill -0 "$PID" 2>/dev/null; do
    sleep 0.15
done

# Elevate using Polkit graphical prompt or sudo; never relaunch after a failed install.
if command -v pkexec >/dev/null 2>&1; then
    pkexec /bin/sh "$ROOT_SCRIPT" || exit 1
elif command -v sudo >/dev/null 2>&1; then
    sudo /bin/sh "$ROOT_SCRIPT" || exit 1
else
    exit 1
fi

rm -f "$ROOT_SCRIPT"

# Relaunch Netray as the desktop user
sleep 0.4
nohup "$TARGET_EXE" >/dev/null 2>&1 &
rm -f "$0"
exit 0
"#,
        app_pid = app_pid,
        root_script = root_script.to_string_lossy(),
        target_exe = target_exe.to_string_lossy(),
    )
}

/// Cleanup any stale .old binary left behind from a previous Windows upgrade.
pub fn cleanup_stale_update_files() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("old");
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_parsing() {
        assert_eq!(parse_version("0.1.26"), Some((0, 1, 26)));
        assert_eq!(parse_version("v0.1.26"), Some((0, 1, 26)));
        assert_eq!(parse_version("V1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.1.26-alpha"), Some((0, 1, 26)));
        assert_eq!(parse_version("invalid"), None);
    }

    #[test]
    fn test_version_comparison() {
        assert!(is_newer_version("0.1.26", "0.1.0"));
        assert!(is_newer_version("v0.1.26", "v0.1.25"));
        assert!(is_newer_version("1.0.0", "0.9.99"));
        assert!(!is_newer_version("0.1.26", "0.1.26"));
        assert!(!is_newer_version("v0.1.25", "v0.1.26"));
        assert!(!is_newer_version("0.1.0", "0.1.26"));
    }

    #[test]
    fn test_parse_github_release_json_windows() {
        let sample = r#"{
            "tag_name": "v0.1.26",
            "name": "Netray v0.1.26",
            "body": "Automated Netray release.",
            "published_at": "2026-10-31T14:00:36Z",
            "assets": [
                {
                    "name": "netray-windows-0.1.26.zip",
                    "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "browser_download_url": "https://github.com/venujatech-byte/Netray/releases/download/v0.1.26/netray-windows-0.1.26.zip"
                },
                {
                    "name": "netray-linux-linux-64-0.1.26.tar.gz",
                    "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "browser_download_url": "https://github.com/venujatech-byte/Netray/releases/download/v0.1.26/netray-linux-linux-64-0.1.26.tar.gz"
                }
            ]
        }"#;

        let rel = parse_github_release_json(sample, "windows").expect("Should parse windows asset");
        assert_eq!(rel.version, "0.1.26");
        assert_eq!(rel.tag_name, "v0.1.26");
        assert_eq!(rel.asset_name, "netray-windows-0.1.26.zip");
        assert!(rel.download_url.contains("netray-windows-0.1.26.zip"));
    }

    #[test]
    fn test_parse_github_release_json_linux() {
        let sample = r#"{
            "tag_name": "v0.1.26",
            "name": "Netray v0.1.26",
            "body": "Automated Netray release.",
            "published_at": "2026-10-31T14:00:36Z",
            "assets": [
                {
                    "name": "netray-windows-0.1.26.zip",
                    "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "browser_download_url": "https://github.com/venujatech-byte/Netray/releases/download/v0.1.26/netray-windows-0.1.26.zip"
                },
                {
                    "name": "netray-linux-linux-64-0.1.26.tar.gz",
                    "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "browser_download_url": "https://github.com/venujatech-byte/Netray/releases/download/v0.1.26/netray-linux-linux-64-0.1.26.tar.gz"
                }
            ]
        }"#;

        let rel = parse_github_release_json(sample, "linux").expect("Should parse linux asset");
        assert_eq!(rel.version, "0.1.26");
        assert_eq!(rel.tag_name, "v0.1.26");
        assert_eq!(rel.asset_name, "netray-linux-linux-64-0.1.26.tar.gz");
        assert!(rel.download_url.contains("netray-linux-linux-64-0.1.26.tar.gz"));
    }

    #[test]
    fn linux_updates_choose_the_matching_package_and_other_distros_use_portable() {
        let assets = serde_json::json!([
            {"name":"netray-1.0.18-1.x86_64.rpm","browser_download_url":"rpm"},
            {"name":"netray-1.0.18-1-x86_64.pkg.tar.zst","browser_download_url":"arch"},
            {"name":"netray-1.0.18-1.amd64.deb","browser_download_url":"deb"},
            {"name":"netray-linux-linux-64-1.0.18.tar.gz","browser_download_url":"portable"}
        ]);
        let assets = assets.as_array().unwrap();
        assert_eq!(find_matching_asset(assets, "linux-fedora").unwrap().1, "rpm");
        assert_eq!(find_matching_asset(assets, "linux-arch").unwrap().1, "arch");
        assert_eq!(find_matching_asset(assets, "linux-debian").unwrap().1, "deb");
        assert_eq!(find_matching_asset(assets, "linux").unwrap().1, "portable");
    }

    #[test]
    fn test_generate_privileged_install_and_helper_scripts() {
        let staged = Path::new("/tmp/netray_update/staged/netray");
        let target = Path::new("/usr/bin/netray");
        let staged_dir = Path::new("/tmp/netray_update/staged");
        let target_dir = Path::new("/usr/bin");

        let root_script = generate_root_install_script(staged, target, staged_dir, target_dir);
        assert!(root_script.contains("cp -f \"/tmp/netray_update/staged/netray\" \"/usr/bin/netray\""));
        assert!(root_script.contains("chmod 755 \"/usr/bin/netray\""));
        assert!(root_script.contains("geosite.dat"));

        let root_script_path = Path::new("/tmp/netray_root_1234.sh");
        let helper = generate_user_upgrade_helper(1234, root_script_path, target);
        assert!(helper.contains("PID=\"1234\""));
        assert!(helper.contains("ROOT_SCRIPT=\"/tmp/netray_root_1234.sh\""));
        assert!(helper.contains("kill -0 \"$PID\""));
        assert!(helper.contains("pkexec /bin/sh \"$ROOT_SCRIPT\""));
        assert!(helper.contains("nohup \"$TARGET_EXE\""));
    }

    #[test]
    fn test_is_path_writable_detects_permissions() {
        let temp_dir = std::env::temp_dir();
        assert!(is_path_writable(&temp_dir));

        let non_writable = Path::new("/root");
        assert!(!is_path_writable(non_writable));
    }
}

