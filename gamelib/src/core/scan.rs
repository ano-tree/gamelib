//! 游戏扫描引擎。
//!
//! 核心原则：**先判断目录上下文，再选主程序**。
//! 1. 目录级引擎特征（Unity/RPG Maker/Ren'Py/Kirikiri/Wolf/Unreal）与强排除规则先行；
//! 2. 找到可信游戏后立即停止向该游戏内部递归，但不影响同级兄弟目录；
//! 3. 普通独立游戏 `MyGame/MyGame.exe` 仍有合理兜底；
//! 4. `.url/.msi/.scr/.com/.sh` 不自动入库；`.bin` 仅在与同名 `.cue` 配对时生成一个 ROM。

use crate::core::model::{id_for, normalize_exe_path, Game};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 可作为主程序的扩展名。
/// 注意：url 不自动入库；msi/scr/com/sh 不是桌面游戏主程序。
/// jar 曾在此列，但打分只有 25、永远达不到入库阈值 45，是死声明，已移除。
pub const LAUNCH_EXT: &[&str] = &["exe", "bat", "cmd", "lnk"];

/// ROM 扩展名。`.bin` 单独出现视为存档数据，只有同名 `.cue` 配对才生成条目。
pub const ROM_EXT: &[&str] = &[
    "nes", "sfc", "smc", "gba", "gbc", "nds", "3ds", "z64", "n64", "md", "iso", "cue",
    "gcm", "wbfs", "rvz", "gzip", "ps1", "ps2", "psp", "ngp", "ngpc", "sms", "gg",
];

/// 强排除文件名片段（不区分大小写，命中即淘汰）。
/// 支持中英文；尽量使用完整/独特片段，避免误伤正常游戏名。
///
/// 注意：这些 token 采用子串匹配，因此必须是**独特**片段。
/// 短而高频的词（tool/loader/help/install/setup/save 等）不能放在这里，
/// 否则会误杀 `TheToolbox.exe`、`Patchman.exe` 这类正常游戏名。
/// 那些词走 `excluded_word` 的**词边界**匹配。
const HARD_EXCLUDE_TOKENS: &[&str] = &[
    // 自身与崩溃处理器
    "gamelib", "游戏库", "unitycrashhandler", "crashhandler", "crashreport",
    // 明确不是游戏的工具（完整独特片段）
    "chromedriver", "geckodriver", "editbin", "mtool", "trainer", "cheat", "修改器",
    "存档工具", "savetool", "saveeditor",
    // 安装/卸载/更新（完整独特片段）
    "unins", "uninstall", "uninstaller", "卸载", "updater",
    // 破解补丁与运行库（完整独特片段）
    "crack", "keygen", "serial", "activat", "补丁", "汉化补丁", "redist",
    "vcredist", "directx", "dxsetup", "dxwebsetup", "dotnet", "openal", "physx",
    "runtimes", "运行库",
    // 说明、文档、导航（完整独特片段）
    "readme", "changelog", "说明", "导航", "教程", "帮助", "supportinfo",
    "autorun", "eboots", "steamstub", "cef", "manifest",
];

/// 需要「词边界」匹配的短词（避免子串误伤正常游戏名）。
/// 这些词只在作为独立词出现时才排除（如 `Tool`、`Setup`、`Patch`、
/// `xxx_Tool`、`Tool_x64`），不会命中 `TheToolbox`、`Patchman` 等。
const HARD_EXCLUDE_WORDS: &[&str] = &[
    "tool", "loader", "patch", "help", "setup", "install", "安装", "trainer",
    "cheat", "修改器",
];

/// 明显是主程序的名字片段
const PREFERRED_TOKENS: &[&str] = &["game", "launch", "start", "play", "main", "client", "win64", "x64"];

/// bat/cmd/lnk 可信兜底名字（结构不足时仅这些名字可入库）
const LAUNCHER_NAMES: &[&str] = &["start", "launch", "play", "run", "game", "main", "启动", "开始游戏"];

