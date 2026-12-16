use crate::application::browser;
use crate::application::vindu;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};
use wry::{Rect, WebView};

#[cfg(target_os = "linux")]
use winit::event_loop::ControlFlow;

/// 系统文件拖放事件：转发给页面（chat_ui 依据它上传附件）。
#[derive(Debug, Clone)]
pub enum DragDropKind {
    Enter,
    Leave,
    Drop,
}

/// 由其他线程（信号处理器轮询线程、后台更新线程、WebView 拖放处理器等）
/// 投递到事件循环的事件。
#[derive(Debug, Clone)]
pub enum UserEvent {
    /// 正常退出（SIGINT / SIGTERM / 控制台事件）。
    Exit,
    /// 自身已被 `dytes update` 更新，退出后重新启动新版本。
    Restart,
    /// 文件拖入 / 离开 / 落到 WebView，由 `user_event` 派发到页面。
    DragDrop {
        kind: DragDropKind,
        paths: Vec<std::path::PathBuf>,
    },
}

pub struct App {
    window: Option<Window>,
    webview: Option<WebView>,
    /// 事件循环代理：供 WebView 拖放处理器把文件事件投递回事件循环。
    proxy: EventLoopProxy<UserEvent>,
    /// 用户在更新完成前已经主动退出（关闭窗口 / 信号），此时不再重启。
    exit_requested: bool,
    /// 更新完成后需要拉起新进程。
    restart_requested: bool,
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            window: None,
            webview: None,
            proxy,
            exit_requested: false,
            restart_requested: false,
        }
    }

    /// 事件循环退出后是否需要重启自身（由 `main` 在清理完成后执行）。
    pub fn restart_requested(&self) -> bool {
        self.restart_requested
    }

    /// 把系统拖放事件以 `piksel:drag-drop` 自定义事件派发给页面。
    ///
    /// WebView2 的默认行为会把拖入的文件当作页面导航，导致 SPA 被替换；
    /// 由 Rust 侧接管后页面才能拿到真实本地路径并调用 ostfil 上传。
    fn forward_drag_drop(&self, kind: DragDropKind, paths: Vec<std::path::PathBuf>) {
        let Some(webview) = self.webview.as_ref() else {
            return;
        };
        let kind = match kind {
            DragDropKind::Enter => "enter",
            DragDropKind::Leave => "leave",
            DragDropKind::Drop => "drop",
        };
        let paths: Vec<String> = paths
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let detail = serde_json::json!({ "kind": kind, "paths": paths });
        let js = format!(
            "window.dispatchEvent(new CustomEvent('piksel:drag-drop', {{ detail: {detail} }}));"
        );
        if let Err(e) = webview.evaluate_script(&js) {
            eprintln!("派发拖放事件失败: {e}");
        }
    }

    fn render(&mut self, size: PhysicalSize<u32>) {
        let (Some(window), Some(webview)) = (self.window.as_ref(), self.webview.as_ref()) else {
            return;
        };
        let size = size.to_logical::<u32>(window.scale_factor());
        let new_bounds = Rect {
            position: LogicalPosition::new(0, 0).into(),
            size: LogicalSize::new(size.width, size.height).into(),
        };
        match webview.bounds() {
            Ok(current_bounds) => {
                if current_bounds != new_bounds {
                    let _ = webview.set_bounds(new_bounds);
                }
            }
            Err(_) => {
                let _ = webview.set_bounds(new_bounds);
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let window = match vindu::init_vindu(event_loop) {
            Ok(window) => window,
            Err(e) => {
                eprintln!("创建窗口失败: {e}");
                event_loop.exit();
                return;
            }
        };
        self.window = Some(window);

        let Some(window) = self.window.as_ref() else {
            return;
        };
        match browser::create_webview(window, self.proxy.clone()) {
            Ok(webview) => {
                self.webview = Some(webview);

                #[cfg(target_os = "linux")]
                {
                    // Linux GTK 下 WebView 初始化必须 pump GTK 事件一次，避免闪烁
                    while gtk::events_pending() {
                        gtk::main_iteration_do(false);
                    }
                }
            }
            Err(e) => {
                eprintln!("创建 WebView 失败: {e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if Some(id) != self.window.as_ref().map(|w| w.id()) {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                self.exit_requested = true;
                event_loop.exit();
            }

            WindowEvent::Resized(size) => {
                self.render(size);
            }

            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Exit => {
                self.exit_requested = true;
                event_loop.exit();
            }
            UserEvent::Restart => {
                // 用户已经在更新完成前关闭了窗口或按下了 Ctrl+C：尊重退出意图，
                // 不再把应用重新拉起来。
                if self.exit_requested {
                    return;
                }
                println!("Piksel 已更新，正在重启以加载新版本");
                self.restart_requested = true;
                event_loop.exit();
            }
            UserEvent::DragDrop { kind, paths } => {
                self.forward_drag_drop(kind, paths);
            }
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "linux")]
        {
            // GTK / WebKit 的事件需要定期泵送。用定时器驱动，而不是无条件
            // request_redraw：后者会让 RedrawRequested 始终为空的事件循环
            // 持续自旋，占满 CPU。
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            _event_loop.set_control_flow(ControlFlow::WaitUntil(
                std::time::Instant::now() + std::time::Duration::from_millis(16),
            ));
        }
    }
}
