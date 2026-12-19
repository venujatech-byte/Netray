use sha2::{Digest, Sha256};
use std::path::Path;

pub fn github_digest(
    assets: &[serde_json::Value],
    name: &str,
    url: &str,
) -> Result<String, String> {
    let digest = assets
        .iter()
        .find(|a| a["name"] == name && a["browser_download_url"] == url)
        .and_then(|a| a["digest"].as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or("Release asset has no SHA-256 digest")?;
    validate_digest(digest)?;
    Ok(digest.to_owned())
}

pub fn validate_digest(hash: &str) -> Result<(), String> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid release SHA-256 digest".into());
    }
    Ok(())
}

pub fn staging_dir(name: &str, url: &str) -> Result<tempfile::TempDir, String> {
    if !url.starts_with("https://github.com/venujatech-byte/Netray/releases/download/")
        || !url.ends_with(&format!("/{name}"))
        || name.is_empty()
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        return Err("Invalid release asset name or source".into());
    }
    tempfile::Builder::new()
        .prefix("netray_update_")
        .tempdir()
        .map_err(|e| e.to_string())
}

/// Computes the SHA-256 hex digest of a local file
pub fn compute_file_sha256(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Cannot open file for checksum calculation: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|e| format!("Failed reading file for checksum: {e}"))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verifies that the file at `path` matches `expected_hex`.
/// If the checksum does not match, the file is deleted immediately to prevent running tampered payload.
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let actual_hash = compute_file_sha256(path)?;
    if !actual_hash.eq_ignore_ascii_case(expected_hex.trim()) {
        let _ = std::fs::remove_file(path);
        return Err(format!(
            "Integrity check failed: SHA-256 checksum mismatch!\nExpected: {}\nActual:   {}",
            expected_hex.trim(),
            actual_hash
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_selected_asset_digest_and_reject_tampering() {
        let mut assets = [serde_json::json!({"name":"a","browser_download_url":"url"})];
        assert!(github_digest(&assets, "a", "url").is_err());
        assets[0]["digest"] = serde_json::json!("sha256:bad");
        assert!(github_digest(&assets, "a", "url").is_err());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        std::fs::write(&file, b"original").unwrap();
        let hash = compute_file_sha256(&file).unwrap();
        assets[0]["digest"] = serde_json::json!(format!("sha256:{hash}"));
        assert_eq!(github_digest(&assets, "a", "url").unwrap(), hash);
        assert!(github_digest(&assets, "other", "url").is_err());
        std::fs::write(&file, b"changed").unwrap();
        assert!(verify_file_sha256(&file, &hash).is_err());
        assert!(!file.exists());
        assert!(staging_dir(
            "../x",
            "https://github.com/venujatech-byte/Netray/releases/download/v1/../x"
        )
        .is_err());
    }
}

fn version(raw: &str) -> Option<semver::Version> {
    let raw = raw.trim();
    semver::Version::parse(raw.strip_prefix(['v', 'V']).unwrap_or(raw)).ok()
}

#[allow(dead_code)]
pub fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    version(raw).map(|v| (v.major, v.minor, v.patch))
}

pub fn is_newer_version(remote: &str, local: &str) -> bool {
    matches!((version(remote), version(local)), (Some(r), Some(l)) if r.cmp_precedence(&l).is_gt())
}

#[test]
fn version_precedence() {
    assert!(is_newer_version("v1.0.0", "1.0.0-rc.1"));
    assert!(is_newer_version("1.0.0-rc.10", "1.0.0-rc.2"));
    assert!(!is_newer_version("1.0.0+build", "1.0.0"));
    assert!(!is_newer_version("2.0.0.1", "1.0.0"));
}
