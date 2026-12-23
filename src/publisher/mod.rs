//! Publish operations built on the CloudStorage seam + manifest protocol.
//! Every operation is a free async function so GUI state stays thin.

use crate::cloud::CloudStorage;
use crate::config::Config;
use crate::manifest::*;
use crate::store::AppEntry;
use anyhow::{Context, Result, bail};
use std::path::Path;

pub enum PublishKind {
    Hot,
    Full,
}

impl PublishKind {
    pub fn manifest_name(&self) -> &'static str {
        match self {
            PublishKind::Hot => HOT_MANIFEST,
            PublishKind::Full => crate::manifest::APP_MANIFEST,
        }
    }
    pub fn package_name(&self) -> &'static str {
        match self {
            PublishKind::Hot => HOT_PACKAGE,
            PublishKind::Full => APP_PACKAGE,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            PublishKind::Hot => "hot",
            PublishKind::Full => "full",
        }
    }
}

pub struct PublishParams<'a> {
    pub kind: PublishKind,
    pub app: &'a AppEntry,
    pub version: &'a str,
    pub dialog: bool,
    pub force: bool,
    pub msg: &'a str,
    pub download_timeout: u64,
}

/// Build an object key. Empty prefix means single-app mode: files live at
/// the bucket root (matching the real client sample URL).
fn key(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{}/{}", prefix, name)
    }
}

/// Publish one package. Reads old manifest for version+changelog, computes
/// hashes from the exact local file that gets uploaded (fixes original bug),
/// then uploads manifest, changelog and package.
pub async fn publish(
    storage: &dyn CloudStorage,
    cfg: &Config,
    params: PublishParams<'_>,
) -> Result<Manifest> {
    let local_path = match params.kind {
        PublishKind::Hot => &params.app.hot_path,
        PublishKind::Full => &params.app.force_path,
    };
    let local = Path::new(local_path);
    if !local.is_file() {
        bail!("package file not found: {}", local_path);
    }

    let prefix = params.app.remote_prefix.trim_matches('/');

    let manifest_key = key(prefix, params.kind.manifest_name());
    let package_key = key(prefix, params.kind.package_name());
    let changelog_key = key(prefix, CHANGELOG_FILE);

    // Existing manifest: read to derive next version (404 -> default).
    let old_bytes = match storage.get_object(&manifest_key).await {
        Ok(b) => Some(b),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("404") || msg.contains("NoSuchKey") || msg.contains("NoSuchObject") {
                None
            } else {
                return Err(e).with_context(|| format!("read old {}", manifest_key));
            }
        }
    };
    let remote_version = previous_version(old_bytes.as_deref(), "1.0.0");

    // Hash from the SAME file we upload.
    let (_size, md5) = file_hashes(local)?;
    let download_url = format!(
        "{}/{}",
        cfg.host().trim_end_matches('/'),
        package_key.trim_start_matches('/')
    );
    let manifest = Manifest::new(
        params.version,
        &download_url,
        md5,
        params.dialog,
        params.force,
        params.msg,
        params.download_timeout,
    );

    // Changelog (hot only carries a log in original tool; keep for both).
    let old_log = match storage.get_object(&changelog_key).await {
        Ok(b) => String::from_utf8_lossy(&b).to_string(),
        Err(_) => String::new(),
    };
    let new_log = append_changelog(&old_log, params.version, params.msg);

    // Upload order: package first, then manifest. A failed package upload
    // never leaves a manifest pointing at a missing file.
    let bytes = std::fs::read(local)?;
    storage
        .put_object(&package_key, bytes, "application/octet-stream")
        .await?;
    storage
        .put_object(&changelog_key, new_log.into_bytes(), "text/plain; charset=utf-8")
        .await?;
    storage
        .put_object(&manifest_key, manifest.to_json()?, "application/json; charset=utf-8")
        .await?;

    let _ = remote_version; // surfaced in GUI as "previous" hint; kept for callers
    Ok(manifest)
}
