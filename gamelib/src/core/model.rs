//! 数据层：游戏模型、配置持久化、扫描、封面处理。
//!
//! 设计要点：
//! - 零第三方序列化依赖，手写极简 JSON（体积最小，编译最快）
//! - 扫描在后台线程执行，通过 channel 回传结果，不阻塞 UI
//! - 封面缓存采用 LRU，避免大图常驻内存

use std::collections::HashMap;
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
    /// id -> 游戏
    pub games: HashMap<String, Game>,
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

    pub fn load() -> Store {
        let path = Store::config_path();
        let mut store = Store {
            view: "all".into(),
            theme: "auto".into(),
            layout: "grid".into(),
            ..Default::default()
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return store;
        };
        // 极简 JSON 解析：只支持我们自己写出的扁平结构
        let Some(v) = JsonValue::parse(&text) else {
            return store;
        };
        if let Some(JsonValue::Array(arr)) = v.get("roots") {
            store.roots = arr
                .iter()
                .filter_map(|x| x.as_str().map(PathBuf::from))
                .collect();
        }
        if let Some(JsonValue::Array(arr)) = v.get("games") {
            for g in arr {
                let Some(id) = g.get("id").and_then(|x| x.as_str()) else {
                    continue;
                };
                let Some(exe) = g.get("exe").and_then(|x| x.as_str()) else {
                    continue;
                };
                let exe = PathBuf::from(exe);
                let mut game = Game::new(exe.clone());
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
                store.games.insert(game.id.clone(), game);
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
        let path = Store::config_path();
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
        out.push_str("],\n  \"games\": [\n");
        let mut sorted: Vec<&Game> = self.games.values().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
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
            out.push_str(&format!("\"playSeconds\": {}", g.play_seconds));
            out.push('}');
            if i + 1 < sorted.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ]\n}\n");
        std::fs::write(path, out)
    }

    /// 记录一次启动
    pub fn mark_played(&mut self, id: &str) {
        if let Some(g) = self.games.get_mut(id) {
            g.plays += 1;
            g.last_played = now_secs();
        }
    }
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
