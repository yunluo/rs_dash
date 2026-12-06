fn main() {
    // 把 assets/app.ico 嵌入 exe 资源（ID=1）：gpui-pre-windows 的窗口类/任务栏
    // 用 LoadImageW(GetModuleHandleW(None), PCWSTR(1), IMAGE_ICON, ...) 加载它，
    // 所以资源 ID 必须是 1。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/app.ico")
            .compile()
            .expect("嵌入应用图标失败");
    }
}
