# EasyClickUpdateOSS · EC 热更新存储版

基于 **Rust + gpui-kit** 的 Windows 桌面热更新发布端，直接对接 **阿里云 OSS** 与 **腾讯云 COS**，手写 V1（HMAC-SHA1）签名，不依赖厂商 SDK。

## 功能

- 存储配置：OSS / COS 双服务商，支持地域、桶名、AccessKey、自定义域名；「测试连接」真实只读探桶。
- 灵活映射：一个应用对应一个存储配置，或一个配置供多个应用共用；单应用模式（桶根目录）与多应用模式（独立远端前缀）。
- 发布流程：先传包（热更 `release.iec` / 完整包 `release.apk`）与 `updateLog.txt`，最后写清单，避免客户端拿到尚未上传的文件地址。
- 客户端清单：原生 7 字段 `download_url / version / dialog / msg / force / md5 / download_timeout`，版本号为纯整数，自动递增并写入 SQLite。
- 已发布产物：只读列出当前应用配置与前缀下的远端对象，显示文件名、完整公开下载链接、大小与修改时间，一键复制链接。
- 安全边界：**「删除本地应用」只删本机 `apps.db` 记录，绝不删除桶内文件**；远端产物需登录 OSS / COS 控制台自行清理。
- 界面：全中文，浅 / 暗双主题，拖入 `.iec` / `.apk` 文件，Release 为 Windows GUI 子系统（双击不弹命令行）。

## 界面预览

按「配置存储 → 新建应用 → 发布热更」三步使用，顶栏四个页签可在各功能间切换。

### 1. 存储配置

配置 OSS / COS 地域、桶名、AccessKey，右侧显示引用关系与连接状态，点击「测试连接」真实只读探桶。

![存储配置](res/存储配置.png)

### 2. 新建应用

填写应用名称、选择存储配置与单 / 多应用模式，可选填写本地 `.iec` / `.apk` 路径。

![新建应用](res/新建应用.png)

### 3. 软件更新

左侧应用列表显示最近发布版本号；选中应用后编辑路径、版本、更新说明与发布选项，下方为「已发布产物」只读直链列表。

![软件更新](res/软件更新.png)

### 关于

内置使用文档与服务器版入口，显示协议文件说明与本机数据位置。

![关于](res/关于.png)

## 权限要求

- 桶 ACL **必须开启公共读**，否则客户端无法匿名下载 `update.json` 与热更包。
- **禁止开启公共写**，写操作只通过 AK/SK 签名进行。
- AccessKey 需完成实名认证；凭证仅保存在本机 `config.json`，不会写入源码或上传。

## 编译

需要 Rust stable（edition 2024）：

```bash
cargo build --release
```

产物：`target/release/ec-hotupdate-rs.exe`。

`vendor/` 下是 `gpui`、`gpui-macros`、`gpui-pre-macros` 的本地补丁，用于让 gpui-kit 1.1.0 在 stable 工具链上编译（`Cargo.toml` 的 `[patch.crates-io]` 指向它们）。**请勿删除 vendor 目录**，否则 stable 下无法构建。

图标资源通过 `build.rs` + `embed-resource` 编进 exe，运行时无需额外图标文件；`USAGE.html` 需与 exe 放在同一目录，以便从「关于」页打开使用文档。

## 首次运行

程序在 exe 同目录自动生成：

- `config.json`：存储配置（含 AK/SK，本机私有）
- `apps.db`：应用列表与最近一次发布的版本号
- `ui.json`：浅 / 暗主题偏好

以上文件以及 `target/`、`*.exe`、`*.zip` 均已在 `.gitignore` 中排除，**本仓库不包含任何编译产物、本地配置或真实凭证**。

## 清单示例

`update.json`（热更）/ `update_app.json`（完整包）：

```json
{
  "download_url": "https://<bucket>.<region>.aliyuncs.com/release.iec",
  "version": "2",
  "dialog": true,
  "msg": "优化部分问题",
  "force": false,
  "md5": "e633266f68626819f3f5f60f21bb1569",
  "download_timeout": 600
}
```

## 使用文档

详细字段说明、操作步骤与常见问题见同目录 [USAGE.html](USAGE.html)。

## 版权与许可

Copyright © 2026 钧界编程工作室。保留所有权利。

本项目依据 [Apache License 2.0](LICENSE) 授权使用；`vendor/` 下第三方补丁保留其各自原有版权与许可声明。
