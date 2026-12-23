//! GPUI Kit desktop UI. One AppView entity owns all state; render only
//! builds elements. Network work runs on background executor via cx.spawn.

use crate::cloud::{CloudStorage, RemoteObject};
use crate::config::{self, Config, Provider};
use crate::publisher::{self, PublishKind, PublishParams};
use crate::store::{AppEntry, Store};
use gpui_kit::component::{
    ActiveTheme, Icon, Selectable, h_flex, v_flex,
    alert::Alert,
    button::{Button, ButtonVariants},
    form::{Field, Form},
    input::{Input, InputState},
    label::Label,
    scroll::ScrollableElement,
    searchable_list::SearchableVec,
    select::{Select, SelectState},
    status_bar::StatusBar,
    switch::Switch,
    theme::{Theme, ThemeMode},
};
use gpui_kit::*;
use gpui_kit::assets::IconName;
use gpui_kit::base::IndexPath;
use gpui_kit::{Div, ExternalPaths, InteractiveElement};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TABS: [&str; 4] = ["软件更新", "新建应用", "存储配置", "关于"];
const APP_DB: &str = "apps.db";

/// 冷石墨中性阶 + 钧界橙单一强调色。Theme::change 会重新加载注册主题并覆盖
/// colors，所以切换模式后必须再调用一次本函数（run 初始化、顶栏切换按钮都这么做）。
fn apply_palette(dark: bool, cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.font_size = px(14.);
        theme.mono_font_size = px(12.);
        if dark {
            theme.colors.background       = rgb(0x0d1014).into();
            theme.colors.foreground       = rgb(0xe9ecef).into();
            theme.colors.muted            = rgb(0x161b21).into(); // 卡片底
            theme.colors.muted_foreground = rgb(0x8d95a2).into();
            theme.colors.border           = rgb(0x2b333d).into(); // 安静细线
            theme.colors.accent           = rgb(0xf28a2e).into(); // 钧界橙
            theme.colors.accent_foreground = rgb(0x17110b).into();
            theme.colors.input            = rgb(0x11161c).into(); // inset
            theme.colors.success          = rgb(0x3fbb86).into();
            theme.colors.danger           = rgb(0xe05a6c).into();
            theme.colors.warning          = rgb(0xd9a03c).into();
            theme.colors.button_primary   = rgb(0xe87818).into();
            theme.colors.button_primary_hover  = rgb(0xf28a2e).into();
            theme.colors.button_primary_active = rgb(0xcf640c).into();
            theme.colors.button_primary_foreground = rgb(0x17110b).into(); // 深墨字，对比 > 6:1
        } else {
            theme.colors.background       = rgb(0xf5f6f8).into();
            theme.colors.foreground       = rgb(0x1b2027).into();
            theme.colors.muted            = rgb(0xffffff).into(); // 卡片底
            theme.colors.muted_foreground = rgb(0x606975).into();
            theme.colors.border           = rgb(0xd8dde4).into();
            theme.colors.accent           = rgb(0xb34e00).into(); // 浅底深橙，文字对比 > 5:1
            theme.colors.accent_foreground = rgb(0xffffff).into();
            theme.colors.input            = rgb(0xeef0f4).into(); // inset
            theme.colors.success          = rgb(0x1f8a5b).into();
            theme.colors.danger           = rgb(0xc53a4f).into();
            theme.colors.warning          = rgb(0xa87216).into();
            theme.colors.button_primary   = rgb(0xb34e00).into();
            theme.colors.button_primary_hover  = rgb(0xc85a04).into();
            theme.colors.button_primary_active = rgb(0x984100).into();
            theme.colors.button_primary_foreground = rgb(0xffffff).into();
        }
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
    });
}

/// Open the bundled local manual in the system browser. Prefer the copy next
/// to the exe so a shortcut launched from another cwd still finds it.
fn open_document(base: &Path) -> bool {
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("USAGE.html")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| base.join("USAGE.html"));
    if !path.is_file() {
        return false;
    }
    open_target(&path.to_string_lossy())
}

/// Open a local path or URL with the system handler.
fn open_target(target: &str) -> bool {
    #[cfg(target_os = "windows")]
    let spawned = std::process::Command::new("cmd")
        .args(["/c", "start", "", target])
        .spawn();
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open").arg(target).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let spawned = std::process::Command::new("xdg-open").arg(target).spawn();
    spawned.is_ok()
}

const SERVER_REPO_URL: &str = "https://gitee.com/Mr_laogui/EasyClickupdateIecRust";

#[derive(Debug, Clone, PartialEq, Eq)]
enum JobStatus {
    Idle,
    Running(String),
    Done(String),
    Failed(String),
}

#[derive(Clone)]
struct ToastMsg {
    text: String,
    ok: bool,
    at: std::time::Instant,
}

#[derive(Clone, Copy)]
enum PickSlot {
    Hot,
    Force,
    NewHot,
    NewForce,
}

struct Inputs {
    // 软件更新页
    hot_path: Entity<InputState>,
    force_path: Entity<InputState>,
    remote_prefix: Entity<InputState>,
    version: Entity<InputState>,
    msg: Entity<InputState>,
    timeout: Entity<InputState>,
    // 新建应用页
    new_name: Entity<InputState>,
    new_hot: Entity<InputState>,
    new_force: Entity<InputState>,
    new_prefix: Entity<InputState>,
    // 存储配置页
    profile_name: Entity<InputState>,
    region: Entity<InputState>,
    bucket: Entity<InputState>,
    ak_id: Entity<InputState>,
    ak_secret: Entity<InputState>,
    domain: Entity<InputState>,
}

type ProfileSelect = Entity<SelectState<SearchableVec<String>>>;

pub struct AppView {
    base: PathBuf,
    store: Arc<Store>,
    profiles: Vec<Config>,
    default_profile_id: i64,
    editing_id: i64,
    editing_provider: Provider,
    profile_select: ProfileSelect,
    app_profile_select: ProfileSelect,
    inputs: Inputs,
    apps: Vec<AppEntry>,
    selected: Option<i64>,
    tab: usize,
    new_single: bool,
    dialog: bool,
    force: bool,
    status: JobStatus,
    log: SharedString,
    dark: bool,
    toast: Option<ToastMsg>,
    /// 远端桶内已发布产物（只读列目录，不落盘）
    remote_objects: Vec<RemoteObject>,
    remote_host: String,
    remote_loading: bool,
    remote_error: String,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let store = Arc::new(Store::open(&base.join(APP_DB)).expect("open apps.db"));
        let _ = config::migrate_if_needed(&base);
        let profiles = config::load(&base).unwrap_or_else(|_| vec![Config::default()]);
        let default_profile_id = config::load_default_id(&base);
        let apps = store.list().unwrap_or_default();
        let editing = profiles
            .iter()
            .find(|p| p.id == default_profile_id)
            .unwrap_or(&profiles[0])
            .clone();

        let mk = |w: &mut Window, c: &mut Context<Self>, ph: &str, def: &str, masked: bool| {
            c.new(|cx| {
                let mut s = InputState::new(w, cx).placeholder(ph).default_value(def);
                if masked { s = s.masked(true); }
                s
            })
        };
        let inputs = Inputs {
            hot_path: mk(window, cx, "本地 .iec 文件", "", false),
            force_path: mk(window, cx, "本地 .apk 文件", "", false),
            remote_prefix: mk(window, cx, "远端前缀（单应用可留空）", "", false),
            version: mk(window, cx, "纯数字，如 2", "1", false),
            msg: mk(window, cx, "更新说明", "优化部分问题", false),
            timeout: mk(window, cx, "下载超时（秒）", "600", false),
            new_name: mk(window, cx, "应用名称", "", false),
            new_hot: mk(window, cx, ".iec 路径（可选）", "", false),
            new_force: mk(window, cx, ".apk 路径（可选）", "", false),
            new_prefix: mk(window, cx, "远端前缀（多应用时必填）", "", false),
            profile_name: mk(window, cx, "配置名称，如“生产环境”", &editing.name, false),
            region: mk(window, cx, "oss-cn-shanghai / ap-shanghai", &editing.region, false),
            bucket: mk(window, cx, "存储桶名称", &editing.bucket, false),
            ak_id: mk(window, cx, "AccessKey ID", &editing.access_key_id, false),
            ak_secret: mk(window, cx, "AccessKey Secret", &editing.access_key_secret, true),
            domain: mk(window, cx, "自定义 CDN 域名（可选）", &editing.custom_domain, false),
        };

