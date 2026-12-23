//! Publisher manifest protocol (v2). Backward-compatible in spirit with the
//! original EC tool but fixes its string-bool and string-version problems.
//!
//! Remote layout (one prefix per app):
//!   update.json      -> hot update, release.iec
//!   update_app.json  -> full update, release.apk
//!   updateLog.txt    -> newest-first plain text changelog

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use md5::{Digest as _, Md5};

pub const SCHEMA_VERSION: u32 = 2;
pub const HOT_MANIFEST: &str = "update.json";
pub const APP_MANIFEST: &str = "update_app.json";
pub const CHANGELOG_FILE: &str = "updateLog.txt";
pub const HOT_PACKAGE: &str = "release.iec";
pub const APP_PACKAGE: &str = "release.apk";

/// The manifest consumed by the EC client. Field set matches the real
/// client protocol exactly — extra fields are not emitted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub download_url: String,
    pub version: String,
    pub dialog: bool,
    pub msg: String,
    pub force: bool,
    pub md5: String,
    pub download_timeout: u64,
}

impl Manifest {
    pub fn new(
        version: &str,
        download_url: &str,
        md5: String,
        dialog: bool,
        force: bool,
        msg: &str,
        download_timeout: u64,
    ) -> Self {
        Self {
            download_url: download_url.to_string(),
            version: version.to_string(),
            dialog,
            msg: msg.to_string(),
            force,
            md5,
            download_timeout,
        }
    }

    pub fn to_json(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?.into())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).with_context(|| "invalid manifest JSON")
    }
}

/// MD5 computed in a single streaming pass, so large iec/apk files are
/// never fully buffered in memory. Returns (size, md5_hex).
pub fn file_hashes(path: &std::path::Path) -> Result<(u64, String)> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut md5 = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 { break; }
        md5.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex::encode(md5.finalize())))
}

/// The client uses plain integer versions ("2" -> "3"). Parse the digits
/// and add one; anything non-numeric is treated as 0.
pub fn increment_version(version: &str) -> String {
    let trimmed = version.trim();
    let n: u64 = trimmed.parse().unwrap_or(0);
    (n + 1).to_string()
}

/// Prepend a new entry to the changelog, newest first.
pub fn append_changelog(old: &str, version: &str, msg: &str) -> String {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let entry = format!("{}     [{}]\r\n{}\r\n", stamp, version, msg);
    if old.trim().is_empty() {
        entry
    } else {
        format!("{}{}", entry, old.trim_start_matches("\r\n"))
    }
}

/// Read the previous version from an existing manifest; tolerate missing or
/// malformed remote files by falling back to the caller's default.
pub fn previous_version(bytes: Option<&[u8]>, default: &str) -> String {
    match bytes {
        Some(b) => Manifest::from_bytes(b)
            .map(|m| m.version)
            .unwrap_or_else(|_| default.to_string()),
        None => default.to_string(),
    }
}

/// Ensure a version string is strictly greater than the remote one.
pub fn ensure_new_version(candidate: &str, remote: &str) -> Result<String> {
    if compare_versions(candidate, remote) == std::cmp::Ordering::Greater {
        return Ok(candidate.to_string());
    }
    bail!("version {} must be greater than remote version {}", candidate, remote)
}

/// Plain integer version comparison, matching the client protocol.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let na: u64 = a.trim().parse().unwrap_or(0);
    let nb: u64 = b.trim().parse().unwrap_or(0);
    na.cmp(&nb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_increment_is_plain_integer() {
        assert_eq!(increment_version("1"), "2");
        assert_eq!(increment_version("2"), "3");
        assert_eq!(increment_version("9"), "10");
        assert_eq!(increment_version(""), "1");
        assert_eq!(increment_version("x"), "1");
    }

    #[test]
    fn version_compare_is_integer() {
        assert_eq!(compare_versions("10", "9"), std::cmp::Ordering::Greater);
        assert_eq!(compare_versions("2", "2"), std::cmp::Ordering::Equal);
        let _ = ensure_new_version("3", "2").unwrap();
        assert!(ensure_new_version("2", "3").is_err());
    }
}

#[cfg(test)]
mod sample_check {
    use super::*;
    #[test]
    fn sample_manifest_matches_client_fields() {
        let m = Manifest::new(
            "2",
            "https://mygameupdate.oss-rg-china-mainland.aliyuncs.com/release.iec",
            "e633266f68626819f3f5f60f21bb1569".into(),
            true,
            false,
            "修复部分问题",
            600,
        );
        let json = String::from_utf8(m.to_json().unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(|s| s.as_str()).collect();
        keys.sort();
        assert_eq!(keys, vec![
            "dialog", "download_timeout", "download_url", "force", "md5", "msg", "version"
        ]);
        println!("SAMPLE:/n{}", json);
    }
}
