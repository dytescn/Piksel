#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "windows")]
pub use windows::{cleanup_stale_webview2, create_window, hide_window, init, probe_webview2, prompt_yes_no, show_message};

#[cfg(target_os = "macos")]
pub use macos::{cleanup_stale_webview2, create_window, hide_window, init, probe_webview2, prompt_yes_no, show_message};

#[cfg(target_os = "linux")]
pub use linux::{cleanup_stale_webview2, create_window, hide_window, init, probe_webview2, prompt_yes_no, show_message};
