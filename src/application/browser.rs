use winit::window::Window;
use wry::{WebView, WebViewBuilder};

pub fn create_webview(window: &Window) -> Result<WebView, String> {
    // 发布版不启用 devtools；页面开发与调试请在独立的开发应用中进行。
    // 注入桌面标识，并屏蔽 WebView 默认的右键浏览器菜单（刷新 / 后退 / 打印等），
    // 右键交互统一交由 Web 层自行实现。
    let mut builder = WebViewBuilder::new()
        .with_initialization_script("window.Piksel_DESKTOP = true;")
        .with_initialization_script(
            "window.addEventListener('contextmenu', function (e) { e.preventDefault(); });",
        );

    #[cfg(target_os = "windows")]
    {
        use wry::WebViewBuilderExtWindows;
        builder = builder.with_default_context_menus(false);
    }

    let url = url::Url::parse("http://127.0.0.1:44944")
        .map_err(|e| format!("无效的 WebView URL: {e}"))?;

    builder
        .with_url(url)
        .build(window)
        .map_err(|e| format!("WebView 构建失败: {e}"))
}
