//! 主窗口：布局、状态、交互。
//!
//! 窗口结构（对齐 macOS Tahoe / Apple HIG）：
//! ```text
//! ┌────────────────────────────────────────────────────────┐
//! │ ● ● ●   全部游戏 24        [搜索] [网格|列表] [＋目录] │  工具栏 52
//! ├──────────┬──────────────────────────┬──────────────────┤
//! │ 资料库   │                          │                  │
//! │  全部    │      封面网格             │   详情检查器      │
//! │  最近    │                          │                  │
//! │  收藏    │                          │                  │
//! │ 来源     │                          │                  │
//! └──────────┴──────────────────────────┴──────────────────┘
//! ```

use crate::core::{scan_all, Game, Store};
use crate::ui::render::{load_bitmap_rounded, Align, Rect, Renderer};
use crate::ui::theme::{metrics, Color, FontSpec, Theme};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use windows::core::w;
use windows::Win32::Foundation::POINT;

/// 视图类型
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    All,
    Recent,
    Favorite,
    Root(usize),
}

impl View {
    fn title(&self) -> &'static str {
        match self {
            View::All => "全部游戏",
            View::Recent => "最近游玩",
            View::Favorite => "我的收藏",
            View::Root(_) => "来源",
        }
    }
}

/// 布局模式
#[derive(Clone, Copy, PartialEq)]
pub enum Layout {
    Grid,
    List,
}

/// 交互状态
pub struct App {
    /// 鼠标位置（物理像素，与命中区域一致）
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub store: Store,
    pub theme: Theme,
    pub view: View,
    pub layout: Layout,
    pub search: String,
    pub search_focused: bool,
    /// 重命名对话框的输入内容
    pub rename_input: String,
    pub selected: Option<String>,
    pub hover_card: Option<String>,
    pub hover_sidebar: Option<Hit>,
    pub hover_menu: Option<usize>,
    pub hover_inspector: Option<&'static str>,
    pub hover_sort: Option<usize>,
    pub hover_toolbar: Option<ToolbarItem>,
    /// 悬停的交通灯（0 红 / 1 黄 / 2 绿）
    pub hover_traffic: Option<u8>,
    /// 悬停的对话框按钮
    pub hover_dialog: Option<&'static str>,
    /// 窗口是否处于激活状态（失焦时交通灯置灰、选中态降级）
    pub focused: bool,
    pub scroll: f32,
    /// 扫描结果通道
    pub scan_rx: Option<Receiver<Vec<Game>>>,
    pub scan_tx: Option<Sender<Vec<Game>>>,
    pub scanning: bool,
    pub status: String,
    /// 右键菜单（坐标为物理像素）
    pub context_menu: Option<(String, POINT)>,
    /// 排序下拉菜单是否展开
    pub sort_menu_open: bool,
    /// 模态对话框
    pub dialog: Option<Dialog>,
    pub needs_redraw: bool,
    /// 排序方式
    pub sort: Sort,
}

/// 排序方式
#[derive(Clone, Copy, PartialEq)]
pub enum Sort {
    Name,
    Recent,
    Plays,
    Added,
}

/// 工具栏可点击项
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ToolbarItem {
    Search,
    Grid,
    List,
    AddFolder,
    SortMenu,
    Theme,
}

/// 模态对话框
#[derive(Clone, Debug)]
pub enum Dialog {
    /// 重命名：(游戏 ID, 原名称)
    Rename(String, String),
    /// 移除确认：(游戏 ID, 名称)
    ConfirmRemove(String, String),
    /// 提示信息
    Info(String),
}

/// 侧栏项
#[derive(Clone, Debug)]
pub enum SidebarHit {
    View(View),
    AddFolder,
}

pub struct SidebarHitResult {
    pub hit: Option<SidebarHit>,
    pub rect: Rect,
}

impl App {
    pub fn new() -> App {
        let store = Store::load();
        let theme = match store.theme.as_str() {
            "light" => Theme::light(),
            "dark" => Theme::dark(),
            _ => detect_system_theme(),
        };
        let view = match store.view.as_str() {
            "recent" => View::Recent,
            "favorite" => View::Favorite,
            _ => View::All,
        };
        let layout = if store.layout == "list" {
            Layout::List
        } else {
            Layout::Grid
        };
        let (tx, rx) = std::sync::mpsc::channel();
        App {
            mouse_x: -1.0,
            mouse_y: -1.0,
            store,
            theme,
            view,
            layout,
            search: String::new(),
            search_focused: false,
            rename_input: String::new(),
            selected: None,
            hover_card: None,
            hover_sidebar: None,
            hover_menu: None,
            hover_inspector: None,
            hover_sort: None,
            hover_toolbar: None,
            hover_traffic: None,
            hover_dialog: None,
            focused: true,
            scroll: 0.0,
            scan_rx: Some(rx),
            scan_tx: Some(tx),
            scanning: false,
            status: "就绪".into(),
            context_menu: None,
            sort_menu_open: false,
            dialog: None,
            needs_redraw: true,
            sort: Sort::Name,
        }
    }

    /// 触发扫描（后台线程）
    pub fn start_scan(&mut self) {
        if self.scanning {
            return;
        }
        let roots = self.store.roots.clone();
        let tx = self.scan_tx.clone().unwrap();
        self.scanning = true;
        self.status = "正在扫描…".into();
        std::thread::spawn(move || {
            let found = scan_all(&roots);
            let _ = tx.send(found);
        });
        self.needs_redraw = true;
    }

    /// 轮询扫描结果
    pub fn poll_scan(&mut self) {
        if !self.scanning {
            return;
        }
        let found = match self.scan_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            Some(f) => f,
            None => return,
        };
        self.scanning = false;
        let mut added = 0;
        for g in found {
            match self.store.games.get_mut(&g.id) {
                Some(old) => {
                    // 保留用户状态，仅更新自动探测到的封面
                    if old.cover.is_none() {
                        old.cover = g.cover.clone();
                    }
                }
                None => {
                    self.store.games.insert(g.id.clone(), g);
                    added += 1;
                }
            }
        }
        self.status = format!("共 {} 个游戏（新增 {}）", self.store.games.len(), added);
        let _ = self.store.save();
        self.needs_redraw = true;
    }

    /// 当前视图下的游戏 ID 列表（已过滤 + 已排序）
    pub fn visible_ids(&self) -> Vec<String> {
        let mut list: Vec<&Game> = self
            .store
            .games
            .values()
            .filter(|g| match self.view {
                View::All => true,
                View::Recent => g.last_played > 0,
                View::Favorite => g.favorite,
                View::Root(i) => self
                    .store
                    .roots
                    .get(i)
                    .map(|r| same_root(&g.root, r))
                    .unwrap_or(false),
            })
            .filter(|g| {
                if self.search.is_empty() {
                    return true;
                }
                let q = self.search.to_lowercase();
                g.name.to_lowercase().contains(&q)
                    || g.exe.to_string_lossy().to_lowercase().contains(&q)
            })
            .collect();

        match self.sort {
            Sort::Name => list.sort_by(|a, b| a.name.cmp(&b.name)),
            Sort::Recent => list.sort_by(|a, b| b.last_played.cmp(&a.last_played)),
            Sort::Plays => list.sort_by(|a, b| b.plays.cmp(&a.plays).then(a.name.cmp(&b.name))),
            Sort::Added => list.sort_by(|a, b| b.id.cmp(&a.id)),
        }
        list.iter().map(|g| g.id.clone()).collect()
    }

    /// 视图标题
    pub fn view_title(&self) -> String {
        match self.view {
            View::Root(i) => self
                .store
                .roots
                .get(i)
                .map(|r| {
                    r.file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "来源".into())
                })
                .unwrap_or_else(|| "来源".into()),
            v => v.title().to_string(),
        }
    }

    pub fn view_count(&self) -> usize {
        self.visible_ids().len()
    }

    /// 切换主题
    pub fn toggle_theme(&mut self) {
        self.theme = if self.theme.is_dark {
            Theme::light()
        } else {
            Theme::dark()
        };
        self.store.theme = if self.theme.is_dark { "dark" } else { "light" }.into();
        let _ = self.store.save();
        self.needs_redraw = true;
    }
}

