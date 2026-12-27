#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod application;
mod core;
mod platform;

use core::app::{App, UserEvent};
use core::pid::{self, PidManager};
use winit::event_loop::EventLoop;

fn main() {
    // 平台级初始化：Linux 下注册 X11 错误钩子，必须在任何 X11 / GLX 初始化之前。
    platform::init();

    if let Err(e) = run() {
        eprintln!("Piksel 启动失败: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    // 调试入口：列出所有 msedgewebview2.exe 进程及其命令行，用于验证残留清理。
    if std::env::args().any(|arg| arg == "--probe-webview2") {
        platform::probe_webview2();
        return Ok(());
    }

    let mut pid_mgr = PidManager::new();

    // 原子地获取单实例锁；失败说明已有实例在运行。
    if !pid_mgr.try_acquire()? {
        eprintln!("Error: Program is already running!");
        return Ok(());
    }

    // panic 会跳过下面的清理逻辑，用钩子兜底终止 cyctron、删除 PID 文件。
    pid::install_panic_hook();
    println!("Program started, pid: {}", std::process::id());

    // 单实例锁已到手，说明没有其他 Piksel 在运行；此时仍存在的同数据目录
    // WebView2 进程都是上次被强制结束留下的孤儿，先清掉再创建 WebView，
    // 避免它们占着用户数据目录把新实例卡成白屏。
    platform::cleanup_stale_webview2();

    // 事件循环内的 panic（例如 winit X11 输入法 focus 失败）会由 panic hook
    // 先清理一次；这里再捕获一层，保证 main 的清理路径一定执行，并返回明确的
    // 非零退出码，而不是让 panic 直接终止进程。
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_event_loop(&mut pid_mgr)
    }));

    let restart = match &result {
        Ok(Ok(flag)) => *flag,
        _ => false,
    };
    let result: Result<(), Box<dyn std::error::Error>> = match result {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("Piksel 事件循环异常退出".into()),
    };

    // 无论是正常退出、更新后重启还是初始化失败，都先回收 cyctron 并清理
    // PID 文件（释放单实例锁），再拉起新进程，否则新实例会被判定为重复启动。
    pid_mgr.stop_cyctron();
    pid_mgr.clean_pid();
    if restart {
        restart_self();
    }
    result
}

fn run_event_loop(pid_mgr: &mut PidManager) -> Result<bool, Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    {
        println!("Initializing ...");
        gtk::init().map_err(|e| format!("Failed to init GTK: {e}"))?;
    }

    // 全局 dytes 缺失时提示安装；必须在 GTK 初始化之后调用（Linux 提示框依赖 GTK）。
    core::dytes::ensure_installed();

    // 更新完成后重启会带上该变量，跳过一次自动更新检查，避免更新/重启循环。
    // dytes 回调重新拉起时带 `--restarted` 参数，同样跳过一次检查。
    let restarted_arg = std::env::args().any(|arg| arg == "--restarted");
    let skip_update = std::env::var_os("PIKSEL_RESTARTED").is_some() || restarted_arg;
    if std::env::var_os("PIKSEL_RESTARTED").is_some() {
        std::env::remove_var("PIKSEL_RESTARTED");
    }

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    // SIGINT / SIGTERM / Windows 控制台事件通过 proxy 投递到事件循环，
    // 让 Ctrl+C、kill 都能走正常的退出清理路径。
    pid::setup_exit_handler(event_loop.create_proxy());

    let mut app = App::new(event_loop.create_proxy());

    // 启动 cyctron 并托管；失败只记录日志，窗口仍会打开以便显示错误。
    if let Err(e) = pid_mgr.start_cyctron() {
        eprintln!("Failed to start cyctron: {}", e);
    }

    // 更新不阻塞窗口创建：放到后台线程，失败只记录日志。自身被更新后会
    // 通过 proxy 投递 `UserEvent::Restart`，由下面的事件循环退出并重启。
    if !skip_update {
        core::dytes::spawn_background_update(event_loop.create_proxy());
    }

    event_loop.run_app(&mut app)?;

    println!("Cleanup completed");
    Ok(app.restart_requested())
}

/// 用当前可执行文件启动新版本。
///
/// 调用前必须已经停止 cyctron 并释放单实例锁。Unix 下直接 `exec` 原地替换
/// 进程；Windows 下启动子进程后由旧进程正常退出。
fn restart_self() {
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("重启失败：无法定位当前可执行文件: {e}");
            return;
        }
    };

    let mut cmd = std::process::Command::new(&exe);
    cmd.args(std::env::args_os().skip(1));
    // 新进程跳过本次自动更新检查。
    cmd.env("PIKSEL_RESTARTED", "1");

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = cmd.exec();
        eprintln!("重启失败: {error}");
    }

    #[cfg(windows)]
    match cmd.spawn() {
        Ok(_) => println!("已启动新版本: {}", exe.display()),
        Err(e) => eprintln!("重启失败: {e}"),
    }
}
