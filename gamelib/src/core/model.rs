//! 数据层：游戏模型、配置持久化、扫描、封面处理。
//!
//! 设计要点：
//! - 零第三方序列化依赖，手写极简 JSON（体积最小，编译最快）
//! - 扫描在后台线程执行，通过 channel 回传结果，不阻塞 UI
//! - 封面缓存采用 LRU，避免大图常驻内存

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 单个游戏条目
#[derive(Clone, Debug)]
pub struct Game {
    /// 稳定唯一 ID（由可执行文件路径派生）
    pub id: String,
    /// 显示名称
    pub name: String,
    /// 主程序路径
    pub exe: PathBuf,
    /// 游戏所在目录
    pub dir: PathBuf,
    /// 封面图路径（可选）
    pub cover: Option<PathBuf>,
    /// 用户手动指定的封面（优先于自动扫描结果）
    pub custom_cover: Option<PathBuf>,
    /// 是否收藏
    pub favorite: bool,
    /// 启动次数
    pub plays: u32,
    /// 上次启动时间（秒级 Unix 时间戳）
    pub last_played: i64,
    /// 总游玩时长（秒）
    pub play_seconds: i64,
    /// 来源根目录（用于按来源分组）
    pub root: PathBuf,
    /// 移入回收站的时间（秒级 Unix 时间戳）；0 表示不在回收站
    pub deleted_at: i64,
}

impl Game {
    pub fn new(exe: PathBuf) -> Self {
        let dir = exe.parent().unwrap_or(Path::new("")).to_path_buf();
        let name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名".to_string());
        let root = dir.clone();
        Game {
            id: id_for(&exe),
            name,
            exe,
            dir,
            cover: None,
            custom_cover: None,
            favorite: false,
            plays: 0,
            last_played: 0,
            play_seconds: 0,
            root,
            deleted_at: 0,
        }
    }

    /// 实际用于显示封面的路径（自定义优先）
    pub fn effective_cover(&self) -> Option<&PathBuf> {
        self.custom_cover.as_ref().or(self.cover.as_ref())
    }
}