fn same_root(a: &PathBuf, b: &PathBuf) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// 检测系统主题（读注册表 AppsUseLightTheme）
pub fn detect_system_theme() -> Theme {
    use windows::Win32::Foundation::WIN32_ERROR;
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            0,
            KEY_READ,
            &mut hkey,
        );
        if status != WIN32_ERROR(0) {
            return Theme::light();
        }
        let mut value: u32 = 1;
        let mut len = std::mem::size_of::<u32>() as u32;
        let mut vtype = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            Some(&mut vtype),
            Some(&mut value as *mut u32 as *mut u8),
            Some(&mut len),
        );
        let _ = RegCloseKey(hkey);
        if res != WIN32_ERROR(0) {
            return Theme::light();
        }
        if value == 0 {
            Theme::dark()
        } else {
            Theme::light()
        }
    }
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 一帧绘制的全部上下文
pub struct Frame<'a> {
    pub r: &'a Renderer,
    pub app: &'a mut App,
    pub size: (f32, f32),
    /// DPI 缩放（逻辑 → 物理）
    pub scale: f32,
    /// 本帧命中区域（统一使用物理像素，与鼠标消息一致）
    pub hits: Vec<(Rect, Hit)>,
}

/// 可点击区域类型
#[derive(Clone, Debug)]
pub enum Hit {
    Card(String),
    Sidebar(SidebarHit),
    Toolbar(ToolbarItem),
    TrafficLight(u8),
    Close,
    InspectorButton(&'static str),
    ContextItem(usize),
    SortOption(usize),
    DialogButton(&'static str),
    DialogCancel,
}

/// 垂直居中文字的绘制基线（字号 × 0.62）
fn text_y(cy: f32, size: f32) -> f32 {
    cy - size * 0.62
}

pub fn draw(f: &mut Frame) {
    let (w, h) = f.size;
    let theme = f.app.theme;
    let r = f.r;

    let toolbar_h = metrics::TOOLBAR_H;
    let sidebar_w = metrics::SIDEBAR_W;
    let body_y = toolbar_h;
    let body_h = h - body_y;

    // 底层窗口背景
    r.fill_rect(Rect::new(0.0, 0.0, w, h), theme.window);

    // 导航层材质：工具栏与侧栏是同一种半透明材质，视觉上连成一体
    r.fill_rect(Rect::new(0.0, 0.0, w, toolbar_h), theme.chrome);
    r.fill_rect(Rect::new(0.0, body_y, sidebar_w, body_h), theme.chrome);

    // 内容区（不透明）
    let inspector_w = if f.app.selected.is_some() {
        metrics::INSPECTOR_W
    } else {
        0.0
    };
    let content_x = sidebar_w;
    let content_w = w - sidebar_w - inspector_w;
    r.fill_rect(
        Rect::new(content_x, body_y, content_w, body_h),
        theme.content,
    );
    // 工具栏下发丝线只画在内容区上方（macOS：侧栏与工具栏之间没有横线）
    r.stroke_line(
        content_x,
        toolbar_h - 0.5,
        content_x + content_w,
        toolbar_h - 0.5,
        1.0,
        theme.separator,
    );
    // 侧栏右缘发丝线（贯穿整个窗口高度）
    r.stroke_line(sidebar_w - 0.5, 0.0, sidebar_w - 0.5, h, 1.0, theme.separator);

    draw_traffic_lights(f, toolbar_h);
    draw_toolbar(f, toolbar_h, w);
    draw_sidebar(f, sidebar_w, body_y, body_h);
    draw_content(f, content_x, body_y, content_w, body_h);

    // 检查器
    if inspector_w > 0.0 {
        let ix = w - inspector_w;
        r.fill_rect(Rect::new(ix, body_y, inspector_w, body_h), theme.chrome);
        r.stroke_line(ix + 0.5, body_y, ix + 0.5, h, 1.0, theme.separator);
        draw_inspector(f, ix, body_y, inspector_w, body_h);
    }

    // 右键菜单
    if let Some((id, pt)) = f.app.context_menu.clone() {
        draw_context_menu(f, &id, pt);
    }

    // 排序下拉菜单
    if f.app.sort_menu_open {
        draw_sort_menu(f, w);
    }

    // 模态对话框（最上层）
    if let Some(dlg) = f.app.dialog.clone() {
        draw_dialog(f, dlg, w, h);
    }

    // 更新悬停状态（命中区域为物理像素，鼠标位置也是物理像素）
    update_hover(f);
}

/// 根据鼠标位置更新悬停状态
fn update_hover(f: &mut Frame) {
    // 鼠标位置是物理像素，命中矩形在 draw 内是逻辑像素 → 统一转成逻辑坐标
    let s = f.scale.max(0.01);
    let mx = f.app.mouse_x / s;
    let my = f.app.mouse_y / s;
    let mut card: Option<String> = None;
    let mut sidebar: Option<Hit> = None;
    let mut toolbar: Option<ToolbarItem> = None;
    let mut menu: Option<usize> = None;
    let mut inspector: Option<&'static str> = None;
    let mut sort: Option<usize> = None;
    let mut traffic: Option<u8> = None;
    let mut dialog: Option<&'static str> = None;

    for (r, h) in f.hits.iter() {
        if !r.contains(mx, my) {
            continue;
        }
        match h {
            Hit::Card(id) => card = Some(id.clone()),
            Hit::Sidebar(_) => sidebar = Some(h.clone()),
            Hit::Toolbar(item) => toolbar = Some(*item),
            Hit::ContextItem(idx) => menu = Some(*idx),
            Hit::InspectorButton(key) => inspector = Some(key),
            Hit::SortOption(idx) => sort = Some(*idx),
            Hit::TrafficLight(i) => traffic = Some(*i),
            Hit::DialogButton(key) => dialog = Some(key),
            _ => {}
        }
    }

    f.app.hover_card = card;
    f.app.hover_sidebar = sidebar;
    f.app.hover_toolbar = toolbar;
    f.app.hover_menu = menu;
    f.app.hover_sort = sort;
    f.app.hover_inspector = inspector;
    f.app.hover_traffic = traffic;
    f.app.hover_dialog = dialog;
}

/// 交通灯（macOS 原生行为）
///
/// - 12pt 正圆，8pt 间距，20pt 左边距
/// - 每个灯带一圈同色系深色细描边
/// - 悬停任意一个灯时，三个灯同时显示符号（× / − / +）
/// - 窗口失焦时整体置灰
fn draw_traffic_lights(f: &mut Frame, toolbar_h: f32) {
    let theme = f.app.theme;
    let d = metrics::TRAFFIC_D;
    let gap = metrics::TRAFFIC_GAP;
    let left = metrics::TRAFFIC_LEFT;
    let cy = (toolbar_h / 2.0).round();
    let active = f.app.focused;
    let group_hover = f.app.hover_traffic.is_some();

    let colors = [theme.traffic_red, theme.traffic_yellow, theme.traffic_green];
    for (i, c) in colors.iter().enumerate() {
        let cx = left + d / 2.0 + (d + gap) * i as f32;
        let base = if active { *c } else { theme.traffic_inactive };

        // 正圆（此前误用矩形渐变，渲染成方块）
        f.r.fill_circle(cx, cy, d, base);
        f.r.stroke_circle(cx, cy, d - 0.5, 1.0, base.darken(0.16));

        // 悬停符号
        if group_hover && active {
            let gc = Color::rgba(70, 24, 12, 165);
            let s = 2.5f32;
            match i {
                0 => {
                    f.r.stroke_line(cx - s, cy - s, cx + s, cy + s, 1.3, gc);
                    f.r.stroke_line(cx + s, cy - s, cx - s, cy + s, 1.3, gc);
                }
                1 => f.r.stroke_line(cx - s - 0.6, cy, cx + s + 0.6, cy, 1.4, gc),
                _ => {
                    f.r.stroke_line(cx - s - 0.4, cy, cx + s + 0.4, cy, 1.4, gc);
                    f.r.stroke_line(cx, cy - s - 0.4, cx, cy + s + 0.4, 1.4, gc);
                }
            }
        }

        // 点击热区比 12pt 圆略大（macOS 实际热区也更宽松）
        let hit = Rect::new(cx - d / 2.0 - 2.0, cy - d / 2.0 - 2.0, d + 4.0, d + 4.0);
        f.hits.push((hit, Hit::TrafficLight(i as u8)));
    }
}

/// 工具栏右侧控件的几何（供绘制与下拉菜单定位共用，避免硬编码）
struct ToolbarRects {
    add: Rect,
    sort: Rect,
    theme: Rect,
    seg: Rect,
    search: Rect,
}

fn toolbar_layout(r: &Renderer, w: f32) -> ToolbarRects {
    let cy = metrics::TOOLBAR_H / 2.0;
    let h = 28.0;
    let mut rx = w - 16.0;

    let add_label = "添加目录";
    let add_w = r.text_width(add_label, FontSpec::BODY.size, FontSpec::BODY_MEDIUM.weight) + 40.0;
    let add = Rect::new(rx - add_w, cy - h / 2.0, add_w, h);
    rx -= add_w + 8.0;

    let sort = Rect::new(rx - 30.0, cy - h / 2.0, 30.0, h);
    rx -= 30.0 + 4.0;

    let theme = Rect::new(rx - 30.0, cy - h / 2.0, 30.0, h);
    rx -= 30.0 + 8.0;

    let seg = Rect::new(rx - 68.0, cy - h / 2.0, 68.0, h);
    rx -= 68.0 + 10.0;

    let search = Rect::new(rx - 200.0, cy - h / 2.0, 200.0, h);

    ToolbarRects {
        add,
        sort,
        theme,
        seg,
        search,
    }
}

/// 工具栏内容
fn draw_toolbar(f: &mut Frame, toolbar_h: f32, w: f32) {
    let theme = f.app.theme;
    let cy = toolbar_h / 2.0;
    let rects = toolbar_layout(f.r, w);

    // 标题 + 数量
    let mut x = metrics::TRAFFIC_ZONE;
    let title = f.app.view_title();
    f.r.draw_text(
        &title,
        x,
        text_y(cy, FontSpec::TITLE.size),
        FontSpec::TITLE.size,
        FontSpec::TITLE.weight,
        theme.text,
    );
    x += f.r.text_width(&title, FontSpec::TITLE.size, FontSpec::TITLE.weight) + 8.0;
    let count = f.app.view_count().to_string();
    f.r.draw_text(
        &count,
        x,
        text_y(cy, FontSpec::CAPTION.size),
        FontSpec::CAPTION.size,
        FontSpec::CAPTION.weight,
        theme.text_tertiary,
    );

    // ── 添加目录（主要按钮） ───────────────────────────────
    let add_rect = rects.add;
    let add_hover = f.app.hover_toolbar == Some(ToolbarItem::AddFolder);
    let add_fill = if add_hover {
        theme.accent.darken(0.12)
    } else {
        theme.accent
    };
    f.r.fill_round(add_rect, metrics::RADIUS_BTN, add_fill);
    // 加号图标
    let pcx = add_rect.x + 17.0;
    let pcy = add_rect.cy();
    f.r.fill_round(Rect::new(pcx - 5.0, pcy - 0.8, 10.0, 1.6), 0.8, theme.on_accent);
    f.r.fill_round(Rect::new(pcx - 0.8, pcy - 5.0, 1.6, 10.0), 0.8, theme.on_accent);
    f.r.draw_text(
        "添加目录",
        pcx + 10.0,
        text_y(pcy, FontSpec::BODY.size),
        FontSpec::BODY.size,
        FontSpec::BODY_MEDIUM.weight,
        theme.on_accent,
    );
    f.hits.push((add_rect, Hit::Toolbar(ToolbarItem::AddFolder)));

    // ── 排序（无边框图标按钮，悬停才出底） ────────────────
    let sort_rect = rects.sort;
    let sort_hover = f.app.hover_toolbar == Some(ToolbarItem::SortMenu);
    let sort_active = sort_hover || f.app.sort_menu_open;
    if sort_active {
        f.r.fill_round(sort_rect, metrics::RADIUS_BTN, theme.control_hover);
    }
    let sc = if sort_active {
        theme.text
    } else {
        theme.text_secondary
    };
    let scx = sort_rect.cx();
    let scy = sort_rect.cy();
    for i in 0..3 {
        let lw = 12.0 - i as f32 * 3.0;
        f.r.fill_round(
            Rect::new(scx - 6.0, scy - 4.6 + i as f32 * 4.2, lw, 1.7),
            0.85,
            sc,
        );
    }
    f.hits.push((sort_rect, Hit::Toolbar(ToolbarItem::SortMenu)));

    // ── 主题切换 ──────────────────────────────────────────
    let theme_rect = rects.theme;
    let theme_hover = f.app.hover_toolbar == Some(ToolbarItem::Theme);
    if theme_hover {
        f.r.fill_round(theme_rect, metrics::RADIUS_BTN, theme.control_hover);
    }
    let tc = if theme_hover {
        theme.text
    } else {
        theme.text_secondary
    };
    let tcx = theme_rect.cx();
    let tcy = theme_rect.cy();
    if theme.is_dark {
        f.r.fill_polygon(&crescent_points(tcx, tcy, 6.2), tc);
    } else {
        f.r.stroke_circle(tcx, tcy, 6.4, 1.3, tc);
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0;
            let (s, c) = (a.sin(), a.cos());
            f.r.stroke_line(
                tcx + c * 5.4,
                tcy + s * 5.4,
                tcx + c * 7.2,
                tcy + s * 7.2,
                1.3,
                tc,
            );
        }
    }
    f.hits.push((theme_rect, Hit::Toolbar(ToolbarItem::Theme)));

    // ── 视图切换（分段控件） ──────────────────────────────
    let seg_rect = rects.seg;
    f.r.fill_round(seg_rect, metrics::RADIUS_BTN, theme.control_fill);
    let half = seg_rect.w / 2.0;
    for (i, (lay, item)) in [(Layout::Grid, ToolbarItem::Grid), (Layout::List, ToolbarItem::List)]
        .iter()
        .enumerate()
    {
        let is_sel = f.app.layout == *lay;
        let is_hover = f.app.hover_toolbar == Some(*item);
        let sub = Rect::new(
            seg_rect.x + 2.0 + half * i as f32,
            seg_rect.y + 2.0,
            half - 2.0,
            seg_rect.h - 4.0,
        );
        if is_sel {
            f.r.shadow_round(sub, 4.5, 3.0, theme.shadow);
            f.r.fill_round(sub, 4.5, theme.card);
        } else if is_hover {
            f.r.fill_round(sub, 4.5, theme.control_hover);
        }
        let icon_c = if is_sel {
            theme.text
        } else {
            theme.text_secondary
        };
        match item {
            ToolbarItem::Grid => draw_grid_icon(f, sub.cx(), sub.cy(), icon_c),
            ToolbarItem::List => draw_list_icon(f, sub.cx(), sub.cy(), icon_c),
            _ => {}
        }
        f.hits.push((sub, Hit::Toolbar(*item)));
    }

    // ── 搜索框（macOS：淡填充无边框，聚焦时强调色环） ─────
    let search_rect = rects.search;
    f.r.fill_round(search_rect, metrics::RADIUS_FIELD, theme.control_fill);
    if f.app.search_focused {
        f.r.stroke_round(search_rect, metrics::RADIUS_FIELD, 2.0, theme.accent);
    }
    let sx = search_rect.x + 15.0;
    let sy = search_rect.cy();
    let ic = if f.app.search_focused {
        theme.text_secondary
    } else {
        theme.text_tertiary
    };
    f.r.stroke_circle(sx, sy - 0.6, 8.4, 1.3, ic);
    f.r.stroke_line(sx + 2.9, sy + 2.3, sx + 5.2, sy + 4.6, 1.4, ic);

    let text_x = sx + 11.0;
    if f.app.search.is_empty() {
        f.r.draw_text(
            "搜索游戏",
            text_x,
            text_y(sy, FontSpec::BODY.size),
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            theme.text_tertiary,
        );
    } else {
        f.r.draw_text(
            &f.app.search.clone(),
            text_x,
            text_y(sy, FontSpec::BODY.size),
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            theme.text,
        );
        // 清除按钮：macOS 风格小圆 + ×
        let cx2 = search_rect.right() - 14.0;
        f.r.fill_circle(cx2, sy, 14.0, theme.control_hover);
        f.r.stroke_line(cx2 - 2.8, sy - 2.8, cx2 + 2.8, sy + 2.8, 1.3, theme.text_secondary);
        f.r.stroke_line(cx2 + 2.8, sy - 2.8, cx2 - 2.8, sy + 2.8, 1.3, theme.text_secondary);
    }
    f.hits.push((search_rect, Hit::Toolbar(ToolbarItem::Search)));
}

/// 月牙轮廓（用于深色模式图标）
fn crescent_points(cx: f32, cy: f32, r: f32) -> Vec<(f32, f32)> {
    // 挖去的圆：圆心偏移到右上，半径略小
    let ox = r * 0.46;
    let oy = -r * 0.32;
    let ri = r * 0.88;
    let d = (ox * ox + oy * oy).sqrt();
    if d < 1e-4 || d + ri <= r {
        // 退化：返回整圆
        return (0..24)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 24.0;
                (cx + a.cos() * r, cy + a.sin() * r)
            })
            .collect();
    }
    let phi = oy.atan2(ox);
    let cos_a = ((r * r + d * d - ri * ri) / (2.0 * r * d)).clamp(-1.0, 1.0);
    let alpha = cos_a.acos();
    let psi = (-oy).atan2(-ox);
    let cos_b = ((ri * ri + d * d - r * r) / (2.0 * ri * d)).clamp(-1.0, 1.0);
    let beta = cos_b.acos();

    let mut pts = Vec::with_capacity(48);
    // 外圆上位于挖去圆之外的那段弧
    let a0 = phi + alpha;
    let a1 = phi + std::f32::consts::TAU - alpha;
    let n = 24;
    for i in 0..=n {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        pts.push((cx + a.cos() * r, cy + a.sin() * r));
    }
    // 挖去圆上位于外圆之内的那段弧（反向）
    let b0 = psi + beta;
    let b1 = psi - beta;
    for i in 0..=n {
        let b = b0 + (b1 - b0) * i as f32 / n as f32;
        pts.push((cx + ox + b.cos() * ri, cy + oy + b.sin() * ri));
    }
    pts
}

