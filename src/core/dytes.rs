//! 全局 `dytes` 命令行的定位、更新调用与安装提示。
//!
//! dytes 不再作为 Piksel 的安装依赖（`dytes.json` 的 `dependencies-core` 中已移除），
//! 启动更新直接调用 PATH 中的全局 `dytes` 命令。未安装时在启动阶段弹出提示，
//! 用户确认后执行官方安装脚本。

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use winit::event_loop::EventLoopProxy;

use crate::core::app::UserEvent;
use crate::core::paths;
use crate::platform;

/// 官方安装命令，用于提示与失败后的手动指引。
#[cfg(windows)]
const INSTALL_COMMAND: &str = "irm https://www.dytes.cn/install.ps1 | iex";
#[cfg(not(windows))]
const INSTALL_COMMAND: &str = "curl -fsSL https://www.dytes.cn/install.sh | sh";

/// 全局安装目录中可能出现的命令文件名。
#[cfg(windows)]
const CANDIDATES: &[&str] = &["dytes.exe", "dytes.cmd", "dytes.bat", "dytes"];
#[cfg(not(windows))]
const CANDIDATES: &[&str] = &["dytes"];

/// 查找全局 dytes 命令的绝对路径。
///
/// 先按 PATH 查找；安装脚本刚写入 PATH 时当前进程可能还看不到，因此再回退到
/// 安装脚本的默认目录（Windows `%LOCALAPPDATA%\dytes\bin`，Unix `~/.local/bin`）。
pub fn find_global() -> Option<PathBuf> {
    find_in_path().or_else(find_in_install_dir)
}

fn find_in_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        // 空目录项（如 `:/bin`）会解析为当前目录，忽略以免误匹配。
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| first_existing(&dir))
}

fn find_in_install_dir() -> Option<PathBuf> {
    install_dir().and_then(|dir| first_existing(&dir))
}

/// 安装脚本的默认目录，可用 `DYTES_INSTALL_DIR` 覆盖。
fn install_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("DYTES_INSTALL_DIR") {
        return Some(PathBuf::from(dir));
    }

    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("dytes").join("bin"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|dir| PathBuf::from(dir).join(".local").join("bin"))
    }
}

fn first_existing(dir: &Path) -> Option<PathBuf> {
    CANDIDATES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// 启动阶段确保全局 dytes 可用：缺失时提示用户下载安装。
///
/// 必须在 GTK 初始化之后、创建窗口之前调用（Linux 的提示框依赖 GTK）。
pub fn ensure_installed() {
    if find_global().is_some() {
        return;
    }

    let message = format!(
        "Piksel 使用全局 dytes 命令检查并安装更新，但当前未检测到 dytes。\n\n\
         是否现在下载并安装 dytes？\n\n\
         安装方式：{INSTALL_COMMAND}"
    );
    if !platform::prompt_yes_no(&message) {
        eprintln!("未检测到全局 dytes，已跳过启动更新。");
        return;
    }

    match install() {
        Ok(()) if find_global().is_some() => {
            platform::show_message("dytes 安装完成。");
        }
        Ok(()) => {
            platform::show_message(
                "dytes 已安装，但当前 PATH 中仍找不到该命令。\n\n\
                 请重新登录系统，或把 dytes 安装目录加入 PATH 后重新启动 Piksel。",
            );
        }
        Err(e) => {
            platform::show_message(&format!(
                "dytes 安装失败：{e}\n\n可手动执行：\n{INSTALL_COMMAND}"
            ));
        }
    }
}

/// 执行官方安装脚本。Windows 下弹出独立控制台窗口，便于查看下载进度。
fn install() -> io::Result<()> {
    #[cfg(windows)]
    {
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let status = Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                INSTALL_COMMAND,
            ])
            .creation_flags(CREATE_NEW_CONSOLE)
            .status()?;
        check_status(status)
    }

    #[cfg(not(windows))]
    {
        let status = Command::new("sh").args(["-c", INSTALL_COMMAND]).status()?;
        check_status(status)
    }
}

fn check_status(status: std::process::ExitStatus) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("安装脚本退出码 {status}")))
    }
}

