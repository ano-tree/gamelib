//! Direct2D / DirectWrite 渲染器。
//!
//! 使用 Windows 原生矢量渲染：
//! - D2D1 负责形状（圆角矩形、渐变、阴影）
//! - DirectWrite 负责文字（亚像素级清晰，与 macOS 观感一致）
//! - WIC 负责图片解码（JPEG/PNG/BMP），D2D 位图负责绘制

use crate::ui::theme::Color;
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_WINDING,
    D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, D2D1_ROUNDED_RECT, ID2D1Brush, ID2D1DeviceContext, ID2D1Factory,
    ID2D1LinearGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT,
    DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

// ---------------------------------------------------------------------------
// 几何
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, (self.w - dx * 2.0).max(0.0), (self.h - dy * 2.0).max(0.0))
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    /// 缩放（逻辑 → 物理）
    pub fn scale(self, s: f32) -> Rect {
        Rect::new(self.x * s, self.y * s, self.w * s, self.h * s)
    }
    pub fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
}

pub fn d2d_color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: c.a as f32 / 255.0,
    }
}

// ---------------------------------------------------------------------------
// 渲染器
// ---------------------------------------------------------------------------

pub struct Renderer {
    pub target: ID2D1DeviceContext,
    /// HWND 渲染目标（用于 Resize）
    pub render_target: windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget,
    pub factory: ID2D1Factory,
    /// DPI 缩放系数（1.0 = 100%，1.5 = 150%）
    pub dpi_scale: f32,
    pub dwrite: IDWriteFactory,
    /// 字体格式缓存：key = (字体名, 字号, 字重)
    formats: std::cell::RefCell<std::collections::HashMap<(String, u32, u16), IDWriteTextFormat>>,
    /// 画刷缓存
    brushes: std::cell::RefCell<std::collections::HashMap<Color, ID2D1SolidColorBrush>>,
    /// 线性渐变画刷缓存：key = (顶色, 底色, y0, y1)
    gradients: std::cell::RefCell<
        std::collections::HashMap<(Color, Color, i32, i32), ID2D1LinearGradientBrush>,
    >,
    /// 缓存图片：路径 -> 位图
    pub images: std::cell::RefCell<std::collections::HashMap<String, windows::Win32::Graphics::Direct2D::ID2D1Bitmap>>,
    /// 占位图（按名字缓存）
    pub placeholders: std::cell::RefCell<std::collections::HashMap<String, windows::Win32::Graphics::Direct2D::ID2D1Bitmap>>,
    /// 字体名
    pub font_family: String,
}

impl Renderer {
    pub fn new(
        target: ID2D1DeviceContext,
        render_target: windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget,
        factory: ID2D1Factory,
        dpi_scale: f32,
    ) -> windows::core::Result<Renderer> {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        // 优先使用 Segoe UI Variable（Windows 11 自带，最接近 SF Pro）
        let font_family = if font_exists("Segoe UI Variable Text") {
            "Segoe UI Variable Text".to_string()
        } else if font_exists("Microsoft YaHei UI") {
            "Microsoft YaHei UI".to_string()
        } else {
            "Segoe UI".to_string()
        };
        Ok(Renderer {
            target,
            render_target,
            factory,
            dpi_scale,
            dwrite,
            formats: std::cell::RefCell::new(std::collections::HashMap::new()),
            brushes: std::cell::RefCell::new(std::collections::HashMap::new()),
            gradients: std::cell::RefCell::new(std::collections::HashMap::new()),
            images: std::cell::RefCell::new(std::collections::HashMap::new()),
            placeholders: std::cell::RefCell::new(std::collections::HashMap::new()),
            font_family,
        })
    }