fn draw_grid_icon(f: &mut Frame, cx: f32, cy: f32, c: Color) {
    let s = 3.8;
    let g = 1.8;
    for ix in 0..2 {
        for iy in 0..2 {
            let x = cx - s - g / 2.0 + (s + g) * ix as f32;
            let y = cy - s - g / 2.0 + (s + g) * iy as f32;
            f.r.fill_round(Rect::new(x, y, s, s), 1.3, c);
        }
    }
}

fn draw_list_icon(f: &mut Frame, cx: f32, cy: f32, c: Color) {
    for i in 0..3 {
        let y = cy - 5.2 + 4.2 * i as f32;
        f.r.fill_round(Rect::new(cx - 6.5, y, 13.0, 1.8), 0.9, c);
    }
}

/// 侧栏
fn draw_sidebar(f: &mut Frame, w: f32, y0: f32, h: f32) {
    let theme = f.app.theme;
    let inset = metrics::SIDEBAR_INSET;
    let row_h = metrics::SIDEBAR_ROW_H;
    let label_x = inset + 34.0;
    let mut y = y0 + 12.0;

    // 资料库分组
    f.r.draw_text(
        "资料库",
        inset + 8.0,
        y,
        FontSpec::GROUP.size,
        FontSpec::GROUP.weight,
        theme.text_tertiary,
    );
    y += 22.0;

    let items = [
        (View::All, IconKind::Grid),
        (View::Recent, IconKind::Clock),
        (View::Favorite, IconKind::Star),
    ];
    for (view, icon) in items {
        let is_sel = f.app.view == view;
        let is_hover = matches!(
            f.app.hover_sidebar,
            Some(Hit::Sidebar(SidebarHit::View(v))) if v == view
        );
        let rect = Rect::new(inset, y, w - inset * 2.0, row_h);
        draw_sidebar_row_bg(f, rect, is_sel, is_hover);
        let (icon_c, text_c, weight) = row_colors(f, is_sel);
        draw_sidebar_icon(f, icon, inset + 18.0, y + row_h / 2.0, icon_c);
        f.r.draw_text(
            view.title(),
            label_x,
            text_y(y + row_h / 2.0, FontSpec::BODY.size),
            FontSpec::BODY.size,
            weight,
            text_c,
        );
        f.hits.push((rect, Hit::Sidebar(SidebarHit::View(view))));
        y += row_h + 2.0;
    }

    // 来源分组
    y += 16.0;
    f.r.draw_text(
        "来源",
        inset + 8.0,
        y,
        FontSpec::GROUP.size,
        FontSpec::GROUP.weight,
        theme.text_tertiary,
    );
    y += 22.0;

    let roots = f.app.store.roots.clone();
    for (i, root) in roots.iter().enumerate() {
        let is_sel = matches!(f.app.view, View::Root(x) if x == i);
        let is_hover = matches!(
            f.app.hover_sidebar,
            Some(Hit::Sidebar(SidebarHit::View(View::Root(x)))) if x == i
        );
        let rect = Rect::new(inset, y, w - inset * 2.0, row_h);
        draw_sidebar_row_bg(f, rect, is_sel, is_hover);
        let (icon_c, text_c, weight) = row_colors(f, is_sel);
        let name = root
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| root.to_string_lossy().to_string());
        let count = f
            .app
            .store
            .games
            .values()
            .filter(|g| same_root(&g.root, root))
            .count();
        draw_sidebar_icon(f, IconKind::Folder, inset + 18.0, y + row_h / 2.0, icon_c);
        f.r.draw_text_ellipsis(
            &name,
            Rect::new(label_x, text_y(y + row_h / 2.0, FontSpec::BODY.size), rect.right() - label_x - 40.0, 18.0),
            FontSpec::BODY.size,
            weight,
            text_c,
        );
        let ctext = count.to_string();
        let cw = f.r.text_width(&ctext, FontSpec::CAPTION.size, FontSpec::CAPTION.weight);
        f.r.draw_text(
            &ctext,
            rect.right() - cw - 10.0,
            text_y(y + row_h / 2.0, FontSpec::CAPTION.size),
            FontSpec::CAPTION.size,
            FontSpec::CAPTION.weight,
            if is_sel && f.app.focused {
                theme.on_accent
            } else {
                theme.text_tertiary
            },
        );
        f.hits.push((rect, Hit::Sidebar(SidebarHit::View(View::Root(i)))));
        y += row_h + 2.0;
    }

    // 底部：添加目录 + 版本
    let mut by = y0 + h - 64.0;
    let add_rect = Rect::new(inset, by, w - inset * 2.0, 30.0);
    let add_hover = matches!(
        f.app.hover_sidebar,
        Some(Hit::Sidebar(SidebarHit::AddFolder))
    );
    if add_hover {
        f.r.fill_round(add_rect, metrics::RADIUS_BTN, theme.control_hover);
    }
    draw_sidebar_icon(f, IconKind::Plus, inset + 18.0, by + 15.0, theme.accent);
    f.r.draw_text(
        "添加游戏目录",
        label_x,
        text_y(by + 15.0, FontSpec::BODY.size),
        FontSpec::BODY.size,
        FontSpec::BODY.weight,
        theme.text,
    );
    f.hits.push((add_rect, Hit::Sidebar(SidebarHit::AddFolder)));

    by += 36.0;
    f.r.draw_text(
        "游戏库 v3.0",
        inset + 8.0,
        by,
        FontSpec::CAPTION.size,
        FontSpec::CAPTION.weight,
        theme.text_tertiary,
    );
}

