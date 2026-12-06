//! 设计令牌与主题。
//!
//! 依据 Apple Human Interface Guidelines（macOS Tahoe / Liquid Glass）：
//! - 材质只用于导航层（工具栏 / 侧栏 / 检查器），内容层保持不透明
//! - 层次通过明度（三个灰阶）而非阴影堆叠表达
//! - 分隔线为 1px 半透明发丝线，不使用粗边框
//! - 控件默认「无边框 + 淡填充」，只有聚焦态才出现强调色描边
//! - 侧栏选中项 = 强调色实底 + 白色文字 + 白色图标（macOS 侧栏原生行为）
//!
//! 配色基准（HIG 浅色）：背景 #F5F5F7 · 表面 #FFFFFF · 强调 #007AFF · 正文 #1D1D1F

/// 颜色（线性 RGBA，0-255）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Color { r, g, b, a }
    }
    /// 与另一颜色按比例混合
    pub fn mix(self, other: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let f = |a: u8, b: u8| (a as f32 * (1.0 - t) + b as f32 * t).round() as u8;
        Color {
            r: f(self.r, other.r),
            g: f(self.g, other.g),
            b: f(self.b, other.b),
            a: f(self.a, other.a),
        }
    }
    pub fn lighten(self, t: f32) -> Self {
        self.mix(Color::rgb(255, 255, 255), t)
    }
    pub fn darken(self, t: f32) -> Self {
        self.mix(Color::rgb(0, 0, 0), t)
    }
    /// 调整透明度（0.0-1.0 相对当前 alpha）
    pub fn with_alpha(self, t: f32) -> Color {
        Color {
            r: self.r,
            g: self.g,
            b: self.b,
            a: ((self.a as f32 * t.clamp(0.0, 1.0)).round() as u8).max(self.a.min(1)),
        }
    }
}

/// 一整套界面颜色
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// 窗口最底层背景
    pub window: Color,
    /// 工具栏 / 侧栏 / 检查器材质（玻璃感）
    pub chrome: Color,
    /// 内容区背景（不透明）
    pub content: Color,
    /// 卡片背景
    pub card: Color,
    /// 卡片悬停背景
    pub card_hover: Color,
    /// 主文字
    pub text: Color,
    /// 次级文字
    pub text_secondary: Color,
    /// 三级文字 / 占位符
    pub text_tertiary: Color,
    /// 分隔线（发丝线）
    pub separator: Color,
    /// 强调色（系统蓝）
    pub accent: Color,
    /// 强调色浅底（弱选中）
    pub accent_soft: Color,
    /// 强调色上的文字
    pub on_accent: Color,
    /// 交通灯红
    pub traffic_red: Color,
    /// 交通灯黄
    pub traffic_yellow: Color,
    /// 交通灯绿
    pub traffic_green: Color,
    /// 窗口失焦时的交通灯灰
    pub traffic_inactive: Color,
    /// 控件填充（搜索框 / 次要按钮 / 分段控件底）
    pub control_fill: Color,
    /// 控件悬停填充
    pub control_hover: Color,
    /// 破坏性操作色
    pub destructive: Color,
    /// 卡片描边
    pub stroke: Color,
    /// 悬浮阴影
    pub shadow: Color,
    /// 滚动条滑块
    pub scrollbar: Color,
    /// 是否深色
    pub is_dark: bool,
}

impl Theme {
    /// macOS 浅色模式
    pub fn light() -> Theme {
        Theme {
            window: Color::rgb(245, 245, 247),
            chrome: Color::rgb(236, 236, 240),
            content: Color::rgb(255, 255, 255),
            card: Color::rgb(255, 255, 255),
            card_hover: Color::rgb(250, 250, 252),
            text: Color::rgb(29, 29, 31),
            text_secondary: Color::rgb(110, 110, 115),
            text_tertiary: Color::rgb(162, 162, 168),
            separator: Color::rgba(0, 0, 0, 20),
            accent: Color::rgb(0, 122, 255),
            accent_soft: Color::rgba(0, 122, 255, 26),
            on_accent: Color::rgb(255, 255, 255),
            traffic_red: Color::rgb(255, 95, 87),
            traffic_yellow: Color::rgb(254, 188, 46),
            traffic_green: Color::rgb(40, 200, 64),
            traffic_inactive: Color::rgb(206, 206, 210),
            control_fill: Color::rgba(0, 0, 0, 12),
            control_hover: Color::rgba(0, 0, 0, 20),
            destructive: Color::rgb(255, 59, 48),
            stroke: Color::rgba(0, 0, 0, 16),
            shadow: Color::rgba(0, 0, 0, 34),
            scrollbar: Color::rgba(0, 0, 0, 90),
            is_dark: false,
        }
    }