/// 跳过的系统/噪音目录
const SKIP_DIRS: &[&str] = &[
    "node_modules", "__pycache__", ".git", ".svn", ".hg", "system32", "windows",
    "$recycle.bin", "system volume information", "recovery", "uninstall", "支持工具",
    "support", "redistributable", "directx", "temp", "tmp", "cache", ".cache", "obj",
    "packages",
];

/// 图片扩展名
const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp"];

/// 明确封面名：精确匹配 / 包含匹配
const STRONG_COVER_NAMES: &[&str] = &[
    "cover", "folder", "poster", "boxart", "box", "front", "library_600x900", "library600x900",
];
const WEAK_COVER_NAMES: &[&str] = &["library", "capsule", "header", "art", "title"];

/// 明确不是封面的名字片段
const BAD_COVER_TOKENS: &[&str] = &[
    "logo", "icon", "screenshot", "screencap", "screen", "loading", "staff", "credit",
    "cg", "button", "banner_small", "thumb", "缩略", "截图", "图标", "制作人员",
];

/// 只在这些封面子目录里查找（不递归游戏资源目录）
const COVER_SUBDIRS: &[&str] = &["cover", "covers", "artwork", "boxart", "posters"];

/// 单个候选项
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub score: i32,
}

/// 一次性读取的目录信息，避免重复 IO
struct DirInfo {
    files: Vec<(PathBuf, String)>, // (path, 小写文件名)
    dirs: Vec<(PathBuf, String)>,  // (path, 小写目录名)
}

impl DirInfo {
    fn read(dir: &Path) -> Option<Self> {
        let entries = std::fs::read_dir(dir).ok()?;
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if path.is_dir() {
                dirs.push((path, name));
            } else if path.is_file() {
                files.push((path, name));
            }
        }
        Some(Self { files, dirs })
    }

    fn has_dir(&self, token: &str) -> bool {
        self.dirs.iter().any(|(_, n)| n == token)
    }

    fn has_ext(&self, ext: &str) -> bool {
        self.files.iter().any(|(p, _)| {
            p.extension()
                .map(|e| e.to_string_lossy().to_lowercase() == ext)
                .unwrap_or(false)
        })
    }
}

/// 目录级引擎特征
struct Signals {
    unity_player: bool,
    www: bool,
    renpy: bool,
    xp3: bool,
    wolf: bool,
}

