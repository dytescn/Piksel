use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowLevel};

use windows::core::HSTRING;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, ShowWindow, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO,
    SW_HIDE,
};

/// 平台级初始化。Windows 无需额外处理。
pub fn init() {}

/// 清理本应用 WebView2 数据目录的残留 `msedgewebview2.exe` 进程。
///
/// Piksel 被强制结束（任务管理器结束进程、崩溃、`taskkill`）时，WebView2 的
/// 浏览器进程可能没来得及退出而成为孤儿，继续占用 `<exe>.WebView2\EBWebView`
/// 用户数据目录。下次启动再创建 WebView2 时，新实例会等待该目录的独占锁，
/// 导致宿主主线程卡死：窗口白屏、Not Responding、点关闭也没有响应。
///
/// 这里在单实例锁已获取（说明没有其他 Piksel 在运行）之后调用，枚举
/// `msedgewebview2.exe` 进程，按命令行里的 `--user-data-dir` 匹配本应用的
/// 数据目录，只终止匹配到的残留进程，不影响系统或其他应用的 WebView2。
pub fn cleanup_stale_webview2() {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    let Some(marker) = webview_data_dir_marker() else {
        return;
    };

    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(handle) => handle,
        Err(_) => return,
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut stale = Vec::new();
    unsafe {
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let exe_name = String::from_utf16_lossy(
                    &entry.szExeFile[..entry
                        .szExeFile
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(entry.szExeFile.len())],
                );
                if exe_name.eq_ignore_ascii_case("msedgewebview2.exe")
                    && entry.th32ProcessID != std::process::id()
                {
                    if let Some(cmdline) = process_command_line(entry.th32ProcessID) {
                        if cmdline.to_lowercase().contains(&marker) {
                            stale.push(entry.th32ProcessID);
                        }
                    }
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }

    for pid in &stale {
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_TERMINATE, false, *pid) {
                let _ = TerminateProcess(handle, 1);
                let _ = CloseHandle(handle);
            }
        }
    }
    if !stale.is_empty() {
        println!("已清理残留的 WebView2 进程: {stale:?}");
    }
}

/// 调试：列出当前所有 `msedgewebview2.exe` 进程及其命令行。
///
/// 供 `piksel.exe --probe-webview2` 使用，用于验证残留清理的命令行匹配逻辑。
pub fn probe_webview2() {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return;
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let exe_name = String::from_utf16_lossy(
                    &entry.szExeFile[..entry
                        .szExeFile
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(entry.szExeFile.len())],
                );
                if exe_name.eq_ignore_ascii_case("msedgewebview2.exe") {
                    match process_command_line(entry.th32ProcessID) {
                        Some(cmdline) => {
                            println!("pid={} cmdline={}", entry.th32ProcessID, cmdline);
                        }
                        None => println!("pid={} cmdline=<unavailable>", entry.th32ProcessID),
                    }
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
}

/// 匹配本应用 WebView2 数据目录的小写标记，形如 `\piksel.exe.webview2\`。
///
/// wry 在 Windows 下默认把 WebView2 数据放可执行文件同级的
/// `<exe 文件名>.WebView2\EBWebView`，传给 `msedgewebview2.exe` 的
/// `--user-data-dir` 一定包含这个路径。
fn webview_data_dir_marker() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir_name = format!("{}.WebView2", exe.file_name()?.to_string_lossy());
    Some(format!("\\{}", dir_name.to_lowercase()))
}