        let names: Vec<String> = profiles.iter().map(|p| p.display()).collect();
        let def_idx = profiles.iter().position(|p| p.id == default_profile_id).unwrap_or(0);
        let profile_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(names.clone()),
                Some(IndexPath::new(def_idx)),
                window,
                cx,
            )
        });
        let app_profile_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(names),
                Some(IndexPath::new(def_idx)),
                window,
                cx,
            )
        });

        let dark = config::load_dark(&base);
        Self {
            base, store, profiles, default_profile_id,
            editing_id: editing.id,
            editing_provider: editing.provider,
            profile_select, app_profile_select,
            inputs, apps,
            selected: None,
            tab: 0,
            new_single: true,
            dialog: true,
            force: false,
            status: JobStatus::Idle,
            log: SharedString::from("就绪"),
            dark,
            toast: None,
            remote_objects: Vec::new(),
            remote_host: String::new(),
            remote_loading: false,
            remote_error: String::new(),
        }
    }

    fn selected_app(&self) -> Option<&AppEntry> {
        self.selected.and_then(|id| self.apps.iter().find(|a| a.id == id))
    }

    fn editing_profile(&self) -> Option<&Config> {
        self.profiles.iter().find(|p| p.id == self.editing_id)
    }

    fn profile_for(&self, id: i64) -> Option<&Config> {
        self.profiles.iter().find(|p| p.id == id)
    }

    fn refresh_apps(&mut self) {
        self.apps = self.store.list().unwrap_or_default();
    }

    fn val(entity: &Entity<InputState>, cx: &App) -> String {
        entity.read(cx).value().to_string()
    }

    fn set_val(entity: &Entity<InputState>, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        entity.update(cx, |s, cx| s.set_value(value, window, cx));
    }

    /// 成功反馈：持久状态 + 底部居中 Toast（瞬时消息不进状态栏）。
    fn finish_ok(&mut self, msg: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_msg(msg, true, window, cx);
    }

    fn finish_msg(&mut self, msg: impl Into<String>, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let msg = msg.into();
        self.status = if ok { JobStatus::Done(msg.clone()) } else { JobStatus::Failed(msg.clone()) };
        self.show_toast(msg, ok, window, cx);
    }

    /// 底部居中浮动提示，3 秒自动消失；状态栏只保留持久状态。
    fn show_toast(&mut self, text: impl Into<String>, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let at = std::time::Instant::now();
        self.toast = Some(ToastMsg { text: text.into(), ok, at });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            this.update_in(cx, |view, _, cx| {
                if view.toast.as_ref().map(|t| t.at) == Some(at) {
                    view.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn profile_names(&self) -> Vec<String> {
        self.profiles.iter().map(|p| p.display()).collect()
    }

    /// Sync both dropdowns after profiles change (add/delete/rename).
    fn refresh_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.profile_names();
        let new_idx = self.profiles.iter().position(|p| p.id == self.default_profile_id).unwrap_or(0);
        self.profile_select.update(cx, |s, cx| {
            s.set_items(SearchableVec::new(names.clone()), window, cx);
            s.set_selected_index(Some(IndexPath::new(new_idx)), window, cx);
        });
        let app_idx = self.selected_app()
            .and_then(|a| self.profiles.iter().position(|p| p.id == a.profile_id))
            .unwrap_or(0);
        self.app_profile_select.update(cx, |s, cx| {
            s.set_items(SearchableVec::new(names), window, cx);
            s.set_selected_index(Some(IndexPath::new(app_idx)), window, cx);
        });
    }

    fn persist_profiles(&mut self, cx: &mut Context<Self>) -> bool {
        match config::save(&self.base, &self.profiles, self.default_profile_id) {
            Ok(_) => true,
            Err(e) => {
                self.status = JobStatus::Failed(format!("配置保存失败：{}", e));
                cx.notify();
                false
            }
        }
    }

    // ---------- 软件更新页 ----------

    fn reload_inputs_for_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.selected_app().map(|a| (
            a.hot_path.clone(), a.force_path.clone(), a.remote_prefix.clone(), a.profile_id,
            a.version.clone(),
        ));
        if let Some((hot, force, prefix, profile_id, version)) = picked {
            Self::set_val(&self.inputs.hot_path, &hot, window, cx);
            Self::set_val(&self.inputs.force_path, &force, window, cx);
            Self::set_val(&self.inputs.remote_prefix, &prefix, window, cx);
            Self::set_val(&self.inputs.version, if version.is_empty() { "1" } else { &version }, window, cx);
            let idx = self.profiles.iter().position(|p| p.id == profile_id).unwrap_or(0);
            self.app_profile_select.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::new(idx)), window, cx);
            });
        }
    }

    fn save_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let hot = Self::val(&self.inputs.hot_path, cx);
        let force = Self::val(&self.inputs.force_path, cx);
        let prefix = Self::val(&self.inputs.remote_prefix, cx);
        let chosen = self.app_profile_select.read(cx).selected_value().cloned();
        let profile_id = chosen
            .and_then(|name| self.profiles.iter().find(|p| p.display() == name))
            .map(|p| p.id)
            .unwrap_or(1);
        let Some(app) = self.apps.iter_mut().find(|a| a.id == id) else { return };
        app.hot_path = hot;
        app.force_path = force;
        app.remote_prefix = prefix;
        app.profile_id = profile_id;
        if let Err(e) = self.store.update(app) {
            self.status = JobStatus::Failed(e.to_string());
            cx.notify();
            return;
        }
        self.refresh_apps();
        cx.notify();
    }

    fn resolve_publish_target(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(AppEntry, Config)> {
        self.save_selected(window, cx);
        let Some(app) = self.selected_app().cloned() else {
            self.status = JobStatus::Failed("请先选择一个应用".into());
            cx.notify();
            return None;
        };
        let Some(profile) = self.profile_for(app.profile_id).cloned() else {
            self.status = JobStatus::Failed(format!("应用引用的存储配置（id={}）不存在，请在软件更新页重新选择配置", app.profile_id));
            cx.notify();
            return None;
        };
        Some((app, profile))
    }

    fn start_publish(&mut self, kind: PublishKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some((app, cfg)) = self.resolve_publish_target(window, cx) else { return };
        let version = Self::val(&self.inputs.version, cx);
        let msg = Self::val(&self.inputs.msg, cx);
        let timeout = Self::val(&self.inputs.timeout, cx).trim().parse::<u64>().unwrap_or(600);
        let dialog = self.dialog;
        let force_flag = self.force;
        let storage: Arc<dyn CloudStorage> = match crate::cloud::from_config(&cfg) {
            Ok(s) => Arc::from(s),
            Err(e) => {
                self.status = JobStatus::Failed(e.to_string());
                cx.notify();
                return;
            }
        };

        let app_id = app.id;
        let refresh_cfg = cfg.clone();
        let refresh_host = cfg.host();
        let p = app.remote_prefix.trim().trim_matches('/');
        let refresh_prefix = if p.is_empty() { String::new() } else { format!("{}/", p) };
        let kind_name = match kind { PublishKind::Hot => "热更包", PublishKind::Full => "完整包" };
        let label = format!("{} {}", kind_name, app.name);
        self.status = JobStatus::Running(label.clone());
        self.log = SharedString::from(format!("正在发布 {}…", label));
        cx.notify();

        let weak = cx.weak_entity();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    crate::cloud::runtime()
                        .spawn(async move {
                            publisher::publish(
                                storage.as_ref(),
                                &cfg,
                                PublishParams {
                                    kind,
                                    app: &app,
                                    version: &version,
                                    dialog,
                                    force: force_flag,
                                    msg: &msg,
                                    download_timeout: timeout,
                                },
                            )
                            .await
                        })
                        .await
                        .map_err(|e| anyhow::anyhow!("后台任务中断：{}", e))?
                })
                .await;

            this.update_in(cx, |view, window, cx| {
                match result {
                    Ok(m) => {
                        if let Err(e) = view.store.set_version(app_id, &m.version) {
                            view.log = SharedString::from(format!(
                                "已发布 · 版本 {} · md5 {}…（本地版本记录失败：{}）",
                                m.version, &m.md5[..16.min(m.md5.len())], e
                            ));
                        } else {
                            view.log = SharedString::from(format!(
                                "已发布 · 版本 {} · md5 {}…",
                                m.version, &m.md5[..16.min(m.md5.len())]
                            ));
                        }
                        view.refresh_apps();
                        view.finish_ok("发布成功", window, cx);
                        Self::fetch_remote(weak, window, cx, refresh_cfg, refresh_prefix, refresh_host);
                    }
                    Err(e) => {
                        view.log = SharedString::from(format!("失败：{:#}", e));
                        view.status = JobStatus::Failed(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 只删除本地应用记录，绝不触碰远端对象；
    /// 远端文件需用户登录 OSS/COS 控制台自行删除。
    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        match self.store.delete(id) {
            Ok(()) => {
                self.refresh_apps();
                self.selected = None;
                self.remote_objects.clear();
                self.remote_host.clear();
                self.remote_error.clear();
                self.log = SharedString::from("已删除本地应用记录 · 远端文件请登录 OSS/COS 自行删除");
                self.finish_ok("已删除本地应用", window, cx);
            }
            Err(e) => {
                self.log = SharedString::from(format!("删除失败：{:#}", e));
                self.status = JobStatus::Failed(e.to_string());
            }
        }
        cx.notify();
    }

    // ---------- 新建应用页 ----------

    fn create_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = Self::val(&self.inputs.new_name, cx);
        let hot = Self::val(&self.inputs.new_hot, cx);
        let force = Self::val(&self.inputs.new_force, cx);
        let prefix_input = Self::val(&self.inputs.new_prefix, cx);

        let chosen = self.profile_select.read(cx).selected_value().cloned();
        let profile = chosen
            .and_then(|n| self.profiles.iter().find(|p| p.display() == n).cloned());
        let Some(profile) = profile else {
            self.status = JobStatus::Failed("请先选择存储配置".into());
            cx.notify();
            return;
        };
        let prefix = if self.new_single { String::new() } else { prefix_input.trim_matches('/').to_string() };
        if name.trim().is_empty() || (!self.new_single && prefix.is_empty()) {
            self.status = JobStatus::Failed(
                if self.new_single { "应用名称不能为空".into() } else { "应用名称和远端前缀不能为空".into() }
            );
            cx.notify();
            return;
        }

        match self.store.add(&name, &hot, &force, &prefix, profile.id) {
            Ok(id) => {
                Self::set_val(&self.inputs.new_name, "", window, cx);
                Self::set_val(&self.inputs.new_hot, "", window, cx);
                Self::set_val(&self.inputs.new_force, "", window, cx);
                Self::set_val(&self.inputs.new_prefix, "", window, cx);
                self.default_profile_id = profile.id;
                self.refresh_apps();
                self.selected = Some(id);
                self.reload_inputs_for_selection(window, cx);
                self.finish_ok(format!("已创建 {}", name), window, cx);
                if !self.persist_profiles(cx) { return; }
                self.refresh_selects(window, cx);
            }
            Err(e) => self.status = JobStatus::Failed(e.to_string()),
        }
        cx.notify();
    }

    // ---------- 存储配置页 ----------

    fn select_profile_for_edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.profile_for(id).cloned() else { return };
        self.editing_id = p.id;
        self.editing_provider = p.provider;
        Self::set_val(&self.inputs.profile_name, &p.name, window, cx);
        Self::set_val(&self.inputs.region, &p.region, window, cx);
        Self::set_val(&self.inputs.bucket, &p.bucket, window, cx);
        Self::set_val(&self.inputs.ak_id, &p.access_key_id, window, cx);
        Self::set_val(&self.inputs.ak_secret, &p.access_key_secret, window, cx);
        Self::set_val(&self.inputs.domain, &p.custom_domain, window, cx);
        cx.notify();
    }

    fn save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = Self::val(&self.inputs.profile_name, cx);
        let region = Self::val(&self.inputs.region, cx);
        let bucket = Self::val(&self.inputs.bucket, cx);
        let ak_id = Self::val(&self.inputs.ak_id, cx);
        let ak_secret = Self::val(&self.inputs.ak_secret, cx);
        let domain = Self::val(&self.inputs.domain, cx);
        let Some(p) = self.profiles.iter_mut().find(|p| p.id == self.editing_id) else { return };
        p.name = name;
        p.provider = self.editing_provider;
        p.region = region;
        p.bucket = bucket;
        p.access_key_id = ak_id;
        p.access_key_secret = ak_secret;
        p.custom_domain = domain;
        if !self.persist_profiles(cx) { return; }
        self.finish_ok("配置已保存", window, cx);
        self.refresh_selects(window, cx);
        cx.notify();
    }

    /// 真实探测当前表单里的存储配置（只读 ListObjects，不写桶）。
    fn test_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = Config {
            id: self.editing_id,
            name: Self::val(&self.inputs.profile_name, cx),
            provider: self.editing_provider,
            region: Self::val(&self.inputs.region, cx),
            bucket: Self::val(&self.inputs.bucket, cx),
            access_key_id: Self::val(&self.inputs.ak_id, cx),
            access_key_secret: Self::val(&self.inputs.ak_secret, cx),
            custom_domain: Self::val(&self.inputs.domain, cx),
        };
        let storage: Arc<dyn CloudStorage> = match crate::cloud::from_config(&cfg) {
            Ok(s) => Arc::from(s),
            Err(e) => {
                self.log = SharedString::from(format!("连接失败：{}", e));
                self.show_toast("连接失败：配置不完整", false, window, cx);
                cx.notify();
                return;
            }
        };
        self.log = SharedString::from("正在测试连接…");
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    crate::cloud::runtime()
                        .spawn(async move { storage.list_objects("").await })
                        .await
                        .map_err(|e| anyhow::anyhow!("后台任务中断：{}", e))?
                })
                .await;
            this.update_in(cx, |view, window, cx| {
                let (text, ok) = match result {
                    Ok(objects) => (format!("连接正常 · 可读取 {} 个对象", objects.len()), true),
                    Err(e) => (format!("连接失败：{:#}", e), false),
                };
                view.log = SharedString::from(text.clone());
                view.show_toast(text, ok, window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 只读列出当前应用配置下的远端产物，用于「已发布产物」列表。
    fn refresh_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.selected_app().cloned() else {
            self.remote_objects.clear();
            self.remote_host.clear();
            self.remote_error.clear();
            self.remote_loading = false;
            cx.notify();
            return;
        };
        let Some(cfg) = self.profile_for(app.profile_id).cloned() else {
            self.remote_objects.clear();
            self.remote_error = "应用引用的存储配置不存在".into();
            self.remote_loading = false;
            cx.notify();
            return;
        };
        if !Self::profile_ready(&cfg) {
            self.remote_objects.clear();
            self.remote_host.clear();
            self.remote_error = "存储配置未填写完整".into();
            self.remote_loading = false;
            cx.notify();
            return;
        }
        let prefix = app.remote_prefix.trim().trim_matches('/');
        let prefix = if prefix.is_empty() { String::new() } else { format!("{}/", prefix) };
        let host = cfg.host();
        self.remote_loading = true;
        self.remote_error.clear();
        cx.notify();
        Self::fetch_remote(cx.weak_entity(), window, cx, cfg, prefix, host);
    }

    /// 真正执行远端列目录；weak 让调用方既可以是 Context<Self> 也可以是 update_in 里的 App。
    fn fetch_remote(
        weak: WeakEntity<Self>,
        window: &mut Window,
        cx: &mut App,
        cfg: Config,
        prefix: String,
        host: String,
    ) {
        let storage: Arc<dyn CloudStorage> = match crate::cloud::from_config(&cfg) {
            Ok(s) => Arc::from(s),
            Err(e) => {
                weak.update(cx, |view, cx| {
                    view.remote_loading = false;
                    view.remote_objects.clear();
                    view.remote_error = format!("{:#}", e);
                    cx.notify();
                }).ok();
                return;
            }
        };
        window.spawn(cx, async move |async_cx| {
            let result = async_cx
                .background_spawn(async move {
                    crate::cloud::runtime()
                        .spawn(async move { storage.list_objects(&prefix).await })
                        .await
                        .map_err(|e| anyhow::anyhow!("后台任务中断：{}", e))?
                })
                .await;
            weak.update_in(async_cx, |view, _, cx| {
                view.remote_loading = false;
                match result {
                    Ok(objects) => {
                        view.remote_objects = objects;
                        view.remote_host = host;
                        view.remote_error.clear();
                    }
                    Err(e) => {
                        view.remote_objects.clear();
                        view.remote_error = format!("{:#}", e);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn copy_remote_url(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.remote_host.trim_end_matches('/');
        if host.is_empty() { return; }
        let escaped = key
            .split('/')
            .map(urlencoding::encode)
            .collect::<Vec<_>>()
            .join("/");
        let url = format!("{}/{}", host, escaped);
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        let name = key.rsplit('/').next().unwrap_or(key);
        self.show_toast(format!("已复制 {} 下载链接", name), true, window, cx);
    }

    fn fmt_size(bytes: u64) -> String {
        if bytes < 1024 {
            format!("{} B", bytes)
        } else if bytes < 1024 * 1024 {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        } else {
            format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
        }
    }

    fn add_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new_id = self.profiles.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        let p = Config {
            id: new_id,
            name: format!("配置 {}", new_id),
            ..Default::default()
        };
        self.profiles.push(p);
        self.editing_id = new_id;
        self.editing_provider = Provider::Aliyun;
        Self::set_val(&self.inputs.profile_name, &format!("配置 {}", new_id), window, cx);
        Self::set_val(&self.inputs.region, "", window, cx);
        Self::set_val(&self.inputs.bucket, "", window, cx);
        Self::set_val(&self.inputs.ak_id, "", window, cx);
        Self::set_val(&self.inputs.ak_secret, "", window, cx);
        Self::set_val(&self.inputs.domain, "", window, cx);
        if !self.persist_profiles(cx) { return; }
        self.finish_ok(format!("已新建配置 {}", new_id), window, cx);
        self.refresh_selects(window, cx);
        cx.notify();
    }

    fn delete_profile_by_id(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.len() <= 1 {
            self.status = JobStatus::Failed("至少要保留一个存储配置".into());
            cx.notify();
            return;
        }
        match self.store.count_for_profile(id) {
            Ok(n) if n > 0 => {
                self.status = JobStatus::Failed(format!("还有 {} 个应用使用该配置，不能删除", n));
                cx.notify();
                return;
            }
            Err(e) => {
                self.status = JobStatus::Failed(format!("检查引用失败：{}", e));
                cx.notify();
                return;
            }
            _ => {}
        }
        self.profiles.retain(|p| p.id != id);
        if self.default_profile_id == id {
            self.default_profile_id = self.profiles[0].id;
        }
        if self.editing_id == id {
            self.editing_id = self.profiles[0].id;
            let p = self.profiles[0].clone();
            self.editing_provider = p.provider;
            Self::set_val(&self.inputs.profile_name, &p.name, window, cx);
            Self::set_val(&self.inputs.region, &p.region, window, cx);
            Self::set_val(&self.inputs.bucket, &p.bucket, window, cx);
            Self::set_val(&self.inputs.ak_id, &p.access_key_id, window, cx);
            Self::set_val(&self.inputs.ak_secret, &p.access_key_secret, window, cx);
            Self::set_val(&self.inputs.domain, &p.custom_domain, window, cx);
        }
        if !self.persist_profiles(cx) { return; }
        self.finish_ok("配置已删除", window, cx);
        self.refresh_selects(window, cx);
        cx.notify();
    }

    /// 异步选择本地文件并回填指定输入框。
    /// 模态文件对话框必须在独立线程运行：rfd 在 Windows 上会泵 Win32 消息，
    /// 若在 GPUI App 可变借用期间同步调用，会重入窗口消息循环触发
    /// "RefCell already borrowed" panic。
    fn pick_file_into(&self, slot: PickSlot, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.spawn(cx, async move |async_cx| {
            let chosen = std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new();
                dialog = match slot {
                    PickSlot::Hot | PickSlot::NewHot => dialog
                        .add_filter("EasyClick 热更包 (*.iec)", &["iec"])
                        .add_filter("所有文件", &["*"]),
                    PickSlot::Force | PickSlot::NewForce => dialog
                        .add_filter("Android 安装包 (*.apk)", &["apk"])
                        .add_filter("所有文件", &["*"]),
                };
                dialog.pick_file()
            })
            .join()
            .ok()
            .flatten()
            .map(|p| p.to_string_lossy().to_string());
            if let Some(path) = chosen {
                let _ = weak.update_in(async_cx, |this, window, cx| {
                    this.apply_path(slot, path, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 文件框统一回填：拖入与「浏览」共用同一路径。
    fn apply_path(&mut self, slot: PickSlot, path: String, window: &mut Window, cx: &mut Context<Self>) {
        match slot {
            PickSlot::Hot => {
                Self::set_val(&self.inputs.hot_path, &path, window, cx);
                self.save_selected(window, cx);
            }
            PickSlot::Force => {
                Self::set_val(&self.inputs.force_path, &path, window, cx);
                self.save_selected(window, cx);
            }
            PickSlot::NewHot => Self::set_val(&self.inputs.new_hot, &path, window, cx),
            PickSlot::NewForce => Self::set_val(&self.inputs.new_force, &path, window, cx),
        }
    }

    /// 给文件框加系统文件拖入支持（.iec / .apk 按槽位区分），拖入时高亮边框。
    fn drop_target(el: Div, slot: PickSlot, cx: &mut Context<Self>) -> Div {
        let want = match slot {
            PickSlot::Hot | PickSlot::NewHot => "iec",
            PickSlot::Force | PickSlot::NewForce => "apk",
        };
        el.can_drop(move |payload, _, _| {
            payload.downcast_ref::<ExternalPaths>().is_some_and(|paths| {
                paths.0.iter().any(|p| {
                    p.extension().and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case(want))
                })
            })
        })
        .drag_over::<ExternalPaths>(|styles, _, _, cx| {
            let theme = cx.theme().clone();
            styles.border_color(theme.accent).bg(theme.accent.alpha(0.10))
        })
        .on_drop::<ExternalPaths>(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
            if let Some(p) = paths.0.iter().find(|p| {
                p.extension().and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(want))
            }) {
                this.apply_path(slot, p.to_string_lossy().to_string(), window, cx);
                cx.notify();
            }
        }))
    }

    /// 分区卡片：图标盒 + 标题 + 描述放在卡片头部，表单在卡内（规格 §1.4 .card）。
    fn section(
        icon: IconName,
        title: &'static str,
        desc: &'static str,
        body: impl IntoElement,
        cx: &App,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        div().rounded_lg().border_1().border_color(theme.border).bg(theme.muted)
            .child(
                h_flex().items_center().gap_3().px_5().py_4()
                    .child(
                        div().w(px(30.)).h(px(30.)).rounded_lg().flex_shrink_0()
                            .bg(theme.input)
                            .border_1().border_color(theme.border)
                            .child(h_flex().size_full().items_center().justify_center()
                                .child(Icon::new(icon).size(px(16.)).text_color(theme.muted_foreground)))
                    )
                    .child(
                        v_flex().gap_0p5().min_w_0()
                            .child(Label::new(title).text_base().font_weight(FontWeight::SEMIBOLD))
                            .child(Label::new(desc).text_xs().text_color(theme.muted_foreground))
                    )
            )
            .child(div().h(px(1.)).bg(theme.border).mx_5())
            .child(div().p_5().child(body))
    }

    /// 中性说明条：不用套件默认的蓝色 info Alert，避免 chrome 里出现第二个强调色。
    fn quiet_note(title: Option<&'static str>, body: &'static str, cx: &App) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex().gap_0p5().rounded_lg()
            .border_1().border_color(theme.border).bg(theme.input)
            .px_4().py_3()
            .children(title.map(|t| Label::new(t).text_sm().font_weight(FontWeight::MEDIUM)))
            .child(
                h_flex().gap_2().items_start()
                    .child(Icon::new(IconName::Info).size(px(14.)).text_color(theme.muted_foreground))
                    .child(Label::new(body).text_xs().text_color(theme.muted_foreground))
            )
    }

    /// 配置是否可发布：region / bucket / AK 任一缺失都会导致上传失败。
    fn profile_ready(p: &Config) -> bool {
        !p.region.trim().is_empty()
            && !p.bucket.trim().is_empty()
            && !p.access_key_id.trim().is_empty()
            && !p.access_key_secret.trim().is_empty()
    }

    // ---------- Render ----------

    fn render_software(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let apps = self.apps.clone();
        let selected = self.selected;

        // ── 左侧：应用列表 ─────────────────────────────────────────
        let sidebar = v_flex()
            .w(px(288.)).min_w(px(250.)).h_full().gap_2()
            .child(
                h_flex().items_center().justify_between().px_1()
                    .child(Label::new("应用").text_sm().text_color(theme.muted_foreground))
                    .child(
                        div().rounded_full().bg(theme.muted).border_1().border_color(theme.border)
                            .px_2().py_0p5()
                            .child(Label::new(format!("{}", apps.len())).text_xs().text_color(theme.muted_foreground))
                    )
            )
            .child(
                div().flex_1().min_h_0().rounded_lg().border_1().border_color(theme.border)
                    .bg(theme.muted).p_2().overflow_y_scrollbar()
                    .child(
                        if apps.is_empty() {
                            v_flex().h_full().items_center().justify_center().gap_2().py_10()
                                .child(Icon::new(IconName::Box).size(px(28.)).text_color(theme.muted_foreground))
                                .child(Label::new("暂无应用").text_sm())
                                .into_any_element()
                        } else {
                            v_flex().gap_1().children(apps.into_iter().map(|app| {
                                let id = app.id;
                                let active = selected == Some(id);
                                let version_tag = if app.version.is_empty() {
                                    "未发布".to_string()
                                } else {
                                    format!("v{}", app.version)
                                };
                                Button::new(SharedString::from(format!("app-{}", id)))
                                    .label(format!("{}  ·  {}", app.name, version_tag))
                                    .ghost().selected(active)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.selected = Some(id);
                                        this.reload_inputs_for_selection(window, cx);
                                        this.refresh_remote(window, cx);
                                        cx.notify();
                                    }))
                            })).into_any_element()
                        }
                    )
            );

        // 状态点颜色只用于实际发布日志；瞬时反馈走底部居中 Toast
        let status_color = match &self.status {
            JobStatus::Idle => theme.muted_foreground,
            JobStatus::Running(_) => theme.accent,
            JobStatus::Done(_) => theme.success,
            JobStatus::Failed(_) => theme.danger,
        };

        // ── 右侧：分区表单 / 空状态 ────────────────────────────────
        let detail_body = if selected.is_some() {
            let ready = self.selected_app()
                .and_then(|a| self.profile_for(a.profile_id))
                .map(Self::profile_ready)
                .unwrap_or(false);

            let oss_alert = if ready {
                div().into_any_element()
            } else {
                v_flex().gap_2()
                    .child(
                        Alert::warning("oss-warn", "对象存储尚未配置，发布将失败")
                            .title("OSS 未配置")
                    )
                    .child(
                        h_flex().justify_end().child(
                            Button::new("goto-config").label("前往配置")
                                .on_click(cx.listener(|this, _, _, cx| { this.tab = 2; cx.notify(); }))
                        )
                    )
                    .into_any_element()
            };

            v_flex().gap_5().max_w(px(860.))
                .child(oss_alert)

                // ① 发布目标
                .child(Self::section(IconName::Database, "发布目标", "选择本次发布使用的存储配置与远端前缀",
                    h_flex().gap_5().items_start()
                        .child(v_flex().flex_1().min_w_0()
                            .child(Field::new().label("存储配置").description("一个配置可被多个应用共用")
                                .child(Select::new(&self.app_profile_select))))
                        .child(v_flex().flex_1().min_w_0()
                            .child(Field::new().label("远端前缀").description("多应用共用一个桶时，用前缀隔离不同应用；单应用留空")
                                .child(Input::new(&self.inputs.remote_prefix)))),
                    cx,
                ))

                // ② 安装包
                .child(Self::section(IconName::Package, "安装包", "热更包为 .iec，完整包为 .apk；文件仅在本地选择，发布时上传",
                    Form::new().columns(2)
                        .child(Field::new().label("本地 .iec 热更包")
                            .description("增量热更包 · 通常体积较小")
                            .child(
                            Self::drop_target(
                                h_flex().gap_3().items_center().rounded_lg()
                                    .border_1().border_color(theme.border)
                                    .bg(theme.input).p_2()
                                    .child(
                                        div().w(px(38.)).h(px(38.)).rounded_lg().flex_shrink_0()
                                            .bg(theme.muted)
                                            .border_1().border_color(theme.border)
                                            .child(h_flex().size_full().items_center().justify_center()
                                                .child(Icon::new(IconName::File).size(px(18.)).text_color(theme.muted_foreground)))
                                    )
                                    .child(Input::new(&self.inputs.hot_path).appearance(false).flex_1().min_w_0())
                                    .child(Button::new("pick-hot").label("浏览").on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_file_into(PickSlot::Hot, window, cx);
                                    }))),
                                PickSlot::Hot, cx,
                            ),
                        ))
                        .child(Field::new().label("本地 .apk 完整包")
                            .description("完整安装包 · 用于整包更新")
                            .child(
                            Self::drop_target(
                                h_flex().gap_3().items_center().rounded_lg()
                                    .border_1().border_color(theme.border)
                                    .bg(theme.input).p_2()
                                    .child(
                                        div().w(px(38.)).h(px(38.)).rounded_lg().flex_shrink_0()
                                            .bg(theme.muted)
                                            .border_1().border_color(theme.border)
                                            .child(h_flex().size_full().items_center().justify_center()
                                                .child(Icon::new(IconName::Package).size(px(18.)).text_color(theme.muted_foreground)))
                                    )
                                    .child(Input::new(&self.inputs.force_path).appearance(false).flex_1().min_w_0())
                                    .child(Button::new("pick-force").label("浏览").on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_file_into(PickSlot::Force, window, cx);
                                    }))),
                                PickSlot::Force, cx,
                            ),
                        )),
                    cx,
                ))

                // ③ 版本与更新说明
                .child(Self::section(IconName::Clock, "版本与更新说明", "版本号需高于线上版本，更新说明会展示给用户",
                    Form::new().columns(2)
                        .child(Field::new().label("版本号").description("纯数字，如 2")
                            .child(
                                h_flex().items_center().gap_1()
                                    .child(Label::new("v").text_sm().text_color(theme.accent))
                                    .child(Input::new(&self.inputs.version).flex_1())
                            ))
                        .child(Field::new().label("下载超时").description("客户端下载该包的超时时间")
                            .child(
                                h_flex().items_center().gap_1()
                                    .child(Input::new(&self.inputs.timeout).flex_1())
                                    .child(Label::new("秒").text_sm().text_color(theme.muted_foreground))
                            ))
                        .child(Field::new().label("更新说明")
                            .description(format!("{}/500", Self::val(&self.inputs.msg, cx).chars().count()))
                            .col_span(2)
                            .child(Input::new(&self.inputs.msg))),
                    cx,
                ))

                // ④ 更新策略
                .child(Self::section(IconName::Bell, "更新策略", "控制更新提示方式与强制程度",
                    {
                        let policy = v_flex().gap_3()
                            .child(h_flex().gap_6().items_start()
                                .child(v_flex().flex_1().gap_1()
                                    .child(Switch::new("dialog").label("弹窗提示").checked(self.dialog)
                                        .on_change(cx.listener(|this, v, _, cx| { this.dialog = *v; cx.notify(); })))
                                    .child(Label::new("检测到新版本时弹窗提醒用户更新").text_xs().text_color(theme.muted_foreground))
                                )
                                .child(v_flex().flex_1().gap_1()
                                    .child(Switch::new("force").label("强制更新").checked(self.force)
                                        .on_change(cx.listener(|this, v, _, cx| { this.force = *v; cx.notify(); })))
                                    .child(Label::new("开启后用户必须更新到该版本才能继续使用").text_xs().text_color(theme.muted_foreground))
                                )
                            );
                        if self.force {
                            policy.child(
                                Alert::warning("force-warn", "强制更新会阻断旧版本启动，请确认热更包已在目标设备验证通过。")
                            )
                        } else { policy }
                    },
                    cx,
                ))

                // ⑤ 已发布产物（真实远端列目录）
                .child(Self::section(IconName::Globe, "已发布产物", "当前配置下的远端文件，可直接复制下载链接",
                    {
                        let head = h_flex().items_center().justify_between().gap_2()
                            .child(if self.remote_loading {
                                Label::new("正在读取远端文件…").text_xs().text_color(theme.muted_foreground).into_any_element()
                            } else if !self.remote_error.is_empty() {
                                Label::new(format!("读取失败：{}", self.remote_error)).text_xs().text_color(theme.warning).into_any_element()
                            } else if self.remote_objects.is_empty() {
                                Label::new("暂无产物，发布后点「刷新」或重新选中应用").text_xs().text_color(theme.muted_foreground).into_any_element()
                            } else {
                                Label::new(format!("共 {} 个文件 · {}", self.remote_objects.len(), self.remote_host))
                                    .text_xs().text_color(theme.muted_foreground).into_any_element()
                            })
                            .child(Button::new("refresh-remote").label("刷新")
                                .icon(IconName::RefreshCw).ghost().compact()
                                .on_click(cx.listener(|this, _, window, cx| this.refresh_remote(window, cx))));

                        let rows = self.remote_objects.clone().into_iter().enumerate().map(|(i, obj)| {
                            let key = obj.key.clone();
                            let short = key.rsplit('/').next().unwrap_or(&key).to_string();
                            let escaped = key.split('/').map(urlencoding::encode).collect::<Vec<_>>().join("/");
                            let url = format!("{}/{}", self.remote_host.trim_end_matches('/'), escaped);
                            let meta = format!("{}{}", Self::fmt_size(obj.size),
                                if obj.last_modified.is_empty() { String::new() } else { format!(" · {}", obj.last_modified) });
                            let icon = if short.ends_with(".json") || short.ends_with(".txt") {
                                IconName::FileText
                            } else {
                                IconName::Package
                            };
                            h_flex().items_center().justify_between().gap_3()
                                .rounded_md().border_1().border_color(theme.border)
                                .bg(theme.input).px_3().py_2()
                                .child(
                                    h_flex().items_center().gap_2().min_w_0()
                                        .child(Icon::new(icon).size(px(15.)).text_color(theme.muted_foreground))
                                        .child(v_flex().gap_0p5().min_w_0()
                                            .child(Label::new(short).text_sm().font_weight(FontWeight::MEDIUM))
                                            .child(Label::new(url).text_xs().text_color(theme.muted_foreground))
                                            .child(Label::new(meta).text_xs().text_color(theme.muted_foreground)))
                                )
                                .child(Button::new(SharedString::from(format!("copy-remote-{}", i)))
                                    .label("复制链接").icon(IconName::Copy).ghost().compact()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.copy_remote_url(&key, window, cx);
                                    })))
                        });

                        v_flex().gap_2().child(head).children(rows)
                    },
                    cx,
                ))
                .into_any_element()
        } else {
            v_flex().h_full().items_center().justify_center().gap_4()
                .child(
                    div().w(px(64.)).h(px(64.)).rounded_lg()
                        .bg(theme.input)
                        .border_1().border_color(theme.border)
                        .child(h_flex().size_full().items_center().justify_center()
                            .child(Label::new("＋").text_2xl().text_color(theme.muted_foreground)))
                )
                .child(v_flex().items_center().gap_1()
                    .child(Label::new("未选择应用").text_lg().font_weight(FontWeight::MEDIUM))
                    .child(Label::new("从左侧列表点选一个应用，或创建第一个应用后开始发布热更包")
                        .text_sm().text_color(theme.muted_foreground)))
                .child(
                    h_flex().gap_2()
                        .child(Button::new("empty-new").primary().label("新建应用")
                            .on_click(cx.listener(|this, _, _, cx| { this.tab = 1; cx.notify(); })))
                        .child(Button::new("empty-demo").label("查看示例应用")
                            .on_click(cx.listener(|this, _, _, cx| { this.tab = 3; cx.notify(); })))
                )
                .into_any_element()
        };

        // 底部操作栏：主操作唯一（发布热更包），其余弱化；固定不随滚动。
        // 只显示真实发布日志；操作反馈由 Toast 承担，不残留「成功 / 就绪」类别词。
        let log_text = self.log.as_ref();
        let has_log = log_text != "就绪" && !log_text.is_empty();
        let right_bar = if selected.is_some() {
            h_flex().gap_2().items_center()
                .child(Button::new("del-app").ghost().label("删除本地应用").icon(IconName::Trash)
                    .on_click(cx.listener(|this, _, w, cx| this.delete_selected(w, cx))))
                // 竖分隔线：危险操作与主操作隔开
                .child(div().w(px(1.)).h(px(18.)).bg(theme.border).mx_1())
                .child(Button::new("pub-full").label("发布完整包").icon(IconName::Package)
                    .on_click(cx.listener(|this, _, w, cx| this.start_publish(PublishKind::Full, w, cx))))
                .child(Button::new("save-app").label("保存").icon(IconName::Save)
                    .on_click(cx.listener(|this, _, w, cx| this.save_selected(w, cx))))
                .child(Button::new("pub-hot").primary().label("发布热更包").icon(IconName::Upload)
                    .on_click(cx.listener(|this, _, w, cx| this.start_publish(PublishKind::Hot, w, cx))))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let left_bar = if has_log {
            h_flex().gap_2().items_center()
                .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(status_color))
                .child(Label::new(log_text).text_xs().text_color(status_color))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        // 未选中应用且无日志时连整条底栏一起隐藏，不留空白横条
        let action_bar = if selected.is_some() || has_log {
            StatusBar::new().left(left_bar).right(right_bar).into_any_element()
        } else {
            div().into_any_element()
        };

        h_flex()
            .items_stretch().size_full().gap_4()
            .child(sidebar)
            .child(
                v_flex().flex_1().min_w_0().h_full().gap_3()
                    .child(
                        h_flex().items_start().gap_4()
                            .child(
                                v_flex().gap_0p5()
                                    .child(Label::new("软件更新").text_xl().font_weight(FontWeight::SEMIBOLD))
                                    .child(Label::new("选择应用后编辑路径、版本并发布热更包")
                                        .text_sm().text_color(theme.muted_foreground))
                            )
                    )
                    .child(
                        div().flex_1().min_h_0().overflow_y_scrollbar().pr_2()
                            .child(detail_body)
                    )
                    .child(action_bar)
            )
    }

    fn render_new_app(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let single = self.new_single;
        // 模式分段条：收紧高度，active 抬升胶囊用底色 + 描边拉开对比
        let seg_item = |id: &'static str, label: &'static str, active: bool, on: bool,
                        cx: &mut Context<Self>| {
            div().flex_1().rounded(px(7.))
                .bg(if active { theme.muted } else { theme.transparent })
                .border_1().border_color(if active { theme.border } else { theme.transparent })
                .child(
                    Button::new(id).label(label).ghost().compact().w_full()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.new_single = on;
                            cx.notify();
                        }))
                )
        };
        let mode_seg = h_flex().gap_1().p_1().rounded_lg()
            .bg(theme.input).border_1().border_color(theme.border)
            .child(seg_item("mode-single", "单应用 · 文件放桶根目录", single, true, cx))
            .child(seg_item("mode-multi", "多应用 · 用前缀隔离", !single, false, cx));
        let base_form = Form::new().columns(2)
            .child(Field::new().label("应用名称").child(Input::new(&self.inputs.new_name)))
            .child(Field::new().label("存储配置").child(Select::new(&self.profile_select)))
            .child(Field::new().label("模式").col_span(2).child(mode_seg));
        let base_form = if single { base_form } else {
            base_form.child(Field::new().label("远端前缀").child(Input::new(&self.inputs.new_prefix)))
        };
        // 模式联动说明（规格 §3.3）
        let mode_hint = if single {
            "所有文件直接放在存储桶根目录，适合一个桶只服务一个应用。"
        } else {
            "每个应用使用独立前缀隔离，适合多个应用共用一个存储桶。"
        };
        // 三步引导：inset 卡片 + 软底圆角序号方块，三列固定等宽（规格 §3.3）
        let steps = h_flex().gap_3().children([
            ("1", "配置存储", "填写 OSS / COS 凭证并测试连接。"),
            ("2", "上传安装包", "在软件更新中选择 .iec 与 .apk 安装包。"),
            ("3", "发布更新", "填写版本与说明，发布热更包 / 完整包。"),
        ].into_iter().map(|(n, t, d)| {
            v_flex().flex_1().min_w_0().gap_2()
                .rounded_lg().border_1().border_color(theme.border).bg(theme.input).p_3()
                .child(
                    h_flex().gap_2().items_center()
                        .child(div().w(px(26.)).h(px(26.)).rounded(px(7.)).flex_shrink_0()
                            .bg(theme.muted)
                            .border_1().border_color(theme.border)
                            .child(h_flex().size_full().items_center().justify_center()
                                .child(Label::new(n).text_xs().font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground))))
                        .child(Label::new(t).text_sm().font_weight(FontWeight::SEMIBOLD))
                )
                .child(Label::new(d).text_xs().text_color(theme.muted_foreground))
                .into_any_element()
        }));

        v_flex().size_full()
            .child(
                div().flex_1().min_h_0().overflow_y_scrollbar().pr_2()
                    .child(h_flex().w_full().justify_center()
                        .child(v_flex().gap_4().w(px(760.)).max_w_full()
                            // 头部与表单统一限宽对齐
                            .child(
                                h_flex().items_start().justify_between()
                                    .child(
                                        v_flex().gap_0p5()
                                            .child(Label::new("新建应用").text_xl().font_weight(FontWeight::SEMIBOLD))
                                            .child(Label::new("选择存储配置与模式，创建后即可发布更新").text_sm().text_color(theme.muted_foreground))
                                    )
                            )
                            .child(Self::quiet_note(
                                Some("创建后自动生成默认配置"),
                                "随后可在「软件更新」中选择 .iec / .apk 并发布；存储凭证在「存储配置」中维护。",
                                cx,
                            ))
                            // 卡片 1：应用信息 + 模式联动轻量 hint
                            .child(Self::section(IconName::Box, "应用信息", "名称用于本地识别，存储配置决定文件传到哪个桶",
                                v_flex().gap_2()
                                    .child(base_form)
                                    .child(
                                        h_flex().gap_2().items_center()
                                            .child(Icon::new(IconName::Info).size(px(13.)).text_color(theme.muted_foreground))
                                            .child(Label::new(mode_hint).text_xs().text_color(theme.muted_foreground))
                                    ),
                                cx,
                            ))
                            // 卡片 2：安装包 + 底部操作行
                            .child(Self::section(IconName::Package, "安装包（可选）", "创建时可不选，随后在「软件更新」页选择",
                                v_flex().gap_4()
                                    .child(Form::new().columns(2)
                                        .child(Field::new().label("本地 .iec").description("可选，可浏览或拖入 .iec 文件").child(
                                            Self::drop_target(
                                                h_flex().gap_3().items_center().rounded_lg()
                                                    .border_1().border_color(theme.border).bg(theme.input).p_2()
                                                    .child(div().w(px(34.)).h(px(34.)).rounded_lg()
                                                        .bg(theme.muted).border_1().border_color(theme.border)
                                                        .child(h_flex().size_full().items_center().justify_center()
                                                            .child(Icon::new(IconName::File).size(px(16.)).text_color(theme.muted_foreground))))
                                                    .child(Input::new(&self.inputs.new_hot).appearance(false).flex_1().min_w_0())
                                                    .child(Button::new("pick-new-hot").label("浏览").on_click(cx.listener(|this, _, window, cx| {
                                                        this.pick_file_into(PickSlot::NewHot, window, cx);
                                                    }))),
                                                PickSlot::NewHot, cx,
                                            ),
                                        ))
                                        .child(Field::new().label("本地 .apk").description("可选，完整安装包，可拖入 .apk 文件").child(
                                            Self::drop_target(
                                                h_flex().gap_3().items_center().rounded_lg()
                                                    .border_1().border_color(theme.border).bg(theme.input).p_2()
                                                    .child(div().w(px(34.)).h(px(34.)).rounded_lg()
                                                        .bg(theme.muted).border_1().border_color(theme.border)
                                                        .child(h_flex().size_full().items_center().justify_center()
                                                            .child(Icon::new(IconName::Package).size(px(16.)).text_color(theme.muted_foreground))))
                                                    .child(Input::new(&self.inputs.new_force).appearance(false).flex_1().min_w_0())
                                                    .child(Button::new("pick-new-force").label("浏览").on_click(cx.listener(|this, _, window, cx| {
                                                        this.pick_file_into(PickSlot::NewForce, window, cx);
                                                    }))),
                                                PickSlot::NewForce, cx,
                                            ),
                                        )))
                                    .child(
                                        h_flex().gap_2().items_center().justify_end()
                                            .border_t_1().border_color(theme.border).pt_4()
                                            .child(Button::new("cancel-new").label("取消")
                                                .on_click(cx.listener(|this, _, _, cx| { this.tab = 0; cx.notify(); })))
                                            .child(Button::new("create-app").primary().label("创建应用").icon(IconName::Check)
                                                .on_click(cx.listener(|this, _, w, cx| this.create_app(w, cx))))
                                    ),
                                cx,
                            ))
                            // 三步引导
                            .child(steps)
                        ))
                    )
    }

    fn render_profiles(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let profiles = self.profiles.clone();
        let editing = self.editing_id;

        let sidebar = v_flex()
            .w(px(288.)).min_w(px(250.)).h_full().gap_2()
            .child(
                h_flex().items_center().justify_between().px_1()
                    .child(Label::new("存储配置").text_sm().text_color(theme.muted_foreground))
                    .child(
                        div().rounded_full().bg(theme.muted).border_1().border_color(theme.border)
                            .px_2().py_0p5()
                            .child(Label::new(format!("{}", profiles.len())).text_xs().text_color(theme.muted_foreground))
                    )
            )
            .child(
                div().flex_1().min_h_0().rounded_lg().border_1().border_color(theme.border).bg(theme.muted)
                    .p_2().overflow_y_scrollbar()
                    .child(v_flex().gap_1().children(profiles.into_iter().map(|p| {
                        let id = p.id;
                        let active = id == editing;
                        let label = format!("{}   ·   {}", p.name, p.bucket);
                        h_flex().gap_1().items_center().w_full()
                            .child(
                                Button::new(SharedString::from(format!("profile-{}", id)))
                                    .label(label).ghost().selected(active).flex_1().min_w_0()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_profile_for_edit(id, window, cx);
                                    }))
                            )
                            .child(
                                Button::new(SharedString::from(format!("del-profile-{}", id)))
                                    .icon(IconName::Trash).ghost().compact()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.delete_profile_by_id(id, window, cx);
                                    }))
                            )
                    })))
            );

        // 引用关系：哪些应用正在用这份配置
        let referenced: Vec<String> = self.apps.iter()
            .filter(|a| a.profile_id == editing)
            .map(|a| a.name.clone())
            .collect();

        let (conn_text, conn_color) = if Self::profile_ready(&self.profiles.iter()
            .find(|p| p.id == editing).cloned().unwrap_or_default())
        {
            ("凭证已就绪".to_string(), theme.success)
        } else {
            ("凭证待完善".to_string(), theme.warning)
        };

        // 右侧栏三张 info-card（规格 §3.4）
        let ref_card = v_flex().gap_2()
            .child(h_flex().gap_2().items_center().child(Icon::new(IconName::Boxes).size(px(15.)).text_color(theme.muted_foreground))
                .child(Label::new("引用关系").text_sm().font_weight(FontWeight::SEMIBOLD)))
            .child(if referenced.is_empty() {
                Label::new("当前没有应用引用此配置").text_xs().text_color(theme.muted_foreground).into_any_element()
            } else {
                v_flex().gap_2().children(referenced.iter().map(|name| {
                    v_flex().gap_0p5()
                        .child(h_flex().gap_2().items_center()
                            .child(Icon::new(IconName::Box).size(px(14.)).text_color(theme.muted_foreground))
                            .child(Label::new(name.clone()).text_sm().font_weight(FontWeight::MEDIUM))
                            .child(div().rounded_full().border_1().border_color(theme.warning.alpha(0.35))
                                .bg(theme.warning.alpha(0.12)).px_2().py_0p5()
                                .child(Label::new("引用中").text_xs().text_color(theme.warning)))
                        )
                        .child(Label::new("使用该配置").text_xs().text_color(theme.muted_foreground))
                        .into_any_element()
                })).into_any_element()
            })
            .child(Label::new("一个配置可被多个应用共用（前缀隔离）；一个应用只用一个配置。")
                .text_xs().text_color(theme.muted_foreground));

        let provider_name = if self.editing_provider == Provider::Aliyun { "阿里云 OSS" } else { "腾讯云 COS" };
        let region_val = Self::val(&self.inputs.region, cx);
        let bucket_val = Self::val(&self.inputs.bucket, cx);
        let kv = |k: &str, v: String, warn: bool| {
            h_flex().items_center().justify_between()
                .child(Label::new(k).text_xs().text_color(theme.muted_foreground))
                .child(Label::new(v).text_xs().font_weight(FontWeight::MEDIUM)
                    .text_color(if warn { theme.warning } else { theme.foreground }))
        };
        let conn_card = v_flex().gap_2()
            .child(h_flex().gap_2().items_center().child(Icon::new(IconName::CircleCheck).size(px(15.)).text_color(theme.muted_foreground))
                .child(Label::new("连接状态").text_sm().font_weight(FontWeight::SEMIBOLD)))
            .child(kv("服务商", provider_name.into(), false))
            .child(kv("地域", if region_val.trim().is_empty() { "未填写".into() } else { region_val }, false))
            .child(kv("存储桶", if bucket_val.trim().is_empty() { "未填写".into() } else { bucket_val }, false))
            .child(kv("凭证", conn_text.clone(), conn_color == theme.warning))
            .child(Button::new("test-conn").label("测试连接").icon(IconName::RefreshCw)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.test_connection(window, cx);
                })));

        let info_card = v_flex().gap_2()
            .child(h_flex().gap_2().items_center().child(Icon::new(IconName::Info).size(px(15.)).text_color(theme.muted_foreground))
                .child(Label::new("配置说明").text_sm().font_weight(FontWeight::SEMIBOLD)))
            .child(Label::new(if referenced.is_empty() {
                "当前配置未被任何应用引用，可以直接删除或修改。".into()
            } else {
                format!("「{}」被应用 {} 引用，因此不能删除；如需移除，请先在软件更新中把该应用切换到其他配置。",
                    Self::val(&self.inputs.profile_name, cx), referenced.join("、"))
            }).text_xs().text_color(theme.muted_foreground));

        h_flex().items_stretch().size_full().gap_4()
            .child(sidebar)
            .child(
                v_flex().flex_1().min_w_0().h_full().gap_3()
                    .child(Label::new("编辑配置").text_xl().font_weight(FontWeight::SEMIBOLD))
                    .child(
                        div().flex_1().min_h_0().pr_2().overflow_y_scrollbar()
                            .child(
                                h_flex().gap_4().items_start()
                                    // 主表单 1fr
                                    .child(v_flex().flex_1().min_w_0().gap_4()
                                        .child(Self::section(IconName::FileText, "基本信息", "配置名称与云服务商",
                                            Form::new().columns(2)
                                                .child(Field::new().label("配置名称").child(Input::new(&self.inputs.profile_name)))
                                                .child(Field::new().label("服务商").child(
                                                    h_flex().gap_1().p_1().rounded_lg()
                                                        .bg(theme.input).border_1().border_color(theme.border)
                                                        .child(
                                                            div().flex_1().rounded(px(7.))
                                                                .bg(if self.editing_provider == Provider::Aliyun { theme.muted } else { theme.transparent })
                                                                .border_1().border_color(if self.editing_provider == Provider::Aliyun { theme.border } else { theme.transparent })
                                                                .child(Button::new("provider-aliyun").label("阿里云 OSS").ghost().compact().w_full()
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.editing_provider = Provider::Aliyun;
                                                                        cx.notify();
                                                                    })))
                                                        )
                                                        .child(
                                                            div().flex_1().rounded(px(7.))
                                                                .bg(if self.editing_provider == Provider::Tencent { theme.muted } else { theme.transparent })
                                                                .border_1().border_color(if self.editing_provider == Provider::Tencent { theme.border } else { theme.transparent })
                                                                .child(Button::new("provider-tencent").label("腾讯云 COS").ghost().compact().w_full()
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.editing_provider = Provider::Tencent;
                                                                        cx.notify();
                                                                    })))
                                                        )
                                                )),
                                            cx,
                                        ))
                                        .child(Self::section(IconName::Globe, "连接信息", "地域、存储桶与访问域名",
                                            Form::new().columns(2)
                                                .child(Field::new().label("地域 Region").description("OSS 如 oss-cn-shanghai，COS 如 ap-shanghai")
                                                    .child(Input::new(&self.inputs.region)))
                                                .child(Field::new().label("存储桶 Bucket").child(Input::new(&self.inputs.bucket)))
                                                .child(Field::new().label("自定义域名（可选）")
                                                    .description("填写后下载链接使用自定义域名")
                                                    .col_span(2)
                                                    .child(Input::new(&self.inputs.domain))),
                                            cx,
                                        ))
                                        .child(Self::section(IconName::KeyRound, "访问凭证", "仅保存在本机，不会上传到任何服务器",
                                            v_flex().gap_3()
                                                .child(Form::new().columns(2)
                                                    .child(Field::new().label("AccessKey ID").child(Input::new(&self.inputs.ak_id)))
                                                    .child(Field::new().label("AccessKey Secret").child(Input::new(&self.inputs.ak_secret)))
                                                )
                                                .child(Self::quiet_note(
                                                    None,
                                                    "密钥仅写入本机 config.json；建议使用仅授权该 Bucket 的子账号 AccessKey，避免使用主账号密钥。",
                                                    cx,
                                                )),
                                            cx,
                                        ))
                                    )
                                    // 右侧栏 250px
                                    .child(v_flex().w(px(250.)).flex_shrink_0().gap_3()
                                        .child(div().rounded_lg().border_1().border_color(theme.border).bg(theme.muted).p_4().child(ref_card))
                                        .child(div().rounded_lg().border_1().border_color(theme.border).bg(theme.muted).p_4().child(conn_card))
                                        .child(div().rounded_lg().border_1().border_color(theme.border).bg(theme.muted).p_4().child(info_card))
                                    )
                            )
                    )
                    // 固定底部操作栏：配置列表选中后无需翻页即可删除/保存
                    .child(
                        h_flex().gap_2().items_center().justify_between()
                            .border_t_1().border_color(theme.border).bg(theme.background)
                            .px_6().py_3()
                            .child(Button::new("add-profile").ghost().label("＋ 新建配置")
                                .on_click(cx.listener(|this, _, w, cx| this.add_profile(w, cx))))
                            .child(h_flex().gap_2().items_center()
                                .child(Button::new("cancel-profile").label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| { this.tab = 0; cx.notify(); })))
                                .child(Button::new("save-profile").primary().label("保存配置").icon(IconName::Save)
                                    .on_click(cx.listener(|this, _, w, cx| this.save_profile(w, cx)))))
                    )
            )
    }

    fn render_about(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let badge = |t: &str| {
            div().rounded_full().border_1().border_color(theme.border).bg(theme.input)
                .px_3().py_0p5()
                .child(Label::new(t).text_xs().text_color(theme.muted_foreground))
                .into_any_element()
        };
        let code_row = |name: &str, desc: &str| {
            h_flex().gap_2().items_center().rounded_lg()
                .border_1().border_color(theme.border).bg(theme.input).px_3().py_2()
                .child(Icon::new(IconName::FileText).size(px(14.)).text_color(theme.muted_foreground))
                .child(Label::new(name).text_sm().font_weight(FontWeight::MEDIUM))
                .child(Label::new(desc).text_xs().text_color(theme.muted_foreground))
                .into_any_element()
        };
        v_flex().size_full().gap_4()
            .child(
                div().flex_1().min_h_0().pr_2().overflow_y_scrollbar()
                    .child(h_flex().w_full().justify_center()
                        .child(v_flex().gap_4().w(px(1080.)).max_w_full()
                        // 品牌 Hero（规格 §3.5）
                        .child(
                            div().rounded_lg().border_1().border_color(theme.border)
                                .bg(theme.muted)
                                .p_6()
                                .child(
                                    h_flex().items_center().gap_5()
                                        .child(
                                            img("ui/brand.png")
                                                .w(px(64.)).h(px(64.)).flex_shrink_0()
                                                .object_fit(ObjectFit::Contain)
                                        )
                                        .child(
                                            v_flex().flex_1().min_w_0().gap_2()
                                                .child(h_flex().items_center().gap_3()
                                                    .child(Label::new("EC 热更新 · Rust 版").text_2xl().font_weight(FontWeight::SEMIBOLD))
                                                    .child(div().rounded(px(6.)).border_1().border_color(theme.border)
                                                        .bg(theme.input).px_2().py_0p5()
                                                        .child(Label::new("v0.1.0").text_xs().text_color(theme.muted_foreground)))
                                                )
                                                .child(Label::new("客户端原生协议 · MD5 · 阿里云 OSS / 腾讯云 COS")
                                                    .text_sm().text_color(theme.muted_foreground))
                                                .child(h_flex().gap_2().mt_1().children(
                                                    ["Rust", "gpui-kit", "GPUI", "Apache-2.0"].into_iter().map(badge)
                                                ))
                                        )
                                        .child(
                                            h_flex().gap_2().items_center()
                                                .child(
                                                    Button::new("server-repo").label("服务器版").icon(IconName::ExternalLink)
                                                        .tooltip("Rust 热更新服务端 · Gitee 仓库")
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            let ok = open_target(SERVER_REPO_URL);
                                                            let msg = if ok { "已打开服务器版仓库" } else { "无法打开浏览器" };
                                                            this.finish_msg(msg, ok, window, cx);
                                                        }))
                                                )
                                                .child(
                                                    Button::new("docs").primary().label("使用文档").icon(IconName::FileText)
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            let base = this.base.clone();
                                                            let ok = open_document(&base);
                                                            let msg = if ok {
                                                                "已打开本软件使用文档".to_string()
                                                            } else {
                                                                "找不到 USAGE.html，请确认文档与程序在同一目录".to_string()
                                                            };
                                                            this.finish_msg(msg, ok, window, cx);
                                                        }))
                                                )
                                        )
                                )
                        )
                        // 四宫格（2 列）
                        .child(
                            div().grid().grid_cols(2).gap_4()
                                .child(Self::section(IconName::FileText, "协议文件", "上传到存储桶根目录，客户端按裸直链读取",
                                    v_flex().gap_2().children([
                                        code_row("update.json", "热更清单：下载链接 / 版本 / MD5 / 超时"),
                                        code_row("update_app.json", "完整包清单"),
                                        code_row("updateLog.txt", "更新说明文本"),
                                    ]), cx,
                                ))
                                .child(Self::section(IconName::Database, "本地数据", "全部落在本机，不上传任何服务器",
                                    v_flex().gap_2()
                                        .child(Label::new("config.json 存储多个存储配置（地域 / 桶 / AccessKey）；apps.db 存储应用及其引用的配置、版本与发布记录。")
                                            .text_sm().text_color(theme.muted_foreground))
                                        .child(code_row("config.json", "存储配置"))
                                        .child(code_row("apps.db", "应用数据")), cx,
                                ))
                                .child(Self::section(IconName::Link, "灵活对应", "一个配置可被多个应用共用（前缀隔离）；一个应用只用一个配置",
                                    v_flex().gap_2()
                                        .child(Label::new("多应用共用一个桶时，建议为每个应用设置独立远端前缀。").text_sm())
                                        .child(Label::new("配置可复用 · 前缀隔离 · 一应用一配置").text_xs().text_color(theme.muted_foreground)), cx,
                                ))
                                .child(Self::section(IconName::Zap, "构建说明", "stable Rust · Windows / macOS / Linux · GPU 渲染",
                                    v_flex().gap_3()
                                        .child(Label::new("基于 gpui-kit 构建；已修补 unstable std API 以适配 stable Rust。").text_sm())
                                        .child(h_flex().gap_2().flex_wrap().children([
                                            badge("stable Rust"), badge("Windows / macOS / Linux"), badge("GPU 渲染")
                                        ])), cx,
                                ))
                            )
                        .child(Label::new("钧界编程工作室 · Apache-2.0").text_xs().text_color(theme.muted_foreground))
                        )
                    )
                )
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tab = self.tab;

        let tab_item = |id: &'static str, idx: usize, icon: IconName, label: &'static str,
                        cx: &mut Context<Self>| {
            let active = tab == idx;
            let fg = if active { theme.foreground } else { theme.muted_foreground };
            div().id(id)
                .h(px(28.)).px_3().rounded(px(7.))
                .bg(if active { theme.muted } else { theme.transparent })
                .border_1().border_color(if active { theme.border } else { theme.transparent })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = idx;
                    cx.notify();
                }))
                .child(
                    h_flex().gap_1p5().items_center().h_full()
                        .child(Icon::new(icon).size(px(14.)).text_color(fg))
                        .child(Label::new(label).text_sm()
                            .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                            .text_color(fg))
                )
        };
        let tab_seg = h_flex().gap_1().p_1().rounded_lg()
            .bg(theme.input).border_1().border_color(theme.border)
            .child(tab_item("tab-0", 0, IconName::Upload, TABS[0], cx))
            .child(tab_item("tab-1", 1, IconName::Plus, TABS[1], cx))
            .child(tab_item("tab-2", 2, IconName::Database, TABS[2], cx))
            .child(tab_item("tab-3", 3, IconName::Info, TABS[3], cx));

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            // ── 顶栏：品牌 + 分段页签 + 功能图标，一体化 ─────────────
            .child(
                v_flex()
                    .child(
                        h_flex().items_center().gap_4().px_6().py_3()
                            .child(
                                img("ui/brand.png")
                                    .w(px(34.)).h(px(34.))
                                    .object_fit(ObjectFit::Contain)
                            )
                            .child(
                                v_flex().gap_0p5()
                                    .child(Label::new("EC 热更新").text_base().font_weight(FontWeight::SEMIBOLD))
                                    .child(Label::new("热更包发布管理 · OSS / COS").text_xs().text_color(theme.muted_foreground))
                            )
                            .child(div().flex_1())
                            .child(tab_seg)
                            .child(div().flex_1())
                            // 主题/设置图标按钮：主题切换真实生效并写入 ui.json
                            .child(
                                h_flex().gap_1()
                                    .child(
                                        Button::new("theme-toggle")
                                            .icon(if self.dark { IconName::Sun } else { IconName::Moon })
                                            .ghost().compact()
                                            .tooltip(if self.dark { "切换到日间模式" } else { "切换到暗色模式" })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.dark = !this.dark;
                                                let dark = this.dark;
                                                let base = this.base.clone();
                                                Theme::change(
                                                    if dark { ThemeMode::Dark } else { ThemeMode::Light },
                                                    None, cx,
                                                );
                                                apply_palette(dark, cx);
                                                let _ = config::save_dark(&base, dark);
                                                this.show_toast(
                                                    if dark { "已切换到暗色模式" } else { "已切换到日间模式" },
                                                    true, window, cx,
                                                );
                                            }))
                                    )
                                    .child(
                                        Button::new("open-settings")
                                            .icon(IconName::Settings).ghost().compact()
                                            .tooltip("存储配置")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.tab = 2;
                                                cx.notify();
                                            }))
                                    )
                            )
                            // 头像：点击进关于页（用 Button 才有真实点击态）
                            .child(
                                Button::new("avatar")
                                    .label("钧").ghost().compact().rounded_full()
                                    .tooltip("关于")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tab = 3;
                                        cx.notify();
                                    }))
                            )
                    )
                    .child(div().h(px(1.)).bg(theme.border))
            )
            // ── 主体 ────────────────────────────────────────────────
            .child(
                div().flex_1().min_h_0().px_6().py_4()
                    .child(match tab {
                        0 => self.render_software(window, cx).into_any_element(),
                        1 => self.render_new_app(window, cx).into_any_element(),
                        2 => self.render_profiles(window, cx).into_any_element(),
                        _ => self.render_about(window, cx).into_any_element(),
                    })
            )
            // 底部居中浮动 Toast（不占布局，3 秒自动消失）
            .child(
                {
                    let toast = self.toast.clone();
                    let bounds = window.bounds();
                    anchored()
                        .anchor(Anchor::BottomCenter)
                        .position(point(bounds.size.width / 2., bounds.size.height - px(44.)))
                        .child(if let Some(t) = toast {
                            let dot = if t.ok { theme.success } else { theme.danger };
                            h_flex().gap_2().items_center().rounded_lg()
                                .border_1().border_color(theme.border)
                                .bg(theme.muted).px_4().py_2()
                                .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(dot))
                                .child(Label::new(t.text).text_xs().text_color(theme.foreground))
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                }
            )
    }
}

/// 自有品牌资源 + gpui-kit 全量 Lucide 图标。
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if path == "ui/brand.png" {
            return Ok(Some(std::borrow::Cow::Borrowed(include_bytes!("../../assets/icon.png"))));
        }
        assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut list = assets::AllAssets.list(path)?;
        if "ui/brand.png".starts_with(path) {
            list.push("ui/brand.png".into());
        }
        Ok(list)
    }
}

pub fn run() {
    // 默认 Assets 只嵌入组件子集图标，Box/Package/Database 等枚举存在但 SVG
    // 未打包，运行时渲染为空白方块。AllAssets 嵌入完整 Lucide 图标目录。
    application()
        .with_assets(AppAssets)
        .run(|cx| {
            init(cx);
            let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let dark = config::load_dark(&base);
            Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
            apply_palette(dark, cx);
            open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1280.), px(880.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| AppView::new(window, cx)),
            )
            .detach_and_log_err(cx);
        });
}
