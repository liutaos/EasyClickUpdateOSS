fn main() {
    // 将钧界 logo 打包为 Windows 可执行文件图标（标题栏/任务栏/资源管理器）。
    #[cfg(target_os = "windows")]
    embed_resource::compile("assets/icon.rc", embed_resource::NONE);
}
