//! 游戏扫描引擎。
//!
//! 关键设计（针对上一版的误报问题）：
//! 1. 只把**含可执行文件的目录**当作游戏，跳过纯资源目录
//! 2. 排除卸载器、设置程序、破解工具、运行库等非游戏程序
//! 3. 支持多种格式：exe / bat / cmd / lnk / jar / url / rom
//! 4. 同一目录下多个 exe 时，用评分挑出最像"主程序"的那个

use crate::core::model::{id_for, Game};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 可作为主程序的扩展名
pub const LAUNCH_EXT: &[&str] = &[
    "exe", "bat", "cmd", "lnk", "jar", "url", "app", "com", "scr", "msi", "sh",
];

/// 罗马/模拟器 ROM 扩展名
pub const ROM_EXT: &[&str] = &[
    "nes", "sfc", "smc", "gba", "gbc", "nds", "3ds", "z64", "n64", "md", "bin", "iso", "cue",
    "gcm", "wbfs", "rvz", "gzip", "ps1", "ps2", "psp", "gba", "ngp", "ngpc", "sms", "gg",
];

/// 明确排除的文件名片段（卸载器、设置、破解、运行库等）
const EXCLUDE_TOKENS: &[&str] = &[
    "unins", "uninstall", "uninst", "setup", "install", "config", "crack", "keygen", "patch",
    "serial", "activat", "redist", "directx", "vcredist", "dotnet", "openal", "physx", "runtimes",
    "support", "supportinfo", "readme", "helper", "update", "updater", "修复", "卸载", "安装",
    "破解", "注册", "免安装", "工具", "教程", "说明", "vcredist", "dxsetup", "dxwebsetup",
    "unarc", "explorer", "autorun", "launcher_setup", "eboots", "steamstub", "cef",
];

/// 优先作为主程序的名字片段（得分更高）
const PREFERRED_TOKENS: &[&str] = &[
    "game", "launch", "start", "play", "run", "client", "main", "win64", "x64", "64",
];

/// 扫描时跳过的目录名
const SKIP_DIRS: &[&str] = &[
    "node_modules", "__pycache__", ".git", ".svn", ".hg", "system32", "windows", "$recycle.bin",
    "system volume information", "recovery", "uninstall", "支持工具", "support", "redistributable",
    "directx", "common", "tools", "temp", "tmp", "cache", ".cache", "obj", "bin", "packages",
];

/// 不应被当作游戏目录的"程序自身"文件名
const SELF_NAMES: &[&str] = &[
    "游戏库.exe", "gamelib.exe", "game_library.exe", "gamelibrary.exe",
];

/// 单个文件的评分结果
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub score: i32,
}

/// 为一个文件打分，分数越高越可能是主程序
fn score_file(path: &Path) -> i32 {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    // 排除自身与明显非游戏程序
    if SELF_NAMES.contains(&name.as_str()) {
        return -1000;
    }
    for token in EXCLUDE_TOKENS {
        if name.contains(token) {
            return -1000;
        }
    }

    let mut score = match ext.as_str() {
        "exe" => 60,
        "lnk" => 55,
        "bat" | "cmd" => 40,
        "jar" => 35,
        "url" => 30,
        "com" | "scr" => 10,
        "msi" => 5,
        _ => 0,
    };

    for token in PREFERRED_TOKENS {
        if name.contains(token) {
            score += 12;
            break;
        }
    }
    // 64 位版本优先
    if name.contains("x64") || name.contains("64") {
        score += 6;
    }
    // 太短的名字（如 a.exe）通常是工具
    if name.len() <= 6 {
        score -= 8;
    }
    score
}

/// 在一个目录内挑选最佳主程序
fn pick_main(dir: &Path) -> Option<Candidate> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<Candidate> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !LAUNCH_EXT.contains(&ext.as_str()) {
            continue;
        }
        let s = score_file(&path);
        if s <= 0 {
            continue;
        }
        let better = match &best {
            None => true,
            Some(b) => s > b.score,
        };
        if better {
            best = Some(Candidate { path, score: s });
        }
    }
    best
}