/// 读取指定进程的命令行（通过 PEB → ProcessParameters → CommandLine）。
unsafe fn process_command_line(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };
    use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};

    const PEB_PROCESS_PARAMETERS: usize = if cfg!(target_pointer_width = "64") { 0x20 } else { 0x10 };
    const PARAMS_COMMAND_LINE: usize = if cfg!(target_pointer_width = "64") { 0x70 } else { 0x40 };

    let handle = OpenProcess(
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
        false,
        pid,
    )
    .ok()?;

    let result = (|| {
        let mut info = PROCESS_BASIC_INFORMATION::default();
        let mut returned = 0u32;
        let status = NtQueryInformationProcess(
            handle,
            ProcessBasicInformation,
            &mut info as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            &mut returned,
        );
        if status.0 < 0 || info.PebBaseAddress.is_null() {
            return None;
        }

        let peb = info.PebBaseAddress as usize;
        let mut params: usize = 0;
        ReadProcessMemory(
            handle,
            (peb + PEB_PROCESS_PARAMETERS) as *const core::ffi::c_void,
            &mut params as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<usize>(),
            None,
        )
        .ok()?;
        if params == 0 {
            return None;
        }

        // UNICODE_STRING { Length: u16, MaximumLength: u16, Buffer: *mut u16 }
        let mut raw = [0u8; 16];
        ReadProcessMemory(
            handle,
            (params + PARAMS_COMMAND_LINE) as *const core::ffi::c_void,
            raw.as_mut_ptr() as *mut core::ffi::c_void,
            raw.len(),
            None,
        )
        .ok()?;
        let length = u16::from_ne_bytes([raw[0], raw[1]]) as usize;
        let buffer = usize::from_ne_bytes(raw[8..16].try_into().ok()?);
        if length == 0 || buffer == 0 {
            return None;
        }

        let mut wide = vec![0u16; length / 2];
        ReadProcessMemory(
            handle,
            buffer as *const core::ffi::c_void,
            wide.as_mut_ptr() as *mut core::ffi::c_void,
            length,
            None,
        )
        .ok()?;
        Some(String::from_utf16_lossy(&wide))
    })();

    let _ = CloseHandle(handle);
    result
}

/// 立即隐藏窗口（原生 `ShowWindow(SW_HIDE)`）。
///
/// 不使用 winit 的 `Window::set_visible(false)`：winit 在 Windows 上走窗口标志
/// diff，当窗口处于最大化（或曾最大化改变过尺寸）时，会先调用
/// `ShowWindow(SW_MAXIMIZE)` 把窗口显示出来，再 `SW_HIDE`，关闭瞬间会闪出
/// 尺寸变化后多出来的黑色区域。直接 `SW_HIDE` 只隐藏窗口，不会重新显示。
pub fn hide_window(window: &Window) {
    let hwnd = window.window_handle().ok().and_then(|handle| match handle.as_raw() {
        RawWindowHandle::Win32(hwnd) => {
            Some(HWND(hwnd.hwnd.get() as *mut core::ffi::c_void))
        }
        _ => None,
    });
    match hwnd {
        Some(hwnd) => unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        },
        None => window.set_visible(false),
    }
}

pub fn create_window(event_loop: &ActiveEventLoop) -> Result<Window, winit::error::OsError> {
    // 主窗口保持普通层级（Normal），不占用 TopMost 显示权限，避免挡住
    // 系统文件选择框、更新窗口等原生对话框。
    let attrs = Window::default_attributes()
        .with_title("Piksel")
        .with_inner_size(LogicalSize::new(800.0, 600.0))
        .with_min_inner_size(LogicalSize::new(600.0, 400.0))
        .with_window_level(WindowLevel::Normal);
    let window = event_loop.create_window(attrs)?;
    // 双保险：即使系统窗口样式带有置顶标记，也显式取消 TOPMOST。
    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            use windows::Win32::UI::WindowsAndMessaging::{
                SetWindowPos, HWND_NOTOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            };
            let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    Ok(window)
}

/// 原生「是 / 否」对话框，返回用户是否选择「是」。
pub fn prompt_yes_no(message: &str) -> bool {
    let text = HSTRING::from(message);
    let title = HSTRING::from("Piksel");
    unsafe { MessageBoxW(None, &text, &title, MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// 原生信息提示框。
pub fn show_message(message: &str) {
    let text = HSTRING::from(message);
    let title = HSTRING::from("Piksel");
    unsafe {
        MessageBoxW(None, &text, &title, MB_OK | MB_ICONINFORMATION);
    }
}