/// 侧栏行底色：选中 = 强调色实底（窗口激活时）或淡填充（失焦时）
fn draw_sidebar_row_bg(f: &mut Frame, rect: Rect, is_sel: bool, is_hover: bool) {
    let theme = f.app.theme;
    if is_sel {
        if f.app.focused {
            f.r.fill_round(rect, metrics::RADIUS_BTN, theme.accent);
        } else {
            f.r.fill_round(rect, metrics::RADIUS_BTN, theme.control_hover);
        }
    } else if is_hover {
        f.r.fill_round(rect, metrics::RADIUS_BTN, theme.control_hover);
    }
}

/// 侧栏行前景色
fn row_colors(f: &Frame, is_sel: bool) -> (Color, Color, u16) {
    let theme = f.app.theme;
    if is_sel && f.app.focused {
        (theme.on_accent, theme.on_accent, 600)
    } else if is_sel {
        (theme.text_secondary, theme.text, 600)
    } else {
        (theme.text_secondary, theme.text, 400)
    }
}

/// 侧栏图标（16pt 视觉尺寸，SF Symbols 风格）
#[derive(Clone, Copy, PartialEq)]
enum IconKind {
    Grid,
    Clock,
    Star,
    Folder,
    Plus,
}

fn draw_sidebar_icon(f: &mut Frame, kind: IconKind, cx: f32, cy: f32, c: Color) {
    let r = f.r;
    match kind {
        IconKind::Grid => {
            let s = 3.7;
            let g = 1.7;
            for ix in 0..2 {
                for iy in 0..2 {
                    r.fill_round(
                        Rect::new(
                            cx - s - g / 2.0 + (s + g) * ix as f32,
                            cy - s - g / 2.0 + (s + g) * iy as f32,
                            s,
                            s,
                        ),
                        1.2,
                        c,
                    );
                }
            }
        }
        IconKind::Clock => {
            r.stroke_circle(cx, cy, 11.6, 1.3, c);
            r.stroke_line(cx, cy, cx, cy - 3.4, 1.3, c);
            r.stroke_line(cx, cy, cx + 2.6, cy + 1.4, 1.3, c);
        }
        IconKind::Star => {
            r.fill_star(cx, cy, 6.4, c);
        }
        IconKind::Folder => {
            // 标签页 + 主体
            r.fill_round(Rect::new(cx - 6.4, cy - 5.2, 6.2, 4.0), 1.4, c);
            r.fill_round(Rect::new(cx - 6.4, cy - 3.0, 12.8, 8.6), 1.8, c);
        }
        IconKind::Plus => {
            r.fill_round(Rect::new(cx - 5.4, cy - 0.85, 10.8, 1.7), 0.85, c);
            r.fill_round(Rect::new(cx - 0.85, cy - 5.4, 1.7, 10.8), 0.85, c);
        }
    }
}

