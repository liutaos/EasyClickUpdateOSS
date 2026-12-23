//! Aliyun OSS V1 signing (HMAC-SHA1) over plain reqwest.

use crate::cloud::{CloudStorage, RemoteObject};
use crate::config::Config;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use hmac::digest::KeyInit;
use md5::{Digest as _, Md5};
use reqwest::{Client, Method, Response};
use sha1::Sha1;

type HmacSha1 = Hmac<Sha1>;

pub struct AliyunOss {
    cfg: Config,
    client: Client,
    endpoint: String,
}

impl AliyunOss {
    pub fn new(cfg: &Config) -> Result<Self> {
        let endpoint = if cfg.custom_domain.trim().is_empty() {
            format!("https://{}.{}.aliyuncs.com", cfg.bucket, cfg.region)
        } else {
            cfg.custom_domain.trim_end_matches('/').to_string()
        };
        Ok(Self {
            cfg: cfg.clone(),
            client: Client::new(),
            endpoint,
        })
    }

    /// V1 Authorization header. CanonicalizedResource includes OSS subresources
    /// only; ordinary query params (prefix/marker/max-keys) are intentionally
    /// excluded, matching the official spec.
    fn authorization(&self, method: &str, key: &str, date: &str, md5_b64: &str, content_type: &str) -> String {
        let resource = format!("/{}/{}", self.cfg.bucket, key);
        let _ = &resource;
        let string_to_sign = format!(
            "{}\n{}\n{}\n{}\n{}",
            method, md5_b64, content_type, date, resource
        );
        let mut mac = HmacSha1::new_from_slice(self.cfg.access_key_secret.as_bytes())
            .expect("HMAC accepts any key length");
        mac.update(string_to_sign.as_bytes());
        let sig = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        format!("OSS {}:{}", self.cfg.access_key_id, sig)
    }

    fn now_gmt() -> String {
        Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string()
    }

    async fn send(
        &self,
        method: Method,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<Response> {
        let date = Self::now_gmt();
        let md5_b64 = if body.is_empty() {
            String::new()
        } else {
            let digest = Md5::digest(&body);
            base64::engine::general_purpose::STANDARD.encode(digest)
        };
        let verb = method.as_str().to_string();
        let auth = self.authorization(&verb, key, &date, &md5_b64, content_type);

        let url = format!("{}/{}", self.endpoint, key.trim_start_matches('/'));
        let mut req = self.client.request(method, &url);
        req = req
            .header("Date", &date)
            .header("Authorization", &auth)
            .header("Content-Type", content_type);
        if !md5_b64.is_empty() {
            req = req.header("Content-MD5", &md5_b64);
        }
        req.body(body)
            .send()
            .await
            .with_context(|| format!("OSS request failed: {} {}", verb, url))
    }

}

#[async_trait]
impl CloudStorage for AliyunOss {
    /// List objects under prefix via OSS ListObjects (V1: query params
    /// are not part of CanonicalizedResource, so sign the bucket root).
    async fn list_objects(&self, prefix: &str) -> Result<Vec<RemoteObject>> {
        let date = Self::now_gmt();
        let resource = format!("/{}/", self.cfg.bucket);
        let string_to_sign = format!("GET\n\n\n{}\n{}", date, resource);
        let mut mac = HmacSha1::new_from_slice(self.cfg.access_key_secret.as_bytes())
            .expect("HMAC accepts any key length");
        mac.update(string_to_sign.as_bytes());
        let sig = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        let auth = format!("OSS {}:{}", self.cfg.access_key_id, sig);

        let url = format!("{}/", self.endpoint);
        let mut all = Vec::new();
        let mut marker = String::new();
        loop {
            let resp = self
                .client
                .get(&url)
                .query(&[
                    ("prefix", prefix),
                    ("max-keys", "1000"),
                    ("marker", marker.as_str()),
                ])
                .header("Date", &date)
                .header("Authorization", &auth)
                .send()
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                anyhow::bail!("OSS list failed ({}): {}", status, text);
            }
            let listed: quick_xml_de::OssList = quick_xml_de::from_str(&text)
                .with_context(|| "failed to parse OSS ListObjects response")?;
            let count = listed.contents.len();
            for item in listed.contents {
                all.push(RemoteObject {
                    key: item.key,
                    size: item.size,
                    last_modified: item.last_modified,
                });
            }
            if listed.is_truncated != "true" || count == 0 {
                break;
            }
            marker = listed.next_marker.unwrap_or_default();
            if marker.is_empty() {
                break;
            }
        }
        Ok(all)
    }

    async fn put_object(&self, key: &str, body: Vec<u8>, content_type: &str) -> Result<()> {
        let resp = self
            .send(Method::PUT, key, body, content_type)
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("OSS put {} failed ({}): {}", key, status, text);
        }
        Ok(())
    }

    async fn get_object(&self, key: &str) -> Result<Vec<u8>> {
        // FIX: original tool hardcoded 'test/update.json' here and ignored key.
        let resp = self.send(Method::GET, key, Vec::new(), "").await?;
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            bail!("OSS get {} failed ({}): {}", key, status, String::from_utf8_lossy(&bytes));
        }
        Ok(bytes)
    }
}

// Minimal XML structs for ListObjects. Avoids a full XML dependency.
mod quick_xml_de {
    use anyhow::Result;

    #[derive(Debug, Default)]
    pub struct OssList {
        pub contents: Vec<OssObject>,
        pub is_truncated: String,
        pub next_marker: Option<String>,
    }

    #[derive(Debug, Default)]
    pub struct OssObject {
        pub key: String,
        pub size: u64,
        pub last_modified: String,
    }

    /// Tiny tag-scanner sufficient for the flat ListObjects XML shape.
    pub fn from_str(xml: &str) -> Result<OssList> {
        let mut out = OssList::default();
        let mut rest = xml;
        while let Some(pos) = rest.find("<Contents>") {
            rest = &rest[pos + "<Contents>".len()..];
            let end = rest
                .find("</Contents>")
                .ok_or_else(|| anyhow::anyhow!("unclosed <Contents>"))?;
            let block = &rest[..end];
            rest = &rest[end + "</Contents>".len()..];
            let key = tag_value(block, "Key").unwrap_or_default();
            let size = tag_value(block, "Size")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let last_modified = tag_value(block, "LastModified").unwrap_or_default();
            out.contents.push(OssObject { key, size, last_modified });
        }
        out.is_truncated = find_tag(xml, "IsTruncated").unwrap_or_default();
        out.next_marker = find_tag(xml, "NextMarker");
        Ok(out)
    }

    fn find_tag(xml: &str, name: &str) -> Option<String> {
        let open = format!("<{}>", name);
        let close = format!("</{}>", name);
        let s = xml.find(&open)? + open.len();
        let e = xml[s..].find(&close)? + s;
        Some(xml[s..e].to_string())
    }

    fn tag_value(block: &str, name: &str) -> Option<String> {
        find_tag(block, name)
    }
}
