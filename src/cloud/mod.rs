//! Unified object-storage backend over Aliyun OSS and Tencent COS.
//! Signing is implemented directly with HMAC-SHA1; no vendor SDK dependency.

pub mod cos;
pub mod oss;

use crate::config::{Config, Provider};
use anyhow::{Result, bail};
use async_trait::async_trait;
use std::sync::LazyLock;

/// GPUI's background executor has no Tokio reactor; every reqwest call must
/// run inside this runtime (via `runtime().spawn(...)`).
static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("create tokio runtime")
});

pub fn runtime() -> &'static tokio::runtime::Runtime {
    &RUNTIME
}

/// One object reported by the remote bucket listing.
#[derive(Debug, Clone)]
pub struct RemoteObject {
    pub key: String,
    pub size: u64,
    pub last_modified: String,
}

/// Operations the publisher needs. No SDK-specific types leak through.
#[async_trait]
pub trait CloudStorage: Send + Sync {
    /// List objects under `prefix` (also used for real connectivity checks).
    async fn list_objects(&self, prefix: &str) -> Result<Vec<RemoteObject>>;

    /// Upload bytes under an object key.
    async fn put_object(&self, key: &str, body: Vec<u8>, content_type: &str) -> Result<()>;

    /// Read an object. Must return the exact key passed in.
    async fn get_object(&self, key: &str) -> Result<Vec<u8>>;
}

/// Build a backend from config.
pub fn from_config(cfg: &Config) -> Result<Box<dyn CloudStorage>> {
    if !cfg.is_ready() {
        bail!("OSS not configured: fill region, bucket and keys in Settings");
    }
    match cfg.provider {
        Provider::Aliyun => Ok(Box::new(oss::AliyunOss::new(cfg)?)),
        Provider::Tencent => Ok(Box::new(cos::TencentCos::new(cfg)?)),
    }
}