    /// macOS 深色模式（三层灰阶：#1C1C1E → #2C2C2E → #3A3A3C）
    pub fn dark() -> Theme {
        Theme {
            window: Color::rgb(26, 26, 28),
            chrome: Color::rgb(38, 38, 41),
            content: Color::rgb(30, 30, 32),
            card: Color::rgb(48, 48, 51),
            card_hover: Color::rgb(58, 58, 61),
            text: Color::rgb(245, 245, 247),
            text_secondary: Color::rgb(152, 152, 157),
            text_tertiary: Color::rgb(112, 112, 117),
            separator: Color::rgba(255, 255, 255, 26),
            accent: Color::rgb(10, 132, 255),
            accent_soft: Color::rgba(10, 132, 255, 52),
            on_accent: Color::rgb(255, 255, 255),
            traffic_red: Color::rgb(255, 95, 87),
            traffic_yellow: Color::rgb(254, 188, 46),
            traffic_green: Color::rgb(40, 200, 64),
            traffic_inactive: Color::rgb(90, 90, 94),
            control_fill: Color::rgba(255, 255, 255, 16),
            control_hover: Color::rgba(255, 255, 255, 26),
            destructive: Color::rgb(255, 69, 58),
            stroke: Color::rgba(255, 255, 255, 22),
            shadow: Color::rgba(0, 0, 0, 140),
            scrollbar: Color::rgba(255, 255, 255, 110),
            is_dark: true,
        }
    }
}

/// 尺寸令牌（pt，逻辑像素）
pub mod metrics {
    /// 工具栏高度（与交通灯行同高）
    pub const TOOLBAR_H: f32 = 52.0;
    /// 侧栏宽度
    pub const SIDEBAR_W: f32 = 216.0;
    /// 右侧检查器宽度
    pub const INSPECTOR_W: f32 = 292.0;
    /// 交通灯直径（macOS 标准 12pt）
    pub const TRAFFIC_D: f32 = 12.0;
    /// 交通灯间距（macOS 标准 8pt）
    pub const TRAFFIC_GAP: f32 = 8.0;
    /// 交通灯左边距（macOS 标准 20pt）
    pub const TRAFFIC_LEFT: f32 = 20.0;
    /// 交通灯区域右边界（其右侧才允许拖拽窗口）
    pub const TRAFFIC_ZONE: f32 = 88.0;
    /// 网格卡片封面宽度（最小）
    pub const CARD_MIN_W: f32 = 116.0;
    /// 网格卡片封面最大宽度
    pub const CARD_MAX_W: f32 = 150.0;
    /// 网格间距
    pub const GRID_GAP: f32 = 22.0;
    /// 内容区内边距
    pub const CONTENT_PAD: f32 = 24.0;
    /// 侧栏行高
    pub const SIDEBAR_ROW_H: f32 = 30.0;
    /// 侧栏行左右内缩
    pub const SIDEBAR_INSET: f32 = 8.0;
    /// 圆角：卡片 / 封面
    pub const RADIUS_CARD: f32 = 10.0;
    /// 圆角：按钮
    pub const RADIUS_BTN: f32 = 6.0;
    /// 圆角：输入框
    pub const RADIUS_FIELD: f32 = 7.0;
    /// 圆角：面板 / 菜单
    pub const RADIUS_PANEL: f32 = 10.0;
    /// 圆角：窗口 / 对话框
    pub const RADIUS_WINDOW: f32 = 12.0;
}

/// 字体规格
#[derive(Clone, Copy, Debug)]
pub struct FontSpec {
    pub size: f32,
    pub weight: u16,
}

impl FontSpec {
    /// 工具栏标题 / 页面标题 15px 600
    pub const TITLE: FontSpec = FontSpec {
        size: 15.0,
        weight: 600,
    };
    /// 正文 13px 400
    pub const BODY: FontSpec = FontSpec {
        size: 13.0,
        weight: 400,
    };
    /// 强调正文 13px 500
    pub const BODY_MEDIUM: FontSpec = FontSpec {
        size: 13.0,
        weight: 500,
    };
    /// 半粗体（选中项）13px 600
    pub const BODY_SEMIBOLD: FontSpec = FontSpec {
        size: 13.0,
        weight: 600,
    };
    /// 次级 11px
    pub const CAPTION: FontSpec = FontSpec {
        size: 11.0,
        weight: 400,
    };
    /// 分组标题 11px 600
    pub const GROUP: FontSpec = FontSpec {
        size: 11.0,
        weight: 600,
    };
    /// 大标题 17px 600
    pub const HEADING: FontSpec = FontSpec {
        size: 17.0,
        weight: 600,
    };
    /// 巨号数字
    pub const METRIC: FontSpec = FontSpec {
        size: 22.0,
        weight: 600,
    };
}