/// 由路径派生稳定 ID（FNV-1a 64 位）
pub fn id_for(path: &Path) -> String {
    let s = path.to_string_lossy().to_lowercase();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

// ---------------------------------------------------------------------------
// 配置存储：手写极简 JSON
// ---------------------------------------------------------------------------

/// 整个库的配置
#[derive(Default)]
pub struct Store {
    /// 已添加的扫描根目录
    pub roots: Vec<PathBuf>,
    /// 用户从库中移除的主程序路径（规范化），重扫时不再出现
    pub ignored: Vec<PathBuf>,
    /// id -> 游戏
    pub games: HashMap<String, Game>,
    /// 回收站：先从库中移除的游戏放在这里，可还原或彻底删除
    pub trash: HashMap<String, Game>,
    /// 当前视图：all / recent / favorite
    pub view: String,
    /// 界面主题：auto / light / dark
    pub theme: String,
    /// 视图模式：grid / list
    pub layout: String,
}

impl Store {
    pub fn config_path() -> PathBuf {
        // 配置写在 exe 同目录；找不到就用用户目录
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let p = dir.join(".gamelibrary.json");
                if dir.exists() {
                    return p;
                }
            }
        }
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".gamelibrary.json")
    }

    fn blank() -> Store {
        Store {
            view: "all".into(),
            theme: "auto".into(),
            layout: "grid".into(),
            ..Default::default()
        }
    }

    pub fn load() -> Store {
        let path = Store::config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => Store::from_json(&text),
            Err(_) => Store::blank(),
        }
    }

    /// 从 JSON 文本还原配置。缺少 ignored 等新字段的旧配置照常加载。
    pub fn from_json(text: &str) -> Store {
        let mut store = Store::blank();
        // 极简 JSON 解析：只支持我们自己写出的扁平结构
        let Some(v) = JsonValue::parse(text) else {
            return store;
        };
        if let Some(JsonValue::Array(arr)) = v.get("roots") {
            store.roots = arr
                .iter()
                .filter_map(|x| x.as_str().map(PathBuf::from))
                .collect();
        }
        // 旧版配置没有 ignored 字段，读取后留空即可（向后兼容）
        if let Some(JsonValue::Array(arr)) = v.get("ignored") {
            store.ignored = arr
                .iter()
                .filter_map(|x| x.as_str().map(PathBuf::from))
                .collect();
        }
        // 旧版配置没有 trash 字段，读取后留空即可（向后兼容）
        for key in ["games", "trash"] {
            if let Some(JsonValue::Array(arr)) = v.get(key) {
                for g in arr.iter().filter_map(parse_game) {
                    if key == "trash" {
                        store.trash.insert(g.id.clone(), g);
                    } else {
                        store.games.insert(g.id.clone(), g);
                    }
                }
            }
        }
        if let Some(s) = v.get("view").and_then(|x| x.as_str()) {
            store.view = s.to_string();
        }
        if let Some(s) = v.get("theme").and_then(|x| x.as_str()) {
            store.theme = s.to_string();
        }
        if let Some(s) = v.get("layout").and_then(|x| x.as_str()) {
            store.layout = s.to_string();
        }
        store
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::write(Store::config_path(), self.to_json())
    }

    /// 序列化为 JSON 文本（save 与单元测试共用）。
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n  \"view\": ");
        out.push_str(&json_str(&self.view));
        out.push_str(",\n  \"theme\": ");
        out.push_str(&json_str(&self.theme));
        out.push_str(",\n  \"layout\": ");
        out.push_str(&json_str(&self.layout));
        out.push_str(",\n  \"roots\": [");
        for (i, r) in self.roots.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&json_str(&win_path(r)));
        }
        out.push_str("],\n  \"ignored\": [");
        for (i, p) in self.ignored.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&json_str(&normalize_exe_path(p)));
        }
        out.push_str("],\n  \"trash\": ");
        push_game_array(&mut out, &self.trash);
        out.push_str(",\n  \"games\": ");
        push_game_array(&mut out, &self.games);
        out.push_str("\n}\n");
        out
    }

    /// 记录一次启动
    pub fn mark_played(&mut self, id: &str) {
        if let Some(g) = self.games.get_mut(id) {
            g.plays += 1;
            g.last_played = now_secs();
        }
    }

    /// 累计一次游玩时长（游戏进程退出后调用）。
    /// seconds 为本次实际运行秒数；同时刷新 lastPlayed。
    pub fn add_play_seconds(&mut self, id: &str, seconds: u32) -> bool {
        if let Some(g) = self.games.get_mut(id) {
            g.play_seconds += seconds as i64;
            g.last_played = now_secs();
            true
        } else {
            false
        }
    }

    /// 规范化后的忽略键集合（供扫描线程使用）
    pub fn ignored_keys(&self) -> Vec<String> {
        self.ignored.iter().map(|p| normalize_exe_path(p)).collect()
    }

    /// 该主程序是否已被用户忽略
    pub fn is_ignored(&self, exe: &Path) -> bool {
        let key = normalize_exe_path(exe);
        self.ignored.iter().any(|p| normalize_exe_path(p) == key)
    }

    /// 移入回收站：记录主程序路径防止重扫复活，把条目放进回收站，不碰磁盘文件。
    pub fn trash_game(&mut self, id: &str) -> bool {
        let Some(mut game) = self.games.remove(id) else {
            return false;
        };
        if !self.is_ignored(&game.exe) {
            self.ignored.push(PathBuf::from(normalize_exe_path(&game.exe)));
        }
        game.deleted_at = now_secs();
        self.trash.insert(id.to_string(), game);
        true
    }

    /// 兼容旧调用：等同于移入回收站。
    pub fn ignore_game(&mut self, id: &str) {
        self.trash_game(id);
    }

    /// 从回收站还原：清除忽略标记并放回游戏列表。
    pub fn restore_game(&mut self, id: &str) -> bool {
        let Some(mut game) = self.trash.remove(id) else {
            return false;
        };
        let key = normalize_exe_path(&game.exe);
        self.ignored.retain(|p| normalize_exe_path(p) != key);
        game.deleted_at = 0;
        self.games.insert(id.to_string(), game);
        true
    }

    /// 彻底删除：只删掉库里的记录，磁盘上的游戏文件永远不动。
    /// 保留忽略标记，避免下次扫描又自动加回来。
    pub fn delete_forever(&mut self, id: &str) -> bool {
        let Some(game) = self.trash.remove(id) else {
            return false;
        };
        if !self.is_ignored(&game.exe) {
            self.ignored.push(PathBuf::from(normalize_exe_path(&game.exe)));
        }
        true
    }

    /// 添加一个扫描根目录，返回是否真的添加（已存在则不重复添加）。
    /// 用规范化路径比较，避免大小写/斜杠差异导致重复。
    pub fn add_root(&mut self, path: PathBuf) -> bool {
        let key = normalize_exe_path(&path);
        if self.roots.iter().any(|r| normalize_exe_path(r) == key) {
            return false;
        }
        self.roots.push(path);
        true
    }

    /// 删除扫描根目录（按索引），该目录下的游戏会移入回收站（可还原）。
    /// 只改内存中的库，**不删除磁盘上的任何文件**。
    /// 返回被移入回收站的游戏条目数。
    pub fn remove_root(&mut self, index: usize) -> usize {
        let Some(root) = self.roots.get(index).cloned() else {
            return 0;
        };
        self.roots.remove(index);
        let stale: Vec<String> = self
            .games
            .iter()
            .filter(|(_, g)| path_is_within(&g.root, &root))
            .map(|(id, _)| id.clone())
            .collect();
        let mut moved = 0;
        for id in &stale {
            if self.trash_game(id) {
                moved += 1;
            }
        }
        moved
    }
}