/// 内容区（网格 / 列表）
fn draw_content(f: &mut Frame, x0: f32, y0: f32, w: f32, h: f32) {
    let theme = f.app.theme;
    let ids = f.app.visible_ids();

    if ids.is_empty() {
        // 空状态：圆角方形图标 + 标题 + 提示
        let cx = x0 + w / 2.0;
        let cy = y0 + h / 2.0 - 24.0;
        let icon = 68.0;
        let icon_rect = Rect::new(cx - icon / 2.0, cy - icon - 14.0, icon, icon);
        f.r.fill_round(icon_rect, 16.0, theme.control_fill);
        draw_grid_icon(f, cx, icon_rect.cy(), theme.text_tertiary);
        f.r.draw_text_aligned(
            if f.app.store.roots.is_empty() {
                "还没有游戏"
            } else if !f.app.search.is_empty() {
                "没有匹配的游戏"
            } else {
                "这个分类是空的"
            },
            cx,
            cy,
            17.0,
            600,
            theme.text,
            Align::Center,
        );
        let hint = if f.app.store.roots.is_empty() {
            "点击左下角「添加游戏目录」开始整理你的游戏"
        } else {
            "试试切换分类，或添加更多目录"
        };
        f.r.draw_text_aligned(
            hint,
            cx,
            cy + 26.0,
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            theme.text_tertiary,
            Align::Center,
        );
        return;
    }

    match f.app.layout {
        Layout::Grid => draw_grid(f, x0, y0, w, h, &ids),
        Layout::List => draw_list(f, x0, y0, w, h, &ids),
    }
}

/// 网格布局
fn draw_grid(f: &mut Frame, x0: f32, y0: f32, w: f32, h: f32, ids: &[String]) {
    let theme = f.app.theme;
    let pad = metrics::CONTENT_PAD;
    let avail_w = w - pad * 2.0;

    // 计算列数：封面宽在 [MIN, MAX] 之间
    let min_w = metrics::CARD_MIN_W;
    let gap = metrics::GRID_GAP;
    let mut cols = ((avail_w + gap) / (min_w + gap)).floor() as i32;
    cols = cols.max(1).min(12);
    let card_w = ((avail_w - gap * (cols - 1) as f32) / cols as f32)
        .clamp(min_w, metrics::CARD_MAX_W);
    let cover_h = (card_w * 1.5).round(); // 2:3 比例
    let label_h = 34.0;
    let cell_h = cover_h + label_h;
    let row_gap = 22.0;

    // 滚动
    let total_h = ((ids.len() as i32 + cols - 1) / cols) as f32 * (cell_h + row_gap);
    let max_scroll = (total_h - (h - pad * 2.0)).max(0.0);
    f.app.scroll = f.app.scroll.clamp(0.0, max_scroll);

    let start_x = x0 + pad + (avail_w - (card_w * cols as f32 + gap * (cols - 1) as f32)) / 2.0;
    let start_y = y0 + pad - f.app.scroll;

    // 裁剪区域
    f.r.push_round_clip(Rect::new(x0, y0, w, h), 0.0);

    for (i, id) in ids.iter().enumerate() {
        let Some(game) = f.app.store.games.get(id).cloned() else {
            continue;
        };
        let col = i as i32 % cols;
        let row = i as i32 / cols;
        let cx = start_x + col as f32 * (card_w + gap);
        let cy = start_y + row as f32 * (cell_h + row_gap);
        if cy > y0 + h || cy + cell_h < y0 {
            continue;
        }
        draw_card(f, &game, Rect::new(cx, cy, card_w, cover_h), card_w, label_h);
    }

    f.r.pop_clip();

    // 滚动条（macOS 覆盖式细滑块）
    if max_scroll > 0.0 {
        let track_h = h - pad * 2.0;
        let thumb_h = (track_h * track_h / total_h).max(32.0);
        let t = f.app.scroll / max_scroll;
        let tx = x0 + w - 9.0;
        let ty = y0 + pad + (track_h - thumb_h) * t;
        f.r.fill_round(Rect::new(tx, ty, 5.0, thumb_h), 2.5, theme.scrollbar);
    }
}

/// 单个卡片
fn draw_card(f: &mut Frame, game: &Game, rect: Rect, card_w: f32, label_h: f32) {
    let theme = f.app.theme;
    let is_sel = f.app.selected.as_deref() == Some(game.id.as_str());
    let is_hover = f.app.hover_card.as_deref() == Some(game.id.as_str());

    // 常驻柔和阴影，悬停/选中时加深
    let spread = if is_sel || is_hover { 11.0 } else { 6.0 };
    f.r.shadow_round(rect, metrics::RADIUS_CARD, spread, theme.shadow);

    // 封面
    if let Some(bmp) = get_cover_bitmap(f, game, rect.w as u32, rect.h as u32) {
        f.r.draw_image_fit(&bmp, rect);
    } else {
        let (c1, c2) = placeholder_colors(&game.name);
        f.r.fill_round_gradient(rect, metrics::RADIUS_CARD, c1, c2);
        let initial = game
            .name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        f.r.draw_text_aligned(
            &initial,
            rect.cx(),
            rect.cy() - card_w * 0.21,
            card_w * 0.42,
            600,
            Color::rgba(255, 255, 255, 215),
            Align::Center,
        );
    }

    // 悬停：圆角压暗 + 播放按钮（三角形）
    if is_hover {
        f.r.fill_round(rect, metrics::RADIUS_CARD, Color::rgba(0, 0, 0, 58));
        let bs = 38.0;
        f.r.fill_circle(rect.cx(), rect.cy(), bs, Color::rgba(255, 255, 255, 240));
        let t = 5.8;
        f.r.fill_polygon(
            &[
                (rect.cx() - t * 0.72, rect.cy() - t),
                (rect.cx() + t * 0.95, rect.cy()),
                (rect.cx() - t * 0.72, rect.cy() + t),
            ],
            Color::rgb(28, 28, 30),
        );
    }

    // 选中环
    if is_sel {
        f.r.stroke_round(rect, metrics::RADIUS_CARD, 2.5, theme.accent);
    }

    // 收藏角标
    if game.favorite {
        star_badge(f, rect.right() - 15.0, rect.y + 15.0);
    }

    // 名称
    f.r.draw_text_ellipsis(
        &game.name,
        Rect::new(rect.x, rect.bottom() + 7.0, rect.w, 18.0),
        FontSpec::BODY.size,
        if is_sel {
            FontSpec::BODY_SEMIBOLD.weight
        } else {
            FontSpec::BODY_MEDIUM.weight
        },
        theme.text,
    );

    // 副标题：游玩信息
    let sub = if game.plays > 0 {
        format!("游玩 {} 次", game.plays)
    } else {
        "未游玩".to_string()
    };
    f.r.draw_text_ellipsis(
        &sub,
        Rect::new(rect.x, rect.bottom() + 24.0, rect.w, 15.0),
        FontSpec::CAPTION.size,
        FontSpec::CAPTION.weight,
        theme.text_tertiary,
    );

    // 命中区域包含封面与文字
    f.hits.push((
        Rect::new(rect.x, rect.y, rect.w, rect.h + label_h),
        Hit::Card(game.id.clone()),
    ));
}