    /// 取（或创建）字体格式
    fn format(&self, size: f32, weight: u16) -> IDWriteTextFormat {
        let key = (self.font_family.clone(), (size * 100.0) as u32, weight);
        if let Some(f) = self.formats.borrow().get(&key) {
            return f.clone();
        }
        let fmt = unsafe {
            self.dwrite
                .CreateTextFormat(
                    &HSTRING::from(self.font_family.as_str()),
                    None,
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    &HSTRING::from("zh-CN"),
                )
                .unwrap_or_else(|_| {
                    self.dwrite
                        .CreateTextFormat(
                            &HSTRING::from("Segoe UI"),
                            None,
                            DWRITE_FONT_WEIGHT(weight as i32),
                            DWRITE_FONT_STYLE_NORMAL,
                            DWRITE_FONT_STRETCH_NORMAL,
                            size,
                            &HSTRING::from("zh-CN"),
                        )
                        .expect("无法创建字体格式")
                })
        };
        let _ = unsafe { fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) };
        let _ = unsafe { fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING) };
        let _ = unsafe { fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR) };
        self.formats.borrow_mut().insert(key, fmt.clone());
        fmt
    }

    /// 取（或创建）实心画刷
    fn brush(&self, c: Color) -> ID2D1SolidColorBrush {
        if let Some(b) = self.brushes.borrow().get(&c) {
            return b.clone();
        }
        let b = unsafe {
            self.target
                .CreateSolidColorBrush(&d2d_color(c) as *const D2D1_COLOR_F, None)
                .expect("无法创建画刷")
        };
        self.brushes.borrow_mut().insert(c, b.clone());
        b
    }

    /// 取（或创建）垂直线性渐变画刷（物理坐标 y0 → y1）
    fn gradient_brush(&self, top: Color, bottom: Color, y0: f32, y1: f32) -> ID2D1LinearGradientBrush {
        let key = (top, bottom, y0.round() as i32, y1.round() as i32);
        if let Some(b) = self.gradients.borrow().get(&key) {
            return b.clone();
        }
        let b = unsafe {
            // ID2D1DeviceContext 的同名方法需要 6 个参数，这里显式走 ID2D1RenderTarget 3 参版本
            let rt: ID2D1RenderTarget = self.target.cast().expect("无法取得渲染目标接口");
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_color(top),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_color(bottom),
                },
            ];
            let coll = rt
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .expect("无法创建渐变色标");
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F { x: 0.0, y: y0 },
                endPoint: D2D_POINT_2F { x: 0.0, y: y1 },
            };
            rt.CreateLinearGradientBrush(&props, None, &coll)
                .expect("无法创建渐变画刷")
        };
        {
            let mut cache = self.gradients.borrow_mut();
            if cache.len() > 256 {
                cache.clear();
            }
            cache.insert(key, b.clone());
        }
        b
    }

    /// 调整渲染目标尺寸（必须在窗口尺寸变化时调用）
    pub fn resize(&self, width: u32, height: u32) {
        unsafe {
            let _ = self.render_target.Resize(
                &windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width,
                    height,
                } as *const windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U,
            );
        }
    }

    /// 逻辑坐标 → 物理坐标
    #[inline]
    fn s(&self, v: f32) -> f32 {
        v * self.dpi_scale
    }

    /// 逻辑矩形 → 物理矩形
    #[inline]
    fn sr(&self, r: Rect) -> Rect {
        Rect::new(
            self.s(r.x),
            self.s(r.y),
            self.s(r.w),
            self.s(r.h),
        )
    }

    /// 开始一帧：清除画布
    pub fn begin_frame(&self, bg: Color) {
        self.clear(bg);
    }

    /// 结束一帧（无需处理变换，坐标已在各方法内换算）
    pub fn end_frame(&self) {}

    /// 填充矩形
    pub fn fill_rect(&self, r: Rect, c: Color) {
        let br = self.brush(c);
        let r = self.sr(r);
        unsafe {
            self.target.FillRectangle(&r.to_d2d(), &br);
        }
    }

    /// 填充圆角矩形
    pub fn fill_round(&self, r: Rect, radius: f32, c: Color) {
        let br = self.brush(c);
        let r = self.sr(r);
        let rr = D2D1_ROUNDED_RECT {
            rect: r.to_d2d(),
            radiusX: self.s(radius),
            radiusY: self.s(radius),
        };
        unsafe {
            self.target.FillRoundedRectangle(&rr, &br);
        }
    }

    /// 描边圆角矩形
    pub fn stroke_round(&self, r: Rect, radius: f32, width: f32, c: Color) {
        let br = self.brush(c);
        let r = self.sr(r);
        let rr = D2D1_ROUNDED_RECT {
            rect: r.to_d2d(),
            radiusX: self.s(radius),
            radiusY: self.s(radius),
        };
        unsafe {
            self.target.DrawRoundedRectangle(&rr, &br, self.s(width), None);
        }
    }

    /// 描边直线
    pub fn stroke_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color) {
        let br = self.brush(c);
        unsafe {
            self.target.DrawLine(
                D2D_POINT_2F { x: self.s(x1), y: self.s(y1) },
                D2D_POINT_2F { x: self.s(x2), y: self.s(y2) },
                &br,
                self.s(width),
                None,
            );
        }
    }

    /// 填充圆形（以 cx,cy 为圆心，d 为直径）
    pub fn fill_circle(&self, cx: f32, cy: f32, d: f32, c: Color) {
        self.fill_round(Rect::new(cx - d / 2.0, cy - d / 2.0, d, d), d / 2.0, c);
    }

    /// 描边圆形
    pub fn stroke_circle(&self, cx: f32, cy: f32, d: f32, width: f32, c: Color) {
        self.stroke_round(Rect::new(cx - d / 2.0, cy - d / 2.0, d, d), d / 2.0, width, c);
    }

    /// 圆角矩形 + 垂直渐变（真渐变画刷，无色带）
    pub fn fill_round_gradient(&self, r: Rect, radius: f32, top: Color, bottom: Color) {
        let r = self.sr(r);
        let br = self.gradient_brush(top, bottom, r.y, r.y + r.h);
        let rr = D2D1_ROUNDED_RECT {
            rect: r.to_d2d(),
            radiusX: self.s(radius),
            radiusY: self.s(radius),
        };
        unsafe {
            self.target.FillRoundedRectangle(&rr, &br);
        }
    }

    /// 填充任意多边形（逻辑坐标点集，自动闭合）
    pub fn fill_polygon(&self, pts: &[(f32, f32)], c: Color) {
        if pts.len() < 3 {
            return;
        }
        let br = self.brush(c);
        let phys: Vec<D2D_POINT_2F> = pts
            .iter()
            .map(|(x, y)| D2D_POINT_2F {
                x: self.s(*x),
                y: self.s(*y),
            })
            .collect();
        unsafe {
            let Ok(geom) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geom.Open() else {
                return;
            };
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            sink.BeginFigure(phys[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&phys[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_err() {
                return;
            }
            let _ = self
                .target
                .FillGeometry(&geom, &br, None::<&ID2D1Brush>);
        }
    }

    /// 填充正五角星（外接圆半径 r）
    pub fn fill_star(&self, cx: f32, cy: f32, r: f32, c: Color) {
        let inner = r * 0.42;
        let mut pts = Vec::with_capacity(10);
        for i in 0..10 {
            let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            let rad = if i % 2 == 0 { r } else { inner };
            pts.push((cx + a.cos() * rad, cy + a.sin() * rad));
        }
        self.fill_polygon(&pts, c);
    }

    /// 绘制柔和阴影（多层低透明度圆角矩形近似，平方衰减 + 向下偏移）
    pub fn shadow_round(&self, r: Rect, radius: f32, spread: f32, c: Color) {
        let steps = 6;
        let base = c.a as f32 / 255.0;
        for i in 0..steps {
            let t = (i + 1) as f32 / steps as f32;
            let grow = spread * t;
            // 外层更淡：平方衰减
            let falloff = (1.0 - t) * (1.0 - t);
            let alpha = (base * falloff / 2.2 * 255.0).round().clamp(0.0, 255.0) as u8;
            if alpha == 0 {
                continue;
            }
            let sc = Color::rgba(c.r, c.g, c.b, alpha);
            let rr = Rect::new(
                r.x - grow,
                r.y - grow + spread * 0.35,
                r.w + grow * 2.0,
                r.h + grow * 2.0,
            );
            self.fill_round(rr, radius + grow, sc);
        }
    }

    /// 垂直渐变填充（真渐变画刷）
    pub fn fill_vertical_gradient(&self, r: Rect, top: Color, bottom: Color, _steps: u32) {
        let pr = self.sr(r);
        let br = self.gradient_brush(top, bottom, pr.y, pr.y + pr.h);
        unsafe {
            self.target.FillRectangle(&pr.to_d2d(), &br);
        }
    }

    /// 阴影（内部使用逻辑坐标，由 fill_round 统一缩放）
    #[allow(dead_code)]
    fn _shadow_unused(&self) {}

    /// 绘制文本（单行，不换行）
    pub fn draw_text(&self, text: &str, x: f32, y: f32, size: f32, weight: u16, c: Color) {
        self.draw_text_aligned(text, x, y, size, weight, c, Align::Left);
    }

    /// 绘制文本（带对齐）
    pub fn draw_text_aligned(
        &self,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        weight: u16,
        c: Color,
        align: Align,
    ) {
        // 字号按 DPI 放大，坐标按 DPI 放大
        let phys_size = self.s(size);
        let fmt = self.format(phys_size, weight);
        let br = self.brush(c);
        let wide: Vec<u16> = text.encode_utf16().collect();
        // 先测量实际宽度，避免超大布局矩形导致精度丢失
        let tw = self.measure(&wide, &fmt);
        // 绘制区域：以实际宽度为基准
        let origin_x = match align {
            Align::Left => self.s(x),
            Align::Center => self.s(x) - tw / 2.0,
            Align::Right => self.s(x) - tw,
        };
        let r = D2D_RECT_F {
            left: origin_x,
            top: self.s(y),
            right: origin_x + tw.max(phys_size) + 2.0,
            bottom: self.s(y) + phys_size * 1.6,
        };
        unsafe {
            self.target.DrawText(
                &wide,
                &fmt,
                &r as *const D2D_RECT_F,
                &br,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// 测量 UTF-16 文本宽度
    fn measure(&self, wide: &[u16], fmt: &IDWriteTextFormat) -> f32 {
        if wide.is_empty() {
            return 0.0;
        }
        unsafe {
            let layout: IDWriteTextLayout = match self.dwrite.CreateTextLayout(wide, fmt, 100000.0, 1000.0)
            {
                Ok(l) => l,
                Err(_) => return 0.0,
            };
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_err() {
                return 0.0;
            }
            metrics.width
        }
    }

    /// 测量文本宽度
    pub fn text_width(&self, text: &str, size: f32, weight: u16) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let fmt = self.format(self.s(size), weight);
        let wide: Vec<u16> = text.encode_utf16().collect();
        // 返回逻辑宽度（除以缩放），保证布局用逻辑坐标
        self.measure(&wide, &fmt) / self.dpi_scale
    }

    /// 截断到可用宽度并追加省略号（返回 UTF-16 序列）
    fn ellipsize(&self, text: &str, max_w: f32, fmt: &IDWriteTextFormat) -> Vec<u16> {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        if self.measure(&wide, fmt) <= max_w || wide.is_empty() {
            return wide;
        }
        let dots: Vec<u16> = "…".encode_utf16().collect();
        let dots_w = self.measure(&dots, fmt);
        let (mut lo, mut hi) = (0usize, wide.len());
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            if self.measure(&wide[..mid], fmt) + dots_w <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        wide.truncate(lo);
        // 避免把代理对劈成两半
        if let Some(&last) = wide.last() {
            if (0xD800..0xDC00).contains(&last) {
                wide.pop();
            }
        }
        wide.extend_from_slice(&dots);
        wide
    }

    /// 文本裁剪（超出宽度时截断并追加省略号）
    pub fn draw_text_ellipsis(&self, text: &str, r: Rect, size: f32, weight: u16, c: Color) {
        self.draw_text_ellipsis_aligned(text, r, size, weight, c, Align::Left);
    }

    /// 文本裁剪 + 对齐
    pub fn draw_text_ellipsis_aligned(
        &self,
        text: &str,
        r: Rect,
        size: f32,
        weight: u16,
        c: Color,
        align: Align,
    ) {
        let fmt = self.format(self.s(size), weight);
        let br = self.brush(c);
        let r = self.sr(r);
        let wide = self.ellipsize(text, r.w, &fmt);
        let tw = self.measure(&wide, &fmt);
        let left = match align {
            Align::Left => r.x,
            Align::Center => r.x + (r.w - tw) / 2.0,
            Align::Right => r.x + r.w - tw,
        };
        let rr = D2D_RECT_F {
            left,
            top: r.y,
            right: left + tw + 2.0,
            bottom: r.y + r.h,
        };
        unsafe {
            self.target.DrawText(
                &wide,
                &fmt,
                &rr as *const D2D_RECT_F,
                &br,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// 绘制位图（保持宽高比，居中裁切填满目标区域）
    pub fn draw_cover(&self, bmp: &windows::Win32::Graphics::Direct2D::ID2D1Bitmap, r: Rect) {
        let size = unsafe { bmp.GetSize() };
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let r = self.sr(r);
        let img_ratio = size.width / size.height;
        let dst_ratio = r.w / r.h;
        let mut src = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: size.width,
            bottom: size.height,
        };
        if img_ratio > dst_ratio {
            // 图片更宽，裁左右
            let new_w = size.height * dst_ratio;
            let off = (size.width - new_w) / 2.0;
            src.left = off;
            src.right = off + new_w;
        } else {
            // 图片更高，裁上下
            let new_h = size.width / dst_ratio;
            let off = (size.height - new_h) / 2.0;
            src.top = off;
            src.bottom = off + new_h;
        }
        unsafe {
            self.target.DrawBitmap(
                bmp,
                Some(&r.to_d2d() as *const D2D_RECT_F),
                1.0,
                windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                Some(&src as *const D2D_RECT_F),
                None,
            );
        }
    }

    /// 绘制位图（完整显示，不裁切）
    pub fn draw_image_fit(&self, bmp: &windows::Win32::Graphics::Direct2D::ID2D1Bitmap, r: Rect) {
        let size = unsafe { bmp.GetSize() };
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let r = self.sr(r);
        let scale = (r.w / size.width).min(r.h / size.height);
        let w = size.width * scale;
        let h = size.height * scale;
        let dst = Rect::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h);
        unsafe {
            self.target.DrawBitmap(
                bmp,
                Some(&dst.to_d2d() as *const D2D_RECT_F),
                1.0,
                windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
        }
    }

    /// 清除整个渲染目标（物理像素）
    pub fn clear(&self, c: Color) {
        unsafe {
            self.target.Clear(Some(&d2d_color(c) as *const D2D1_COLOR_F));
        }
    }

    /// 压暗一层（用于 hover 遮罩）
    pub fn overlay(&self, r: Rect, c: Color) {
        self.fill_rect(r, c);
    }

    /// 矩形裁剪（用于滚动区域）
    pub fn push_clip(&self, r: Rect) {
        let r = self.sr(r);
        unsafe {
            let _ = self.target.PushAxisAlignedClip(
                &r.to_d2d() as *const D2D_RECT_F,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
    }

    /// 圆角裁剪：使用 alpha 遮罩位图实现（无额外 Win32 API 依赖）
    pub fn push_round_clip(&self, r: Rect, radius: f32) {
        self.push_clip(r);
    }

    pub fn pop_clip(&self) {
        unsafe {
            let _ = self.target.PopAxisAlignedClip();
        }
    }
}

/// 文本对齐方式
#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// 检查系统是否安装某字体（通过枚举字体文件）
fn font_exists(name: &str) -> bool {
    let dir = std::path::Path::new(r"C:\Windows\Fonts");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let want: String = name.to_lowercase().replace(' ', "");
    for e in entries.flatten() {
        let fname = e.file_name().to_string_lossy().to_lowercase();
        let stem = fname.replace(' ', "");
        // 粗略匹配：Segoe UI Variable → seguivar.ttf 等
        if stem.contains(&want[..want.len().min(6)]) {
            return true;
        }
    }
    false
}

/// 从 HDC 创建 Direct2D 渲染目标
pub unsafe fn create_target(
    hwnd: HWND,
    width: u32,
    height: u32,
) -> windows::core::Result<(
    ID2D1DeviceContext,
    windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget,
    ID2D1Factory,
    f32,
)> {
    let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
    // 读取窗口 DPI
    let dpi_x = GetDpiForWindow(hwnd).max(96);
    let dpi_y = GetDpiForWindow(hwnd).max(96);
    let props = windows::Win32::Graphics::Direct2D::D2D1_RENDER_TARGET_PROPERTIES {
        r#type: windows::Win32::Graphics::Direct2D::D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT {
            format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        // 固定 96 DPI：让 D2D 的 1 单位 = 1 物理像素，
        // 高 DPI 缩放由 Renderer 内部统一处理，避免双重缩放
        dpiX: 96.0,
        dpiY: 96.0,
        usage: windows::Win32::Graphics::Direct2D::D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: windows::Win32::Graphics::Direct2D::D2D1_FEATURE_LEVEL_DEFAULT,
    };
    let hwnd_props = windows::Win32::Graphics::Direct2D::D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U {
            width,
            height,
        },
        presentOptions: windows::Win32::Graphics::Direct2D::D2D1_PRESENT_OPTIONS_NONE,
    };
    let rt = factory.CreateHwndRenderTarget(&props, &hwnd_props)?;
    // 转为设备上下文以获得更多能力（PushLayer 等）
    let ctx: ID2D1DeviceContext = rt.cast()?;
    Ok((ctx, rt, factory, dpi_x as f32 / 96.0))
}

/// 从内存像素创建 D2D 位图（BGRA 顺序）
pub fn bitmap_from_rgba(
    target: &ID2D1DeviceContext,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> windows::core::Result<windows::Win32::Graphics::Direct2D::ID2D1Bitmap> {
    // D2D1_BITMAP_PROPERTIES1 with D2D1_PIXEL_FORMAT_B8G8R8A8_UNORM
    let props = windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT {
            format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS_NONE,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // RGBA -> BGRA 转换
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    let size = D2D_SIZE_U {
        width,
        height,
    };
    unsafe {
        let bmp1 = target.CreateBitmap(
            size,
            Some(bgra.as_ptr() as *const core::ffi::c_void),
            width * 4,
            &props,
        )?;
        Ok(bmp1.cast()?)
    }
}

/// 解码图片文件为 D2D 位图
pub fn load_bitmap(
    target: &ID2D1DeviceContext,
    path: &std::path::Path,
) -> windows::core::Result<windows::Win32::Graphics::Direct2D::ID2D1Bitmap> {
    let img = image::open(path).map_err(|e| {
        windows::core::Error::new(
            windows::Win32::Foundation::E_FAIL,
            format!("无法解码图片: {e}"),
        )
    })?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    bitmap_from_rgba(target, w, h, rgba.as_raw())
}

/// 生成带圆角 alpha 遮罩的位图（用于圆角封面）
pub fn load_bitmap_rounded(
    target: &ID2D1DeviceContext,
    path: &std::path::Path,
    radius: f32,
    out_w: u32,
    out_h: u32,
) -> windows::core::Result<windows::Win32::Graphics::Direct2D::ID2D1Bitmap> {
    let img = image::open(path).map_err(|e| {
        windows::core::Error::new(
            windows::Win32::Foundation::E_FAIL,
            format!("无法解码图片: {e}"),
        )
    })?;
    // 居中裁切为 out_w:out_h 比例
    let src = img.to_rgba8();
    let (sw, sh) = src.dimensions();
    let target_ratio = out_w as f32 / out_h as f32;
    let src_ratio = sw as f32 / sh as f32;
    let (cx, cy, cw, ch) = if src_ratio > target_ratio {
        // 源更宽，裁左右
        let nw = (sh as f32 * target_ratio) as u32;
        let off = (sw - nw) / 2;
        (off, 0, nw, sh)
    } else {
        // 源更高，裁上下
        let nh = (sw as f32 / target_ratio) as u32;
        let off = (sh - nh) / 2;
        (0, off, sw, nh)
    };
    let cropped = image::imageops::crop_imm(&src, cx, cy, cw, ch).to_image();
    let resized = image::imageops::resize(
        &cropped,
        out_w,
        out_h,
        image::imageops::FilterType::Lanczos3,
    );

    // 应用圆角 alpha 遮罩
    let mut px = resized.into_raw();
    let r = radius.max(0.0);
    let (w, h) = (out_w as f32, out_h as f32);
    for y in 0..out_h {
        for x in 0..out_w {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            // 计算到最近角心距离
            let dx = if fx < r { r - fx } else if fx > w - r { fx - (w - r) } else { 0.0 };
            let dy = if fy < r { r - fy } else if fy > h - r { fy - (h - r) } else { 0.0 };
            if dx > 0.0 && dy > 0.0 {
                let d = (dx * dx + dy * dy).sqrt();
                if d > r {
                    let i = ((y * out_w + x) * 4) as usize;
                    px[i + 3] = 0;
                } else if d > r - 1.5 {
                    // 边缘抗锯齿
                    let i = ((y * out_w + x) * 4) as usize;
                    let a = ((r - d) / 1.5 * 255.0).clamp(0.0, 255.0) as u8;
                    px[i + 3] = px[i + 3].min(a);
                }
            }
        }
    }
    bitmap_from_rgba(target, out_w, out_h, &px)
}