/// 在一个目录内查找封面图
pub fn find_cover(dir: &Path) -> Option<PathBuf> {
    const NAMES: &[&str] = &[
        "cover", "folder", "poster", "boxart", "box", "front", "game", "title", "art",
        "capsule", "header", "library", "library600x900", "library_600x900",
    ];
    const EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp"];
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(i32, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !EXTS.contains(&ext.as_str()) {
            continue;
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // 排除明显的非封面图
        if stem.contains("logo") || stem.contains("icon") || stem.contains("screenshot")
            || stem.contains("screencap") || stem.contains("button") || stem.contains("banner_small")
            || stem.contains("loading")
        {
            continue;
        }
        let mut score = 10;
        for n in NAMES {
            if stem == *n {
                score += 100;
                break;
            }
            if stem.contains(n) {
                score += 50;
                break;
            }
        }
        // 文件名带目录名（常见于整合包）
        let dir_name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !dir_name.is_empty() && stem.contains(&dir_name) {
            score += 20;
        }
        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, path));
        }
    }
    best.map(|(_, p)| p)
}

/// ROM 文件扫描（模拟器游戏）
fn scan_roms(dir: &Path, out: &mut Vec<Game>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !ROM_EXT.contains(&ext.as_str()) {
            continue;
        }
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名".into());
        let mut game = Game::new(path.clone());
        game.name = name;
        game.cover = find_cover(dir);
        out.push(game);
    }
}

/// 递归扫描一个根目录，返回发现的游戏
pub fn scan_root(root: &Path, max_depth: usize) -> Vec<Game> {
    let mut out = Vec::new();
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];

    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth {
            continue;
        }
        // 防止路径循环
        let canon = dir.to_string_lossy().to_lowercase();
        if !seen_dirs.insert(PathBuf::from(&canon)) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut has_game = false;
        let _ = &has_game;
        let mut subdirs = Vec::new();
        let mut rom_files = Vec::new();

        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if path.is_dir() {
                if SKIP_DIRS.contains(&name.as_str()) || name.starts_with('.') {
                    continue;
                }
                subdirs.push(path);
            } else if path.is_file() {
                let ext = path
                    .extension()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if ROM_EXT.contains(&ext.as_str()) {
                    rom_files.push(path);
                }
            }
        }

        // 该目录自身是否是一个游戏（含可执行文件）
        if let Some(cand) = pick_main(&dir) {
            let mut game = Game::new(cand.path.clone());
            game.cover = find_cover(&dir);
            game.root = root.to_path_buf();
            out.push(game);
            has_game = true;
        }

        // ROM 文件（同一目录下多个 ROM 各自成一个条目）
        if !rom_files.is_empty() && !has_game {
            let mut tmp = Vec::new();
            scan_roms(&dir, &mut tmp);
            for mut g in tmp {
                g.root = root.to_path_buf();
                out.push(g);
            }
            has_game = true;
        }

        // 继续深入子目录
        for sd in subdirs {
            stack.push((sd, depth + 1));
        }
    }
    out
}

/// 扫描所有根目录，按 ID 去重
pub fn scan_all(roots: &[PathBuf]) -> Vec<Game> {
    let mut out: Vec<Game> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for root in roots {
        for mut g in scan_root(root, 5) {
            let key = id_for(&g.exe);
            if seen.insert(key.clone()) {
                g.id = key;
                out.push(g);
            }
        }
    }
    out
}

/// 生成确定性的渐变占位封面（纯 Rust 绘制，无需外部图片）
pub fn placeholder_image(name: &str, w: u32, h: u32) -> Vec<u8> {
    // RGBA 像素
    let mut buf = vec![0u8; (w * h * 4) as usize];
    // 由名字派生色相
    let hash = {
        let mut h: u32 = 2166136261;
        for b in name.as_bytes() {
            h ^= *b as u32;
            h = h.wrapping_mul(16777619);
        }
        h
    };
    let hue = (hash % 360) as f32;
    let (r1, g1, b1) = hsv_to_rgb(hue, 0.55, 0.42);
    let (r2, g2, b2) = hsv_to_rgb((hue + 28.0) % 360.0, 0.62, 0.26);

    for y in 0..h {
        let t = y as f32 / h.max(1) as f32;
        let r = (r1 as f32 * (1.0 - t) + r2 as f32 * t) as u8;
        let g = (g1 as f32 * (1.0 - t) + g2 as f32 * t) as u8;
        let b = (b1 as f32 * (1.0 - t) + b2 as f32 * t) as u8;
        let row = (y * w * 4) as usize;
        for x in 0..w {
            // 左上角稍亮，制造微妙的体积感
            let d = ((x as f32 / w as f32) + (t)) * 12.0;
            let i = row + (x * 4) as usize;
            buf[i] = (r as f32 + d) as u8;
            buf[i + 1] = (g as f32 + d) as u8;
            buf[i + 2] = (b as f32 + d) as u8;
            buf[i + 3] = 255;
        }
    }
    buf
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    )
}