/// 收藏角标
fn star_badge(f: &mut Frame, cx: f32, cy: f32) {
    f.r.fill_circle(cx, cy, 21.0, Color::rgba(0, 0, 0, 78));
    f.r.fill_star(cx, cy + 0.3, 5.8, Color::rgb(255, 206, 68));
}

/// 列表布局
fn draw_list(f: &mut Frame, x0: f32, y0: f32, w: f32, h: f32, ids: &[String]) {
    let theme = f.app.theme;
    let pad = metrics::CONTENT_PAD;
    let row_h = 58.0;
    let list_w = (w - pad * 2.0).min(820.0);
    let start_x = x0 + pad + (w - pad * 2.0 - list_w) / 2.0;
    let total_h = ids.len() as f32 * row_h;
    let max_scroll = (total_h - (h - pad * 2.0)).max(0.0);
    f.app.scroll = f.app.scroll.clamp(0.0, max_scroll);
    let start_y = y0 + pad - f.app.scroll;

    f.r.push_round_clip(Rect::new(x0, y0, w, h), 0.0);

    for (i, id) in ids.iter().enumerate() {
        let Some(game) = f.app.store.games.get(id).cloned() else {
            continue;
        };
        let y = start_y + i as f32 * row_h;
        if y > y0 + h || y + row_h < y0 {
            continue;
        }
        let is_sel = f.app.selected.as_deref() == Some(game.id.as_str());
        let is_hover = f.app.hover_card.as_deref() == Some(game.id.as_str());
        let row = Rect::new(start_x, y, list_w, row_h - 6.0);
        let emphasized = is_sel && f.app.focused;

        if is_sel {
            f.r.fill_round(
                row,
                metrics::RADIUS_BTN,
                if emphasized {
                    theme.accent
                } else {
                    theme.control_hover
                },
            );
        } else if is_hover {
            f.r.fill_round(row, metrics::RADIUS_BTN, theme.control_hover);
        }

        let name_c = if emphasized {
            theme.on_accent
        } else {
            theme.text
        };
        let sub_c = if emphasized {
            theme.on_accent.mix(theme.accent, 0.25)
        } else {
            theme.text_tertiary
        };

        // 缩略图
        let th = 40.0;
        let tr = Rect::new(row.x + 9.0, row.y + (row.h - th) / 2.0, th, th);
        if let Some(bmp) = get_cover_bitmap(f, &game, th as u32, th as u32) {
            f.r.draw_image_fit(&bmp, tr);
        } else {
            let (c1, c2) = placeholder_colors(&game.name);
            f.r.fill_round_gradient(tr, 6.0, c1, c2);
            let initial = game
                .name
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            f.r.draw_text_aligned(
                &initial,
                tr.cx(),
                tr.cy() - 9.5,
                16.0,
                600,
                Color::rgba(255, 255, 255, 220),
                Align::Center,
            );
        }

        // 名称
        f.r.draw_text_ellipsis(
            &game.name,
            Rect::new(tr.right() + 12.0, row.y + 10.0, list_w * 0.5, 18.0),
            FontSpec::BODY.size,
            if is_sel {
                FontSpec::BODY_SEMIBOLD.weight
            } else {
                FontSpec::BODY_MEDIUM.weight
            },
            name_c,
        );
        // 路径
        f.r.draw_text_ellipsis(
            &game.dir.to_string_lossy(),
            Rect::new(tr.right() + 12.0, row.y + 29.0, list_w * 0.55, 15.0),
            FontSpec::CAPTION.size,
            FontSpec::CAPTION.weight,
            sub_c,
        );
        // 右列：游玩信息
        let info = if game.plays > 0 {
            format!("游玩 {} 次", game.plays)
        } else {
            "未游玩".into()
        };
        let iw = f.r.text_width(&info, FontSpec::CAPTION.size, FontSpec::CAPTION.weight);
        f.r.draw_text(
            &info,
            row.right() - iw - (if game.favorite { 40.0 } else { 14.0 }),
            text_y(row.cy(), FontSpec::CAPTION.size),
            FontSpec::CAPTION.size,
            FontSpec::CAPTION.weight,
            sub_c,
        );

        if game.favorite {
            star_badge(f, row.right() - 22.0, row.cy());
        }

        f.hits.push((row, Hit::Card(game.id.clone())));
    }

    f.r.pop_clip();

    if max_scroll > 0.0 {
        let track_h = h - pad * 2.0;
        let thumb_h = (track_h * track_h / total_h).max(32.0);
        let t = f.app.scroll / max_scroll;
        let tx = x0 + w - 9.0;
        let ty = y0 + pad + (track_h - thumb_h) * t;
        f.r.fill_round(Rect::new(tx, ty, 5.0, thumb_h), 2.5, theme.scrollbar);
    }
}

/// 占位图配色（与 core::scan 的算法一致）
fn placeholder_colors(name: &str) -> (Color, Color) {
    let mut h: u32 = 2166136261;
    for b in name.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(16777619);
    }
    let hue = (h % 360) as f32;
    let c1 = hsv(hue, 0.55, 0.46);
    let c2 = hsv((hue + 28.0) % 360.0, 0.62, 0.28);
    (c1, c2)
}

fn hsv(h: f32, s: f32, v: f32) -> Color {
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
    Color::rgb(
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    )
}

/// 获取封面位图（含缓存），生成带圆角 alpha 遮罩的版本
fn get_cover_bitmap(
    f: &mut Frame,
    game: &Game,
    out_w: u32,
    out_h: u32,
) -> Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap> {
    let path = game.effective_cover()?.clone();
    let scale = f.r.dpi_scale;
    // 按物理像素生成，保证在高 DPI 下清晰
    let pw = ((out_w as f32 * scale).round() as u32).max(1);
    let ph = ((out_h as f32 * scale).round() as u32).max(1);
    // 圆角半径必须与绘制时的 RADIUS_CARD 一致（此前误乘 2，封面圆角过大）
    let radius = metrics::RADIUS_CARD * scale;
    let key = format!("{}|{}x{}", path.to_string_lossy(), pw, ph);
    if let Some(b) = f.r.images.borrow().get(&key) {
        return Some(b.clone());
    }
    let bmp = load_bitmap_rounded(&f.r.target, &path, radius, pw, ph).ok()?;
    // 缓存上限 100 张，超出后清空一半
    {
        let mut cache = f.r.images.borrow_mut();
        if cache.len() > 100 {
            let keys: Vec<String> = cache.keys().take(50).cloned().collect();
            for k in keys {
                cache.remove(&k);
            }
        }
        cache.insert(key, bmp.clone());
    }
    Some(bmp)
}