/// 是否存在需要更新的项目。
///
/// 首次执行 `dytes update --check --json`（只读），据此决定要不要打开图形
/// 更新窗口：依赖已经最新时不再每次启动都弹窗。检查结果里的 `dytes` CLI
/// 自身不在项目依赖范围内（1.1.38 起已从 `dependencies-core` 移除），需要
/// 用 `dytes self-update` 升级，因此这里把它排除。
fn has_project_updates(exe: &Path) -> bool {
    let mut cmd = Command::new(exe);
    cmd.args(["update", "--check", "--json"])
        // dytes 按当前目录下的 dytes.json 判断被更新的应用。
        .current_dir(paths::app_dir());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = match cmd.output() {
        Ok(output) => output,
        Err(e) => {
            eprintln!("启动更新检查失败: {e}");
            return false;
        }
    };

    // 输出是「单行 JSON + 可读提示」，取第一行以 `{` 开头的内容。
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|line| line.trim_start().starts_with('{'))
        .map(str::to_owned);

    let Some(line) = line else {
        // 没有可解析输出时退回退出码：4 表示有可用更新。
        return output.status.code() == Some(4);
    };
    let Ok(report) = serde_json::from_str::<serde_json::Value>(&line) else {
        return output.status.code() == Some(4);
    };

    report
        .get("updates")
        .and_then(|value| value.as_array())
        .map(|updates| {
            updates.iter().any(|item| {
                let needed = item
                    .get("needs_update")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                let is_dytes_cli = item.get("type").and_then(|value| value.as_str())
                    == Some("core")
                    && item.get("name").and_then(|value| value.as_str()) == Some("dytes");
                needed && !is_dytes_cli
            })
        })
        .unwrap_or(false)
}

/// 更新前的本地状态快照。
///
/// `dytes update` 更新 Piksel 自身时会同时替换可执行文件并写回 `dytes.json`
/// 的 `version`。任意一项变化都说明当前进程运行的已经是旧版本。
#[derive(Debug, PartialEq, Eq)]
struct LocalSnapshot {
    version: Option<String>,
    exe_len: Option<u64>,
    exe_modified: Option<SystemTime>,
}

impl LocalSnapshot {
    fn capture() -> Self {
        let version = std::fs::read_to_string(paths::app_dir().join("dytes.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("version")
                    .and_then(|version| version.as_str())
                    .map(str::to_owned)
            });

        let exe = std::env::current_exe()
            .ok()
            .and_then(|path| std::fs::metadata(path).ok());

        Self {
            version,
            exe_len: exe.as_ref().map(|meta| meta.len()),
            exe_modified: exe.and_then(|meta| meta.modified().ok()),
        }
    }
}

/// 后台检查更新，仅在确有更新时打开 `dytes update --gui` 图形窗口。
///
/// 更新完成后比较更新前后的本地状态；若 Piksel 自身被替换，则通过
/// `EventLoopProxy` 通知事件循环退出并重启，避免继续运行旧版本。
/// 更新失败、dytes 缺失或检查失败都只记录日志，不阻塞 Piksel 启动。
/// 读取应用目录 dytes.json 的 `auto_update`（缺省 true，与 dytes 保持一致）。
fn auto_update_enabled() -> bool {
    let path = paths::app_dir().join("dytes.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return true;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return true;
    };
    value
        .get("auto_update")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

pub fn spawn_background_update(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        // 遵守应用配置的 auto_update=false，启动时不再执行更新检查/打开更新窗口。
        if !auto_update_enabled() {
            println!("auto_update=false，跳过启动更新检查");
            return;
        }

        let Some(exe) = find_global() else {
            eprintln!("未检测到全局 dytes，跳过启动更新");
            return;
        };

        if !has_project_updates(&exe) {
            println!("启动更新：没有需要更新的项目，跳过图形更新窗口");
            return;
        }

        println!("Running: {}", exe.display());
        let mut cmd = Command::new(&exe);
        cmd.args(["update", "--gui"]);
        // 通过 dytes 回调告知更新完成后要重新运行的发起程序，避免 dytes 按清单
        // name 猜测可执行文件；`--restarted` 让新实例跳过一次更新检查。
        if let Ok(current) = std::env::current_exe() {
            cmd.arg("--callback").arg(&current);
            cmd.arg("--callback-arg").arg("--restarted");
        }
        // dytes 按当前目录下的 dytes.json 识别被更新的应用。
        cmd.current_dir(paths::app_dir());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let before = LocalSnapshot::capture();
        match cmd.status() {
            Ok(status) => {
                println!("后台更新完成: {status}");
                if !status.success() {
                    return;
                }
                if LocalSnapshot::capture() != before {
                    println!("检测到自身已更新，请求重启 Piksel");
                    if proxy.send_event(UserEvent::Restart).is_err() {
                        eprintln!("重启请求发送失败，请手动重新启动 Piksel");
                    }
                }
            }
            Err(e) => eprintln!("后台更新失败: {e}"),
        }
    });
}
