//! 游戏库 - 本地游戏收藏与启动器
//!
//! 技术栈：Rust + Direct2D/DirectWrite（Windows 原生矢量渲染）
//! - 体积小：无 Electron、无 WebView、无 C++ 运行时
//! - 内存低：原生渲染，不加载 GPU 渲染引擎
//! - 渲染清晰：DirectWrite 亚像素排版，与 macOS 观感一致

mod core;
mod ui;

fn main() {
    if let Err(e) = ui::window::run() {
        eprintln!("游戏库启动失败: {e}");
        std::process::exit(1);
    }
}