/// 右侧检查器
fn draw_inspector(f: &mut Frame, x: f32, y0: f32, w: f32, _h: f32) {
    let theme = f.app.theme;
    let Some(id) = f.app.selected.clone() else {
        return;
    };
    let Some(game) = f.app.store.games.get(&id).cloned() else {
        return;
    };

    let pad = 20.0;
    let mut y = y0 + 22.0;

    // 大封面
    let cover_w = (w - pad * 2.0).min(160.0);
    let cover_h = (cover_w * 1.5).round();
    let cover_rect = Rect::new(x + (w - cover_w) / 2.0, y, cover_w, cover_h);
    f.r.shadow_round(cover_rect, metrics::RADIUS_CARD, 10.0, theme.shadow);
    if let Some(bmp) = get_cover_bitmap(f, &game, cover_w as u32, cover_h as u32) {
        f.r.draw_image_fit(&bmp, cover_rect);
    } else {
        let (c1, c2) = placeholder_colors(&game.name);
        f.r.fill_round_gradient(cover_rect, metrics::RADIUS_CARD, c1, c2);
        let initial = game
            .name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        f.r.draw_text_aligned(
            &initial,
            cover_rect.cx(),
            cover_rect.cy() - 26.0,
            52.0,
            600,
            Color::rgba(255, 255, 255, 215),
            Align::Center,
        );
    }
    y += cover_h + 16.0;

    // 名称（居中）
    f.r.draw_text_ellipsis_aligned(
        &game.name,
        Rect::new(x + pad, y, w - pad * 2.0, 22.0),
        FontSpec::HEADING.size,
        FontSpec::HEADING.weight,
        theme.text,
        Align::Center,
    );
    y += 24.0;

    // 路径（居中）
    f.r.draw_text_ellipsis_aligned(
        &game.dir.to_string_lossy(),
        Rect::new(x + pad, y, w - pad * 2.0, 16.0),
        FontSpec::CAPTION.size,
        FontSpec::CAPTION.weight,
        theme.text_tertiary,
        Align::Center,
    );
    y += 26.0;

    // 主操作
    let btn_h = 30.0;
    let bw = (w - pad * 2.0 - 8.0) / 2.0;
    let launch_rect = Rect::new(x + pad, y, bw, btn_h);
    let launch_hover = f.app.hover_inspector.as_deref() == Some("launch");
    f.r.fill_round(
        launch_rect,
        metrics::RADIUS_BTN,
        if launch_hover {
            theme.accent.darken(0.12)
        } else {
            theme.accent
        },
    );
    f.r.draw_text_aligned(
        "启动",
        launch_rect.cx(),
        text_y(launch_rect.cy(), FontSpec::BODY.size),
        FontSpec::BODY.size,
        FontSpec::BODY_MEDIUM.weight,
        theme.on_accent,
        Align::Center,
    );
    f.hits.push((launch_rect, Hit::InspectorButton("launch")));

    let folder_rect = Rect::new(x + pad + bw + 8.0, y, bw, btn_h);
    let folder_hover = f.app.hover_inspector.as_deref() == Some("folder");
    f.r.fill_round(
        folder_rect,
        metrics::RADIUS_BTN,
        if folder_hover {
            theme.control_hover
        } else {
            theme.control_fill
        },
    );
    f.r.draw_text_aligned(
        "打开目录",
        folder_rect.cx(),
        text_y(folder_rect.cy(), FontSpec::BODY.size),
        FontSpec::BODY.size,
        FontSpec::BODY_MEDIUM.weight,
        theme.text,
        Align::Center,
    );
    f.hits.push((folder_rect, Hit::InspectorButton("folder")));
    y += btn_h + 20.0;

    // 统计（macOS 键值列表）
    let rows: Vec<(&str, String)> = vec![
        ("游玩次数", game.plays.to_string()),
        (
            "上次游玩",
            if game.last_played > 0 {
                relative_time(game.last_played)
            } else {
                "从未".into()
            },
        ),
        (
            "总时长",
            if game.play_seconds > 0 {
                format!("{:.1} 小时", game.play_seconds as f32 / 3600.0)
            } else {
                "—".into()
            },
        ),
        (
            "收藏",
            if game.favorite { "是".into() } else { "否".into() },
        ),
    ];
    for (k, v) in rows {
        f.r.draw_text(
            k,
            x + pad,
            y,
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            theme.text_secondary,
        );
        let vw = f.r.text_width(&v, FontSpec::BODY.size, FontSpec::BODY.weight);
        f.r.draw_text(
            &v,
            x + w - pad - vw,
            y,
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            theme.text,
        );
        y += 24.0;
    }

    y += 10.0;

    // 次要操作（macOS 分组内嵌列表）
    let actions: [(&str, &str); 3] = [
        ("编辑名称…", "rename"),
        ("设置封面…", "cover"),
        ("从库中移除…", "remove"),
    ];
    let row_h = 30.0;
    let group_h = row_h * actions.len() as f32;
    let group_rect = Rect::new(x + pad, y, w - pad * 2.0, group_h);
    f.r.fill_round(group_rect, metrics::RADIUS_PANEL, theme.control_fill);
    for (i, (label, key)) in actions.iter().enumerate() {
        let rect = Rect::new(x + pad, y + row_h * i as f32, w - pad * 2.0, row_h);
        let is_hover = f.app.hover_inspector.as_deref() == Some(*key);
        if is_hover {
            // 悬停只填内缩后的行，保持分组圆角
            let inner = rect.inset(1.0, 0.0);
            f.r.fill_round(inner, if i == 0 || i == actions.len() - 1 { 6.0 } else { 0.0 }, theme.control_hover);
        }
        if i > 0 {
            f.r.stroke_line(
                rect.x + 12.0,
                rect.y + 0.5,
                rect.right() - 12.0,
                rect.y + 0.5,
                1.0,
                theme.separator,
            );
        }
        let c = if *key == "remove" {
            theme.destructive
        } else {
            theme.accent
        };
        f.r.draw_text(
            label,
            rect.x + 12.0,
            text_y(rect.cy(), FontSpec::BODY.size),
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            c,
        );
        f.hits.push((rect, Hit::InspectorButton(key)));
    }
}

/// 相对时间
pub fn relative_time(ts: i64) -> String {
    let now = crate::core::now_secs();
    let diff = now - ts;
    if diff < 60 {
        "刚刚".into()
    } else if diff < 3600 {
        format!("{} 分钟前", diff / 60)
    } else if diff < 86400 {
        format!("{} 小时前", diff / 3600)
    } else if diff < 86400 * 30 {
        format!("{} 天前", diff / 86400)
    } else {
        format!("{} 天前", diff / 86400)
    }
}

/// 菜单面板底（阴影 + 材质 + 发丝线）
fn menu_panel(f: &mut Frame, rect: Rect) {
    let theme = f.app.theme;
    // 菜单需要比卡片更重的投影，才能从内容里"浮"出来
    let shadow = if theme.is_dark {
        Color::rgba(0, 0, 0, 190)
    } else {
        Color::rgba(0, 0, 0, 105)
    };
    f.r.shadow_round(rect, metrics::RADIUS_PANEL, 16.0, shadow);
    f.r.fill_round(rect, metrics::RADIUS_PANEL, theme.card);
    f.r.stroke_round(rect, metrics::RADIUS_PANEL, 1.0, theme.stroke);
}

/// 排序下拉菜单
fn draw_sort_menu(f: &mut Frame, w: f32) {
    let theme = f.app.theme;
    let items: [(&str, Sort); 4] = [
        ("按名称", Sort::Name),
        ("按最近游玩", Sort::Recent),
        ("按游玩次数", Sort::Plays),
        ("按添加时间", Sort::Added),
    ];
    let item_h = 28.0;
    let menu_w = 156.0;
    let menu_h = items.len() as f32 * item_h + 10.0;
    let rects = toolbar_layout(f.r, w);
    // 右对齐到排序按钮
    let mx = (rects.sort.right() - menu_w).max(8.0);
    let my = metrics::TOOLBAR_H + 6.0;
    let panel = Rect::new(mx, my, menu_w, menu_h);
    menu_panel(f, panel);

    for (i, (label, sort)) in items.iter().enumerate() {
        let ry = my + 5.0 + i as f32 * item_h;
        let rect = Rect::new(mx + 5.0, ry, menu_w - 10.0, item_h);
        let active = f.app.sort == *sort;
        let hovered = f.app.hover_sort == Some(i);
        if hovered {
            f.r.fill_round(rect, metrics::RADIUS_BTN, theme.accent);
        }
        let c = if hovered {
            theme.on_accent
        } else if active {
            theme.text
        } else {
            theme.text_secondary
        };
        f.r.draw_text(
            label,
            mx + 15.0,
            text_y(rect.cy(), FontSpec::BODY.size),
            FontSpec::BODY.size,
            if hovered || active {
                FontSpec::BODY_MEDIUM.weight
            } else {
                FontSpec::BODY.weight
            },
            c,
        );
        if active {
            // 对勾
            let kx = mx + menu_w - 22.0;
            let ky = rect.cy();
            f.r.stroke_line(kx - 3.5, ky + 0.2, kx - 1.0, ky + 2.8, 1.5, c);
            f.r.stroke_line(kx - 1.0, ky + 2.8, kx + 4.0, ky - 3.2, 1.5, c);
        }
        f.hits.push((rect, Hit::SortOption(i)));
    }
}