/// 把一组游戏写成 JSON 数组（games 与 trash 共用）。
fn push_game_array(out: &mut String, games: &HashMap<String, Game>) {
    let mut sorted: Vec<&Game> = games.values().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    if sorted.is_empty() {
        out.push_str("[]");
        return;
    }
    out.push_str("[\n");
    for (i, g) in sorted.iter().enumerate() {
        out.push_str("    {");
        out.push_str(&format!("\"id\": {}, ", json_str(&g.id)));
        out.push_str(&format!("\"name\": {}, ", json_str(&g.name)));
        out.push_str(&format!("\"exe\": {}, ", json_str(&win_path(&g.exe))));
        out.push_str(&format!("\"root\": {}, ", json_str(&win_path(&g.root))));
        out.push_str(&format!(
            "\"cover\": {}, ",
            g.cover
                .as_ref()
                .map(|c| json_str(&win_path(c)))
                .unwrap_or_else(|| "null".into())
        ));
        out.push_str(&format!(
            "\"customCover\": {}, ",
            g.custom_cover
                .as_ref()
                .map(|c| json_str(&win_path(c)))
                .unwrap_or_else(|| "null".into())
        ));
        out.push_str(&format!("\"favorite\": {}, ", g.favorite));
        out.push_str(&format!("\"plays\": {}, ", g.plays));
        out.push_str(&format!("\"lastPlayed\": {}, ", g.last_played));
        out.push_str(&format!("\"playSeconds\": {}, ", g.play_seconds));
        out.push_str(&format!("\"deletedAt\": {}", g.deleted_at));
        out.push('}');
        if i + 1 < sorted.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ]");
}

/// 从 JSON 对象还原一个游戏条目（games 与 trash 共用）。
fn parse_game(g: &JsonValue) -> Option<Game> {
    let id = g.get("id").and_then(|x| x.as_str())?;
    let exe = g.get("exe").and_then(|x| x.as_str())?;
    let mut game = Game::new(PathBuf::from(exe));
    game.id = id.to_string();
    if let Some(n) = g.get("name").and_then(|x| x.as_str()) {
        game.name = n.to_string();
    }
    game.cover = g.get("cover").and_then(|x| x.as_str()).map(PathBuf::from);
    game.custom_cover = g
        .get("customCover")
        .and_then(|x| x.as_str())
        .map(PathBuf::from);
    game.favorite = g.get("favorite").and_then(|x| x.as_bool()).unwrap_or(false);
    game.plays = g.get("plays").and_then(|x| x.as_num()).unwrap_or(0.0) as u32;
    game.last_played = g.get("lastPlayed").and_then(|x| x.as_num()).unwrap_or(0.0) as i64;
    game.play_seconds = g.get("playSeconds").and_then(|x| x.as_num()).unwrap_or(0.0) as i64;
    game.root = g
        .get("root")
        .and_then(|x| x.as_str())
        .map(PathBuf::from)
        .unwrap_or_else(|| game.dir.clone());
    game.deleted_at = g.get("deletedAt").and_then(|x| x.as_num()).unwrap_or(0.0) as i64;
    Some(game)
}

/// 合并结果统计
#[derive(Debug, Default)]
pub struct MergeResult {
    pub added: usize,
    pub removed: usize,
}

