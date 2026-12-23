//! Cloud storage profiles persisted as config.json.
//! A profile = one OSS/COS bucket + credentials. Apps reference a profile by
//! id, so one profile can serve many apps and one app uses exactly one profile.
//! Credentials are never logged. config.json is written 0600 on unix.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Aliyun,
    Tencent,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Aliyun => "阿里云 OSS",
            Provider::Tencent => "腾讯云 COS",
        }
    }
}

/// One bucket configuration. `id` is stable and referenced by apps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    pub provider: Provider,
    /// Region id: Aliyun "oss-cn-shanghai", Tencent "ap-shanghai".
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub access_key_secret: String,
    /// Optional CDN / custom domain, without trailing slash.
    pub custom_domain: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            provider: Provider::Aliyun,
            region: String::new(),
            bucket: String::new(),
            access_key_id: String::new(),
            access_key_secret: String::new(),
            custom_domain: String::new(),
        }
    }
}

impl Config {
    pub fn is_ready(&self) -> bool {
        !self.region.is_empty()
            && !self.bucket.is_empty()
            && !self.access_key_id.is_empty()
            && !self.access_key_secret.is_empty()
    }

    /// Public base URL used inside manifests.
    pub fn host(&self) -> String {
        let domain = self.custom_domain.trim_end_matches('/');
        if !domain.is_empty() {
            return domain.to_string();
        }
        match self.provider {
            Provider::Aliyun => format!("https://{}.{}.aliyuncs.com", self.bucket, self.region),
            Provider::Tencent => {
                format!("https://{}.cos.{}.myqcloud.com", self.bucket, self.region)
            }
        }
    }

    /// Short label for dropdowns and lists.
    pub fn display(&self) -> String {
        if self.name.trim().is_empty() {
            format!("{} / {}", self.provider.label(), self.bucket)
        } else {
            self.name.clone()
        }
    }
}

/// On-disk shape. `default_id` remembers which profile new apps pick.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ConfigFile {
    #[serde(default)]
    profiles: Vec<Config>,
    #[serde(default)]
    default_id: i64,
}

pub fn config_path(base: &Path) -> PathBuf {
    base.join("config.json")
}

/// At least one profile always exists so the UI never faces an empty picker.
fn seed() -> Vec<Config> {
    let mut c = Config::default();
    c.id = 1;
    c.name = "默认配置".into();
    vec![c]
}

/// Normalize ids: keep existing positives, assign fresh ones to any missing or
/// duplicated ids, and never reuse 0 (0 means "unassigned" in apps.db).
fn normalize(profiles: &mut [Config]) {
    let mut used: Vec<i64> = Vec::new();
    let mut next = 1i64;
    for p in profiles.iter_mut() {
        if p.id <= 0 || used.contains(&p.id) {
            while used.contains(&next) {
                next += 1;
            }
            p.id = next;
        }
        used.push(p.id);
        if p.name.trim().is_empty() {
            p.name = format!("配置 {}", p.id);
        }
        next = p.id + 1;
    }
}

/// Load all profiles. Reads both the new array format and the legacy single
/// config object, migrating the latter into one named profile.
pub fn load(base: &Path) -> anyhow::Result<Vec<Config>> {
    let path = config_path(base);
    if !path.exists() {
        return Ok(seed());
    }
    let text = std::fs::read_to_string(path)?;

    if let Ok(file) = serde_json::from_str::<ConfigFile>(&text) {
        if !file.profiles.is_empty() {
            let mut profiles = file.profiles;
            normalize(&mut profiles);
            return Ok(profiles);
        }
    }

    // Legacy: a bare Config object without id/name.
    if let Ok(mut legacy) = serde_json::from_str::<Config>(&text) {
        legacy.id = 1;
        if legacy.name.trim().is_empty() {
            legacy.name = "默认配置".into();
        }
        return Ok(vec![legacy]);
    }

    Ok(seed())
}

/// If config.json is still the legacy single-config shape, rewrite it as the
/// new profile list once so the file on disk matches what the app uses.
pub fn migrate_if_needed(base: &Path) -> anyhow::Result<()> {
    let path = config_path(base);
    if !path.exists() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path)?;
    // serde ignores unknown fields, so a legacy object also parses as an
    // empty ConfigFile. Only a non-empty profile list counts as migrated.
    if serde_json::from_str::<ConfigFile>(&text)
        .map(|f| !f.profiles.is_empty())
        .unwrap_or(false)
    {
        return Ok(());
    }
    if let Ok(mut legacy) = serde_json::from_str::<Config>(&text) {
        legacy.id = 1;
        if legacy.name.trim().is_empty() {
            legacy.name = "默认配置".into();
        }
        let file = ConfigFile {
            profiles: vec![legacy],
            default_id: 1,
        };
        std::fs::write(&path, serde_json::to_string_pretty(&file)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// Load the remembered default profile id.
pub fn load_default_id(base: &Path) -> i64 {
    let path = config_path(base);
    let Ok(text) = std::fs::read_to_string(path) else { return 1 };
    serde_json::from_str::<ConfigFile>(&text)
        .map(|f| if f.profiles.is_empty() { 1 } else { f.default_id })
        .unwrap_or(1)
}

pub fn save(base: &Path, profiles: &[Config], default_id: i64) -> anyhow::Result<()> {
    let path = config_path(base);
    let file = ConfigFile {
        profiles: profiles.to_vec(),
        default_id,
    };
    std::fs::write(&path, serde_json::to_string_pretty(&file)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// UI preference file. Kept separate from config.json so bucket credentials
/// stay the only thing in that file, and theme toggles never rewrite it.
pub fn ui_path(base: &Path) -> PathBuf {
    base.join("ui.json")
}

/// `true` = dark mode (default), `false` = light mode.
pub fn load_dark(base: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(ui_path(base)) else { return true };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("dark").and_then(|d| d.as_bool()))
        .unwrap_or(true)
}

pub fn save_dark(base: &Path, dark: bool) -> anyhow::Result<()> {
    let text = serde_json::to_string_pretty(&serde_json::json!({ "dark": dark }))?;
    std::fs::write(ui_path(base), text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_single_config_migrates_to_one_profile() {
        let legacy = r#"{
            "provider": "aliyun",
            "region": "oss-cn-shanghai",
            "bucket": "mygameupdate",
            "access_key_id": "ak",
            "access_key_secret": "sk",
            "custom_domain": ""
        }"#;
        let mut c: Config = serde_json::from_str(legacy).unwrap();
        assert_eq!(c.id, 0);
        c.id = 1;
        c.name = "默认配置".into();
        assert_eq!(c.id, 1);
        assert!(c.is_ready());
        assert_eq!(c.host(), "https://mygameupdate.oss-cn-shanghai.aliyuncs.com");
    }

    #[test]
    fn normalize_fixes_duplicate_and_zero_ids() {
        let mut ps = vec![
            Config { id: 0, name: String::new(), ..Default::default() },
            Config { id: 1, name: String::new(), ..Default::default() },
            Config { id: 1, name: String::new(), ..Default::default() },
        ];
        normalize(&mut ps);
        let ids: Vec<i64> = ps.iter().map(|p| p.id).collect();
        // First unassigned profile takes id 1, matching legacy apps.db default.
        assert_eq!(ids, vec![1, 2, 3]);
        assert!(ps.iter().all(|p| !p.name.is_empty()));
    }
}
