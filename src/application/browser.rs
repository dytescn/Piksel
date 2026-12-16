use winit::event_loop::EventLoopProxy;
use winit::window::Window;
use wry::{DragDropEvent, WebView, WebViewBuilder};

use crate::core::app::{DragDropKind, UserEvent};

/// 创建 WebView：注入桌面标识、屏蔽右键默认菜单，并把系统文件拖放转发给页面。
///
/// Windows 下 WebView2 默认会把拖入的文件当作页面导航（离开 SPA）；交由 wry 的
/// 拖放处理器接管后，由 Rust 侧拿到真实的本地文件路径，再以
/// `piksel:drag-drop` 自定义事件派发给页面。
pub fn create_webview(
    window: &Window,
    proxy: EventLoopProxy<UserEvent>,
) -> Result<WebView, String> {
    // 发布版不启用 devtools；页面开发与调试请在独立的开发应用中进行。
    // 注入桌面标识，并屏蔽 WebView 默认的右键浏览器菜单（刷新 / 后退 / 打印等），
    // 右键交互统一交由 Web 层自行实现。
    let mut builder = WebViewBuilder::new()
        .with_initialization_script("window.Piksel_DESKTOP = true;")
        .with_initialization_script(
            "window.addEventListener('contextmenu', function (e) { e.preventDefault(); });",
        )
        .with_drag_drop_handler(move |event| {
            // Over 事件频率过高且页面无需感知位置，不转发；其余事件交给页面做高亮 / 上传。
            let (kind, paths) = match &event {
                DragDropEvent::Enter { paths, .. } => (DragDropKind::Enter, paths.clone()),
                DragDropEvent::Leave => (DragDropKind::Leave, Vec::new()),
                DragDropEvent::Drop { paths, .. } => (DragDropKind::Drop, paths.clone()),
                _ => return true,
            };
            let _ = proxy.send_event(UserEvent::DragDrop { kind, paths });
            // 返回 true 阻止 WebView 默认行为（直接用文件导航页面）。
            true
        });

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