/// 判断游戏条目是否含有「用户数据」，有则不得被自动清理。
///
/// 用户数据包括：自定义封面、收藏、游玩记录（次数/时长/上次时间）、用户改过的名字。
/// 只有 plays==0 && !favorite && customCover==none && 无游玩时长 && 名字未被改过
/// 的条目才是「纯自动条目」，可以被安全清理。
fn has_user_data(g: &Game) -> bool {
    if g.favorite || g.plays > 0 || g.last_played > 0 || g.play_seconds > 0 {
        return true;
    }
    if g.custom_cover.is_some() {
        return true;
    }
    // 名字与目录默认名不同 => 用户改名了
    if let Some(dir_name) = g.dir.file_name().map(|s| s.to_string_lossy().to_string()) {
        if g.name != dir_name {
            return true;
        }
    }
    false
}

/// 合并扫描结果：
/// - 同 ID 保留名称/收藏/plays/lastPlayed/playSeconds/customCover
/// - 自动封面可更新，customCover 永不覆盖
/// - 清理本次扫描根目录下已不再识别的旧条目（不动磁盘文件）
/// - **只清理纯自动条目**：任何含用户数据的条目即使本次未扫到也保留
pub fn merge_scan_result(store: &mut Store, found: Vec<Game>, backup_cleanup: bool) -> MergeResult {
    let mut result = MergeResult::default();
    let live: HashSet<String> = found.iter().map(|g| g.id.clone()).collect();
    let roots = store.roots.clone();

    let stale: Vec<String> = store
        .games
        .iter()
        .filter(|(_, g)| roots.iter().any(|r| path_is_within(&g.root, r)))
        .filter(|(id, g)| !live.contains(id.as_str()) && !has_user_data(g))
        .map(|(id, _)| id.clone())
        .collect();

    if !stale.is_empty() {
        if backup_cleanup {
            let _ = backup_config_before_cleanup();
        }
        for id in stale {
            store.games.remove(&id);
            result.removed += 1;
        }
    }

    for g in found {
        match store.games.get_mut(&g.id) {
            Some(old) => {
                // 只更新自动探测字段，用户数据一律保留
                old.cover = g.cover.clone();
                old.exe = g.exe.clone();
                old.dir = g.dir.clone();
                old.root = g.root.clone();
            }
            None => {
                store.games.insert(g.id.clone(), g);
                result.added += 1;
            }
        }
    }
    result
}

/// path 是否位于 root 之内（含 root 自身），使用规范化 Windows 路径比较。
fn path_is_within(path: &Path, root: &Path) -> bool {
    let p = normalize_exe_path(path);
    let r = normalize_exe_path(root);
    if p == r {
        return true;
    }
    let prefix = if r.ends_with('\\') {
        r
    } else {
        format!("{}\\", r)
    };
    p.starts_with(&prefix)
}

/// 首次自动清理前备份配置（.gamelibrary.json.bak），已存在则不覆盖。
pub fn backup_config_before_cleanup() -> std::io::Result<bool> {
    let config = Store::config_path();
    let backup = PathBuf::from(format!("{}.bak", config.to_string_lossy()));
    backup_file_once(&config, &backup)
}

/// 备份一次：目标已存在或源文件不存在时不做任何事。
pub fn backup_file_once(config: &Path, backup: &Path) -> std::io::Result<bool> {
    if backup.exists() || !config.exists() {
        return Ok(false);
    }
    std::fs::copy(config, backup)?;
    Ok(true)
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 路径转为 Windows 风格。
///
/// 注意：Rust 的 PathBuf 在 Windows 上会把 `\` 转义存储，导致 to_string_lossy()
/// 输出连续的 `//`。这里先归一化连续分隔符，再统一输出单个反斜杠。
pub fn win_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::with_capacity(s.len());
    let mut prev_sep = false;
    for c in s.chars() {
        if c == '/' || c == '\\' {
            if !prev_sep {
                out.push('\\');
                prev_sep = true;
            }
        } else {
            out.push(c);
            prev_sep = false;
        }
    }
    out
}

/// 规范化主程序路径，用于忽略列表与去重比较。
/// 统一为 Windows 反斜杠、小写、去掉 `\\?\` 前缀与尾部分隔符。
pub fn normalize_exe_path(p: &Path) -> String {
    let mut s = win_path(p).to_lowercase();
    while s.starts_with("\\\\?\\") {
        s = s[4..].to_string();
    }
    while s.ends_with('\\') {
        s.pop();
    }
    s
}

