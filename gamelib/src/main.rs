//! 游戏库 - 本地游戏收藏与启动器
//!
//! 技术栈：Rust + Direct2D/DirectWrite（Windows 原生矢量渲染）
//! - 体积小：无 Electron、无 WebView、无 C++ 运行时
//! - 内存低：原生渲染，不加载 GPU 渲染引擎
//! - 渲染清晰：DirectWrite 亚像素排版，与 macOS 观感一致

// 声明为 GUI 程序：双击 exe 时 Windows 不再额外弹出控制台窗口。
// 测试构建保留控制台，方便 cargo test 输出结果。
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod core;
mod ui;

fn main() {
    if let Err(e) = ui::window::run() {
        // 没有控制台了，用系统消息框把错误告诉用户
        use windows::core::{PCWSTR, w};
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let mut msg = format!("游戏库启动失败：{e}");
        msg.push('\0');
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(msg.encode_utf16().collect::<Vec<_>>().as_ptr()),
                w!("游戏库"),
                MB_ICONERROR | MB_OK,
            );
        }
    }
}
