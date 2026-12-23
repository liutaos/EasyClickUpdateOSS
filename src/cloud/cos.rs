//! Tencent COS XML API signature (q-sign-algorithm=sha1) over reqwest.

use crate::cloud::{CloudStorage, RemoteObject};
use crate::config::Config;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::Utc;
use hmac::{Hmac, Mac};
use hmac::digest::KeyInit;
use reqwest::{Client, Method};
use sha1::Sha1;
use sha1::digest::Digest as _;

type HmacSha1 = Hmac<Sha1>;

pub struct TencentCos {
    cfg: Config,
    client: Client,
    endpoint: String,
}

impl TencentCos {
    pub fn new(cfg: &Config) -> Result<Self> {
        let endpoint = if cfg.custom_domain.trim().is_empty() {
            format!("https://{}.cos.{}.myqcloud.com", cfg.bucket, cfg.region)
        } else {
            cfg.custom_domain.trim_end_matches('/').to_string()
        };
        Ok(Self {
            cfg: cfg.clone(),
            client: Client::new(),
            endpoint,
        })
    }

    fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut mac = HmacSha1::new_from_slice(key).expect("HMAC accepts any key length");
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }

    /// COS Signature v5. `headers` / `params` must be lowercased, url-encoded
    /// key=value pairs sorted by key. We only sign `host` — reqwest adds it —
    /// and whatever query params the request actually carries.
    fn authorization(&self, method: &str, key: &str, params: &[(&str, &str)]) -> (String, String) {
        let now = Utc::now().timestamp();
        let key_time = format!("{};{}", now - 60, now + 600);

        let sign_key = Self::hmac(self.cfg.access_key_secret.as_bytes(), key_time.as_bytes());
        let hex_sign_key = hex::encode(sign_key);

        let uri = format!("/{}", key.trim_start_matches('/'));
        let param_str = format_param_list(params);
        let header_str = String::new(); // host-only signing, added by reqwest
        let http_string = format!(
            "{}\n{}\n{}\n{}\n",
            method.to_lowercase(), uri, param_str, header_str
        );
        let http_sha1 = hex::encode(Sha1::digest(http_string.as_bytes()));
        let string_to_sign = format!("sha1\n{}\n{}\n", key_time, http_sha1);
        let signature = hex::encode(Self::hmac(hex_sign_key.as_bytes(), string_to_sign.as_bytes()));

        let auth = format!(
            "q-sign-algorithm=sha1&q-ak={}&q-sign-time={}&q-key-time={}&q-header-list=&q-url-param-list={}&q-signature={}",
            self.cfg.access_key_id, key_time, key_time, param_keys(params), signature
        );
        (auth, key_time)
    }

    async fn send(
        &self,
        method: Method,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        params: &[(&str, &str)],
    ) -> Result<reqwest::Response> {
        let verb = method.as_str().to_string();
        let (auth, _) = self.authorization(&verb, key, params);
        let url = format!("{}/{}", self.endpoint, key.trim_start_matches('/'));
        let mut req = self.client.request(method, &url);
        if !params.is_empty() {
            req = req.query(params);
        }
        if !content_type.is_empty() {
            req = req.header("Content-Type", content_type);
        }
        req.header("Authorization", &auth)
            .body(body)
            .send()
            .await
            .with_context(|| format!("COS request failed: {} {}", verb, url))
    }

}

#[async_trait]
impl CloudStorage for TencentCos {
    /// List objects under prefix using ListObjectsV2.
    async fn list_objects(&self, prefix: &str) -> Result<Vec<RemoteObject>> {
        let mut all = Vec::new();
        let mut continuation: Option<String> = None;
        loop {
            let mut params: Vec<(&str, &str)> = vec![("prefix", prefix), ("max-keys", "1000")];
            if let Some(ref token) = continuation {
                params.push(("continuation-token", token.as_str()));
            }
            let resp = self
                .send(Method::GET, "", Vec::new(), "", &params)
                .await?;
            let status = resp.status();
            let text = resp.text().await?;
            if !status.is_success() {
                bail!("COS list failed ({}): {}", status, text);
            }
            let objects = parse_cos_objects(&text);
            let truncated = text.contains("<IsTruncated>true</IsTruncated>");
            all.extend(objects);
            if !truncated {
                break;
            }
            continuation = find_tag(&text, "NextContinuationToken");
            if continuation.is_none() {
                break;
            }
        }
        Ok(all)
    }

    async fn put_object(&self, key: &str, body: Vec<u8>, content_type: &str) -> Result<()> {
        let resp = self.send(Method::PUT, key, body, content_type, &[]).await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("COS put {} failed ({}): {}", key, status, text);
        }
        Ok(())
    }

    async fn get_object(&self, key: &str) -> Result<Vec<u8>> {
        let resp = self.send(Method::GET, key, Vec::new(), "", &[]).await?;
        let status = resp.status();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            bail!("COS get {} failed ({}): {}", key, status, String::from_utf8_lossy(&bytes));
        }
        Ok(bytes)
    }
}

fn urlencode(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

fn format_param_list(params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let mut items: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect();
    items.sort();
    items.join("&")
}

fn param_keys(params: &[(&str, &str)]) -> String {
    let mut keys: Vec<String> = params.iter().map(|(k, _)| urlencode(k)).collect();
    keys.sort();
    keys.join(";")
}

fn find_tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{}>", name);
    let close = format!("</{}>", name);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].to_string())
}

fn parse_cos_objects(xml: &str) -> Vec<RemoteObject> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<Contents>") {
        rest = &rest[pos + "<Contents>".len()..];
        let Some(end) = rest.find("</Contents>") else { break };
        let block = &rest[..end];
        rest = &rest[end + "</Contents>".len()..];
        out.push(RemoteObject {
            key: find_tag(block, "Key").unwrap_or_default(),
            size: find_tag(block, "Size")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0),
            last_modified: find_tag(block, "LastModified").unwrap_or_default(),
        });
    }
    out
}