/// 清理路径字符串：截断到第一个 NUL，去除首尾空白
pub fn clean_path(s: &str) -> String {
    match s.find('\0') {
        Some(i) => s[..i].trim().to_string(),
        None => s.trim().to_string(),
    }
}

/// JSON 字符串转义
pub fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// 极简 JSON 值解析（仅用于读取我们自己写出的文件）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum JsonValue {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(m) => m.get(key),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_num(&self) -> Option<f64> {
        match self {
            JsonValue::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn parse(text: &str) -> Option<JsonValue> {
        let bytes: Vec<char> = text.chars().collect();
        let mut pos = 0usize;
        let v = parse_value(&bytes, &mut pos)?;
        Some(v)
    }
}

fn skip_ws(b: &[char], p: &mut usize) {
    while *p < b.len() && b[*p].is_whitespace() {
        *p += 1;
    }
}

fn parse_value(b: &[char], p: &mut usize) -> Option<JsonValue> {
    skip_ws(b, p);
    if *p >= b.len() {
        return None;
    }
    match b[*p] {
        '{' => parse_object(b, p),
        '[' => parse_array(b, p),
        '"' => parse_string(b, p).map(JsonValue::Str),
        't' => {
            if b.get(*p..*p + 4) == Some(&['t', 'r', 'u', 'e']) {
                *p += 4;
                Some(JsonValue::Bool(true))
            } else {
                None
            }
        }
        'f' => {
            if b.get(*p..*p + 5) == Some(&['f', 'a', 'l', 's', 'e']) {
                *p += 5;
                Some(JsonValue::Bool(false))
            } else {
                None
            }
        }
        'n' => {
            if b.get(*p..*p + 4) == Some(&['n', 'u', 'l', 'l']) {
                *p += 4;
                Some(JsonValue::Null)
            } else {
                None
            }
        }
        _ => parse_number(b, p),
    }
}

fn parse_object(b: &[char], p: &mut usize) -> Option<JsonValue> {
    *p += 1; // {
    let mut map = HashMap::new();
    loop {
        skip_ws(b, p);
        if *p >= b.len() {
            return None;
        }
        if b[*p] == '}' {
            *p += 1;
            break;
        }
        let key = parse_string(b, p)?;
        skip_ws(b, p);
        if *p >= b.len() || b[*p] != ':' {
            return None;
        }
        *p += 1;
        let val = parse_value(b, p)?;
        map.insert(key, val);
        skip_ws(b, p);
        if *p < b.len() && b[*p] == ',' {
            *p += 1;
        }
    }
    Some(JsonValue::Object(map))
}

fn parse_array(b: &[char], p: &mut usize) -> Option<JsonValue> {
    *p += 1; // [
    let mut arr = Vec::new();
    loop {
        skip_ws(b, p);
        if *p >= b.len() {
            return None;
        }
        if b[*p] == ']' {
            *p += 1;
            break;
        }
        arr.push(parse_value(b, p)?);
        skip_ws(b, p);
        if *p < b.len() && b[*p] == ',' {
            *p += 1;
        }
    }
    Some(JsonValue::Array(arr))
}

fn parse_string(b: &[char], p: &mut usize) -> Option<String> {
    skip_ws(b, p);
    if *p >= b.len() || b[*p] != '"' {
        return None;
    }
    *p += 1;
    let mut s = String::new();
    while *p < b.len() {
        let c = b[*p];
        *p += 1;
        match c {
            '"' => return Some(s),
            '\\' => {
                if *p >= b.len() {
                    return None;
                }
                let e = b[*p];
                *p += 1;
                match e {
                    'n' => s.push('\n'),
                    'r' => s.push('\r'),
                    't' => s.push('\t'),
                    'u' => {
                        let hex: String = b.get(*p..*p + 4)?.iter().collect();
                        *p += 4;
                        let code = u32::from_str_radix(&hex, 16).ok()?;
                        s.push(char::from_u32(code).unwrap_or('?'));
                    }
                    other => s.push(other),
                }
            }
            c => s.push(c),
        }
    }
    None
}

fn parse_number(b: &[char], p: &mut usize) -> Option<JsonValue> {
    let start = *p;
    while *p < b.len()
        && (b[*p].is_ascii_digit() || b[*p] == '-' || b[*p] == '+' || b[*p] == '.' || b[*p] == 'e' || b[*p] == 'E')
    {
        *p += 1;
    }
    let s: String = b[start..*p].iter().collect();
    s.parse::<f64>().ok().map(JsonValue::Num)
}