/// 右键菜单
fn draw_context_menu(f: &mut Frame, id: &str, pt: POINT) {
    let theme = f.app.theme;
    let items: Vec<(&str, usize)> = vec![
        ("启动游戏", 0),
        ("打开所在目录", 1),
        ("设为收藏", 2),
        ("编辑名称…", 3),
        ("设置封面图…", 4),
        ("从库中移除…", 5),
    ];
    let item_h = 28.0;
    let menu_w = 172.0;
    let sep_h = 9.0;
    // 分组：0-1 / 2 / 3-4 / 5
    let seps = [2usize, 3, 5];
    let menu_h = items.len() as f32 * item_h + sep_h * seps.len() as f32 + 10.0;

    // 传入坐标是物理像素，绘制用逻辑像素
    let s = f.scale.max(0.01);
    let mut mx = pt.x as f32 / s;
    let mut my = pt.y as f32 / s;
    // 不超出窗口
    let (w, h) = f.size;
    mx = mx.clamp(6.0, (w - menu_w - 6.0).max(6.0));
    my = my.clamp(6.0, (h - menu_h - 6.0).max(6.0));

    let panel = Rect::new(mx, my, menu_w, menu_h);
    menu_panel(f, panel);

    let mut ry = my + 5.0;
    for (i, (label, idx)) in items.iter().enumerate() {
        if seps.contains(&i) {
            f.r.stroke_line(
                mx + 10.0,
                ry + sep_h / 2.0,
                mx + menu_w - 10.0,
                ry + sep_h / 2.0,
                1.0,
                theme.separator,
            );
            ry += sep_h;
        }
        let rect = Rect::new(mx + 5.0, ry, menu_w - 10.0, item_h);
        let hovered = f.app.hover_menu == Some(*idx);
        if hovered {
            f.r.fill_round(rect, metrics::RADIUS_BTN, theme.accent);
        }
        let c = if hovered {
            theme.on_accent
        } else if *idx == 5 {
            theme.destructive
        } else {
            theme.text
        };
        f.r.draw_text(
            label,
            mx + 15.0,
            text_y(rect.cy(), FontSpec::BODY.size),
            FontSpec::BODY.size,
            if hovered {
                FontSpec::BODY_MEDIUM.weight
            } else {
                FontSpec::BODY.weight
            },
            c,
        );
        f.hits.push((rect, Hit::ContextItem(*idx)));
        ry += item_h;
    }
    let _ = id;
}

/// 模态对话框（macOS 警告框样式）
fn draw_dialog(f: &mut Frame, dlg: Dialog, w: f32, h: f32) {
    let theme = f.app.theme;
    let (title, msg, buttons, with_input) = match &dlg {
        Dialog::Rename(_, name) => (
            "编辑名称".to_string(),
            name.clone(),
            vec![("取消", "cancel"), ("确定", "ok")],
            true,
        ),
        Dialog::ConfirmRemove(_, name) => (
            "从库中移除".to_string(),
            format!("确定要从库中移除「{}」吗？\n（不会删除磁盘上的文件）", name),
            vec![("取消", "cancel"), ("移除", "ok")],
            false,
        ),
        Dialog::Info(msg) => ("提示".to_string(), msg.clone(), vec![("好", "ok")], false),
    };

    let dlg_w = 360.0;
    let dlg_h = if with_input { 178.0 } else { 170.0 };
    let dx = ((w - dlg_w) / 2.0).round();
    let dy = ((h - dlg_h) / 2.0).round();
    let rect = Rect::new(dx, dy, dlg_w, dlg_h);

    // 遮罩
    f.r.overlay(Rect::new(0.0, 0.0, w, h), Color::rgba(0, 0, 0, 92));
    f.r.shadow_round(rect, metrics::RADIUS_WINDOW, 22.0, theme.shadow);
    f.r.fill_round(rect, metrics::RADIUS_WINDOW, theme.card);
    f.r.stroke_round(rect, metrics::RADIUS_WINDOW, 1.0, theme.stroke);

    // 标题（居中加粗）
    f.r.draw_text_aligned(
        &title,
        dx + dlg_w / 2.0,
        dy + 22.0,
        14.0,
        700,
        theme.text,
        Align::Center,
    );

    let mut my = dy + 50.0;
    if with_input {
        // 输入框
        let input_rect = Rect::new(dx + 24.0, dy + 52.0, dlg_w - 48.0, 32.0);
        f.r.fill_round(input_rect, metrics::RADIUS_FIELD, theme.control_fill);
        f.r.stroke_round(input_rect, metrics::RADIUS_FIELD, 2.0, theme.accent);
        let text = f.app.rename_input.clone();
        f.r.draw_text_ellipsis(
            &text,
            Rect::new(
                input_rect.x + 11.0,
                text_y(input_rect.cy(), FontSpec::BODY.size),
                input_rect.w - 22.0,
                18.0,
            ),
            FontSpec::BODY.size,
            FontSpec::BODY.weight,
            theme.text,
        );
        // 光标
        let tw = f.r.text_width(&text, FontSpec::BODY.size, FontSpec::BODY.weight);
        let caret_x = (input_rect.x + 11.0 + tw + 1.0).min(input_rect.right() - 12.0);
        f.r.fill_rect(
            Rect::new(caret_x, input_rect.y + 8.0, 1.5, 16.0),
            theme.text,
        );
        my = dy + 100.0;
    } else {
        // 消息（居中，过长自动省略）
        for line in msg.lines() {
            f.r.draw_text_ellipsis_aligned(
                line,
                Rect::new(dx + 22.0, my, dlg_w - 44.0, 18.0),
                FontSpec::BODY.size,
                FontSpec::BODY.weight,
                theme.text_secondary,
                Align::Center,
            );
            my += 20.0;
        }
    }

    // 按钮（右下）
    let btn_h = 28.0;
    let mut bx = dx + dlg_w - 22.0;
    for (label, key) in buttons.iter().rev() {
        let bw = f.r.text_width(label, FontSpec::BODY.size, FontSpec::BODY.weight) + 28.0;
        let brect = Rect::new(bx - bw, dy + dlg_h - 44.0, bw, btn_h);
        let hovered = f.app.hover_dialog.as_deref() == Some(*key);
        if *key == "ok" {
            let base = if *label == "移除" {
                theme.destructive
            } else {
                theme.accent
            };
            f.r.fill_round(
                brect,
                metrics::RADIUS_BTN,
                if hovered { base.darken(0.12) } else { base },
            );
            f.r.draw_text_aligned(
                label,
                brect.cx(),
                text_y(brect.cy(), FontSpec::BODY.size),
                FontSpec::BODY.size,
                FontSpec::BODY_MEDIUM.weight,
                theme.on_accent,
                Align::Center,
            );
        } else {
            f.r.fill_round(
                brect,
                metrics::RADIUS_BTN,
                if hovered {
                    theme.control_hover
                } else {
                    theme.control_fill
                },
            );
            f.r.draw_text_aligned(
                label,
                brect.cx(),
                text_y(brect.cy(), FontSpec::BODY.size),
                FontSpec::BODY.size,
                FontSpec::BODY_MEDIUM.weight,
                theme.text,
                Align::Center,
            );
        }
        f.hits.push((brect, Hit::DialogButton(key)));
        bx -= bw + 8.0;
    }
}