impl Signals {
    fn detect(dir: &Path, info: &DirInfo) -> Self {
        let unity_player = info.files.iter().any(|(_, n)| n == "unityplayer.dll");
        let www = info.has_dir("www");
        let renpy = info.has_dir("renpy")
            && info.has_dir("game")
            && {
                let gamedir = dir.join("game");
                std::fs::read_dir(&gamedir)
                    .ok()
                    .map(|rd| {
                        rd.flatten().any(|e| {
                            e.path()
                                .extension()
                                .map(|x| matches!(
                                    x.to_string_lossy().to_lowercase().as_str(),
                                    "rpa" | "rpy" | "rpyc"
                                ))
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(false)
            };
        let xp3 = info.has_ext("xp3")
            || info.dirs.iter().any(|(p, n)| {
                (n == "data" || n == "game")
                    && std::fs::read_dir(p)
                        .ok()
                        .map(|rd| rd.flatten().any(|e| {
                            e.path()
                                .extension()
                                .map(|x| x.to_string_lossy().to_lowercase() == "xp3")
                                .unwrap_or(false)
                        }))
                        .unwrap_or(false)
            });
        let wolf = info.has_dir("data") || info.has_ext("wolf");
        Self {
            unity_player,
            www,
            renpy,
            xp3,
            wolf,
        }
    }
}

fn hard_excluded(name: &str) -> bool {
    let lower = name.to_lowercase();
    HARD_EXCLUDE_TOKENS.iter().any(|t| lower.contains(t))
        || excluded_word(&lower)
}

/// 词边界匹配：仅当短词作为独立词出现时才命中。
/// 词分隔符为空格、下划线、连字符、点或数字边界。
fn excluded_word(lower: &str) -> bool {
    HARD_EXCLUDE_WORDS.iter().any(|w| {
        // 在 lower 中查找 w，要求两侧都是「词边界」
        let mut start = 0;
        while let Some(rel) = lower[start..].find(w) {
            let i = start + rel;
            let end = i + w.len();
            let before = i == 0 || !is_word_char(lower.as_bytes()[i - 1]);
            let after = end >= lower.len() || !is_word_char(lower.as_bytes()[end]);
            if before && after {
                return true;
            }
            start = i + 1;
        }
        false
    })
}

/// 判断字符是否为「词内」字符（字母或数字）。
/// 非字母数字（空格、_、-、.、中文等）视为词边界。
fn is_word_char(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// 英文目录 token（精确匹配）
const EXCLUDED_DIR_EXACT: &[&str] = &[
    "tool", "tools", "loaders", "loader", "cheat", "cheats", "trainer", "trainers",
    "savedata", "saves", "save", "backup", "backups",
];

/// 中文目录 token（子串匹配，独特）
const EXCLUDED_DIR_SUBSTR: &[&str] = &[
    "修改器", "备份", "原版备份", "汉化补丁备份", "资源说明", "全存档", "存档",
];

fn path_excluded(rel: &Path) -> bool {
    for c in rel.components() {
        let s = c.as_os_str().to_string_lossy().to_lowercase();
        if EXCLUDED_DIR_EXACT.iter().any(|t| s == *t) {
            return true;
        }
        if EXCLUDED_DIR_SUBSTR.iter().any(|t| s.contains(t)) {
            return true;
        }
    }
    false
}

/// 为单个文件打分。`None` 表示严禁入库。
fn score_file(path: &Path, name: &str, info: &DirInfo, sig: &Signals) -> Option<i32> {
    if hard_excluded(name) {
        return None;
    }
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !LAUNCH_EXT.contains(&ext.as_str()) {
        return None;
    }

    let mut score = match ext.as_str() {
        "exe" => 50,
        // 脚本/快捷方式只作为兜底，需要结构或强名字加分
        "lnk" => 12,
        "bat" | "cmd" => 10,
        _ => 0,
    };

    if PREFERRED_TOKENS.iter().any(|t| name.contains(t)) {
        score += 12;
    }
    if name.contains("x64") || name.contains("win64") {
        score += 6;
    }

    if ext == "exe" {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // Unity：同名 _Data 目录是最强证据
        if !stem.is_empty() && info.dirs.iter().any(|(_, d)| d == &format!("{}_data", stem)) {
            score += 90;
        } else if sig.unity_player {
            score += 40;
        }
        // RPG Maker / Wolf
        if name == "game.exe" && sig.www {
            score += 90;
        }
        if name == "game.exe" && sig.wolf {
            score += 75;
        }
        // Ren'Py / Kirikiri
        if sig.renpy {
            score += 90;
        }
        if sig.xp3 {
            score += 75;
        }
    } else {
        // bat/cmd/lnk：仅在可信结构或明确启动器名字下兜底
        let structured = sig.unity_player || sig.www || sig.renpy || sig.xp3 || sig.wolf;
        if structured {
            score += 85;
        } else if LAUNCHER_NAMES.iter().any(|t| name.contains(t)) {
            score += 40;
        }
    }

    // 普通 exe 50 分即可入库；脚本需要额外证据达到阈值
    if score >= 45 {
        Some(score)
    } else {
        None
    }
}

/// 在目录内挑选最佳主程序
fn pick_main(dir: &Path, info: &DirInfo, sig: &Signals) -> Option<Candidate> {
    let mut best: Option<Candidate> = None;
    for (path, name) in &info.files {
        let Some(score) = score_file(path, name, info, sig) else {
            continue;
        };
        let better = best.as_ref().map(|b| score > b.score).unwrap_or(true);
        if better {
            best = Some(Candidate {
                path: path.clone(),
                score,
            });
        }
    }
    let _ = dir; // 路径已包含在 info.files 中
    best
}

/// Unreal/通用结构：主程序在 Binaries/Win64|Win32，游戏根是上一层。
fn find_in_binaries(info: &DirInfo) -> Option<(PathBuf, Candidate)> {
    let mut best: Option<Candidate> = None;
    for (bin_dir, name) in &info.dirs {
        if name != "binaries" {
            continue;
        }
        for sub_name in ["win64", "win32"] {
            let sub = bin_dir.join(sub_name);
            let Ok(entries) = std::fs::read_dir(&sub) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let n = entry.file_name().to_string_lossy().to_lowercase();
                if hard_excluded(&n) {
                    continue;
                }
                if p.extension()
                    .map(|e| e.to_string_lossy().to_lowercase() != "exe")
                    .unwrap_or(true)
                {
                    continue;
                }
                let mut score = 55;
                if PREFERRED_TOKENS.iter().any(|t| n.contains(t)) {
                    score += 12;
                }
                if best.as_ref().map(|b| score > b.score).unwrap_or(true) {
                    best = Some(Candidate {
                        path: p,
                        score,
                    });
                }
            }
        }
    }
    best.map(|c| (c.path.clone(), c))
}

/// 封面查找：根目录 + 少量明确封面目录，尺寸评分，排除 logo/STAFF/截图/CG。
pub fn find_cover(dir: &Path) -> Option<PathBuf> {
    let mut search_dirs = vec![dir.to_path_buf()];
    for sub in COVER_SUBDIRS {
        let p = dir.join(sub);
        if p.is_dir() {
            search_dirs.push(p);
        }
    }

    let mut best: Option<(i32, PathBuf)> = None;
    for (di, sd) in search_dirs.iter().enumerate() {
        let Ok(entries) = std::fs::read_dir(sd) else {
            continue;
        };
        let dir_name = sd
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !IMAGE_EXT.contains(&ext.as_str()) {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if BAD_COVER_TOKENS.iter().any(|t| stem.contains(t)) {
                continue;
            }

            let mut score = 0i32;
            if STRONG_COVER_NAMES.iter().any(|n| stem == *n) {
                score += 100;
            } else if STRONG_COVER_NAMES.iter().any(|n| stem.contains(n)) {
                score += 50;
            } else if WEAK_COVER_NAMES.iter().any(|n| stem == *n) {
                score += 40;
            } else if WEAK_COVER_NAMES.iter().any(|n| stem.contains(n)) {
                score += 20;
            }
            if !dir_name.is_empty() && stem.contains(&dir_name) {
                score += 20;
            }

            // 只解析头信息，不做全图解码
            let Ok((w, h)) = image::image_dimensions(&path) else {
                continue;
            };
            // 太小或无法解码的图片不入选
            if w < 180 || h < 180 {
                continue;
            }
            let ratio = h as f32 / w as f32;
            if (1.45..=1.58).contains(&ratio) {
                score += 60; // 2:3
            } else if (1.28..1.45).contains(&ratio) {
                score += 45; // 3:4
            } else if (1.15..1.28).contains(&ratio) {
                score += 20;
            } else if ratio > 1.0 {
                score += 5;
            } else if STRONG_COVER_NAMES
                .iter()
                .chain(WEAK_COVER_NAMES.iter())
                .any(|n| stem.contains(n))
            {
                // 横版只有明确命名才作为兜底
                score += 0;
            } else {
                score -= 40;
            }
            if h >= 900 {
                score += 30;
            } else if h >= 600 {
                score += 20;
            } else if h >= 300 {
                score += 8;
            }
            if w >= 400 {
                score += 10;
            }
            // 明确封面目录里的图片更可信
            if di > 0 {
                score += 12;
            }

            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                best = Some((score, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// 配对 cue + bin：每个 cue 只生成一个条目，其他 bin（存档）不生成。
fn collect_roms(info: &DirInfo) -> Vec<PathBuf> {
    let cue_stems: HashSet<String> = info
        .files
        .iter()
        .filter(|(p, _)| {
            p.extension()
                .map(|e| e.to_string_lossy().to_lowercase() == "cue")
                .unwrap_or(false)
        })
        .filter_map(|(p, _)| {
            p.file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
        })
        .collect();

    let mut out = Vec::new();
    for (path, name) in &info.files {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // 存档类扩展名（.sav/.srm/.state/.states）绝不作为 ROM 入库
        if matches!(ext.as_str(), "sav" | "srm" | "state" | "states") {
            continue;
        }
        if ext == "cue" {
            continue; // 由同名 bin 代表
        }
        if ext == "bin" {
            // .bin 仅在存在同名 .cue 时才作为 ROM；孤立的 .bin（存档/数据）不入库
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if cue_stems.contains(&stem) {
                out.push(path.clone());
            }
            continue;
        }
        // 其余 ROM 扩展名按扩展名识别，不再用文件名子串排除（避免误伤
        // Quickman.sfc、StateMachine.gba 这类正常 ROM）
        let _ = name;
        if ROM_EXT.contains(&ext.as_str()) {
            out.push(path.clone());
        }
    }
    out
}

fn make_game(exe: PathBuf, dir: PathBuf, root: &Path) -> Game {
    let mut game = Game::new(exe);
    if let Some(n) = dir.file_name() {
        game.name = n.to_string_lossy().to_string();
    }
    game.dir = dir;
    game.cover = find_cover(&game.dir);
    game.root = root.to_path_buf();
    game
}

/// 递归扫描一个根目录。找到可信游戏后不再进入其内部目录。
pub fn scan_root(root: &Path, max_depth: usize) -> Vec<Game> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];

    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth {
            continue;
        }
        if !seen.insert(normalize_exe_path(&dir)) {
            continue;
        }
        if let Ok(rel) = dir.strip_prefix(root) {
            if path_excluded(rel) {
                continue;
            }
        }
        let Some(info) = DirInfo::read(&dir) else {
            continue;
        };
        // 噪音目录：检查当前目录自身名字
        if let Some(n) = dir.file_name() {
            let n = n.to_string_lossy().to_lowercase();
            if SKIP_DIRS.contains(&n.as_str()) || n.starts_with('.') {
                continue;
            }
        }
        let sig = Signals::detect(&dir, &info);

        // 同时评估根目录候选与 Binaries/Win64|Win32 候选。
        // 规则：根目录有引擎强结构（score>=90，如 Unity _Data、RPG Maker www、
        // Wolf、Ren'Py、Kirikiri）时以根目录主程序为准；否则 Binaries 里的真实
        // 主程序优先于根目录可能是 launcher 的 exe。
        let main_cand = pick_main(&dir, &info, &sig);
        let binaries_cand = find_in_binaries(&info);
        let chosen = match (main_cand, binaries_cand) {
            (Some(m), Some(b)) if m.score >= 90 => Some(m.path),
            (Some(_m), Some(b)) => Some(b.0),
            (Some(m), None) => Some(m.path),
            (None, Some(b)) => Some(b.0),
            (None, None) => None,
        };
        if let Some(exe) = chosen {
            out.push(make_game(exe, dir.clone(), root));
            continue; // 游戏内部不再递归
        }

        // ROM：同一目录内按规则生成
        let roms = collect_roms(&info);
        if !roms.is_empty() {
            for path in roms {
                let mut game = Game::new(path.clone());
                game.name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "未命名".into());
                game.dir = dir.clone();
                game.cover = find_cover(&dir);
                game.root = root.to_path_buf();
                out.push(game);
            }
            continue;
        }

        for (sub, name) in &info.dirs {
            if SKIP_DIRS.contains(&name.as_str()) || name.starts_with('.') {
                continue;
            }
            stack.push((sub.clone(), depth + 1));
        }
    }
    out
}

/// 扫描所有根目录，按 ID 去重，并过滤用户忽略的路径。
pub fn scan_all(roots: &[PathBuf]) -> Vec<Game> {
    scan_all_with_ignore(roots, &[])
}

pub fn scan_all_with_ignore(roots: &[PathBuf], ignored: &[String]) -> Vec<Game> {
    let ignored: HashSet<&str> = ignored.iter().map(|s| s.as_str()).collect();
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for root in roots {
        for mut g in scan_root(root, 5) {
            let key = id_for(&g.exe);
            let path_key = normalize_exe_path(&g.exe);
            if ignored.contains(path_key.as_str()) {
                continue;
            }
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
    let mut buf = vec![0u8; (w * h * 4) as usize];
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
            let d = ((x as f32 / w as f32) + t) * 12.0;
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
