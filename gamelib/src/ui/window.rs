//! Win32 窗口过程与消息处理。

use crate::ui::app::{
    draw, App, Dialog, Frame, Hit, Layout, SidebarHit, Sort, ToolbarItem, View,
};
use crate::ui::render::{create_target, Renderer};
use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWM_WINDOW_CORNER_PREFERENCE,
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromWindow,
    ScreenToClient, UpdateWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::UI::Shell::{
    BIF_EDITBOX, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
    SHBrowseForFolderW, SHGetPathFromIDListW,
};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::System::Com::{CoTaskMemFree, CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};


/// 需要在 RefCell 借用之外执行的动作
pub enum PendingAction {
    /// 选择目录
    PickFolder,
    /// 选择封面
    PickCover(String),
    /// 交通灯窗口命令：0 关闭 / 1 最小化 / 2 最大化切换
    ///
    /// 必须放到消息循环里执行：ShowWindow / DestroyWindow 会同步回调窗口过程
    /// （WM_SIZE / WM_DESTROY），而窗口过程里要借用 CTX，若此时还持有借用就会
    /// 触发 "RefCell already borrowed" panic 并直接终止进程。
    Window(u8),
}

/// 手动缩放状态
#[derive(Clone, Copy)]
pub struct ResizeState {
    /// HT* 命中码
    pub dir: u32,
    pub start_rect: RECT,
    pub start_cursor: POINT,
}

/// 全局状态（单一窗口应用，用 thread_local 避免多实例冲突）
pub struct Ctx {
    pub app: App,
    pub renderer: Option<Renderer>,
    pub target: Option<windows::Win32::Graphics::Direct2D::ID2D1DeviceContext>,
    pub hwnd: HWND,
    pub mouse: POINT,
    pub mouse_down: bool,
    pub drag_scroll: Option<f32>,
    pub inited_com: bool,
    /// 上一帧的命中区域
    pub hits: Vec<(crate::ui::render::Rect, Hit)>,
    /// 按下时的坐标
    pub pending_click: Option<(f32, f32)>,
    /// 诊断：已绘制帧数
    pub frame_count: u32,
    /// 待执行的外部动作（在 RefCell 借用之外执行，避免重入崩溃）
    pub pending_action: Option<PendingAction>,
    /// 上次同步到 DWM 的主题（用于窗口描边颜色）
    pub last_dark: Option<bool>,
    /// 正在进行的边缘缩放
    pub resize: Option<ResizeState>,
}

thread_local! {
    static CTX: std::cell::RefCell<Option<Ctx>> = const { std::cell::RefCell::new(None) };
}

/// 入口：创建窗口并进入消息循环
pub fn run() -> windows::core::Result<()> {
    unsafe {
        // 必须在创建窗口之前启用 DPI 感知，否则之后的尺寸参数会被系统二次缩放
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let inited_com = hr.is_ok();

        let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
        let instance = windows::Win32::Foundation::HINSTANCE(module.0);
        let class_name = w!("GameLibraryWindow");
        // 使用 exe 内嵌资源中的图标（RT_GROUP_ICON ID = 1），运行时不依赖外部 ICO
        let app_icon = LoadIconW(instance, PCWSTR(1usize as *const u16)).ok();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            hIcon: app_icon.unwrap_or_default(),
            hIconSm: app_icon.unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                windows::Win32::Graphics::Gdi::GetStockObject(
                    windows::Win32::Graphics::Gdi::WHITE_BRUSH,
                )
                .0,
            ),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("游戏库"),
            // 不带 WS_THICKFRAME：它会在窗口四周留下一圈不可见的缩放边框，
            // 那圈区域不属于客户区、我们画不到，窗口边缘会露出透明边。
            // 缩放改为完全由 WM_NCHITTEST 返回 HT* 驱动。
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            820,
            None,
            None,
            instance,
            None,
        )?;

        // 显式设置窗口/任务栏图标（大图标与小图标都来自 exe 内嵌资源）
        if let Some(hicon) = app_icon {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(hicon.0 as isize),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_SMALL as usize),
                LPARAM(hicon.0 as isize),
            );
        }

        // 设置窗口尺寸并居中（无边框窗口需显式设置，尺寸为物理像素）
        let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let win_w = (1240.0 * dpi).round() as i32;
        let win_h = (800.0 * dpi).round() as i32;
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (area, sw, sh) = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (
                mi.rcWork,
                mi.rcWork.right - mi.rcWork.left,
                mi.rcWork.bottom - mi.rcWork.top,
            )
        } else {
            (
                RECT::default(),
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            )
        };
        let x = area.left + ((sw - win_w) / 2).max(0);
        let y = area.top + ((sh - win_h) / 2).max(0);
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            win_w,
            win_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;

        // DWM：圆角窗口 + 隐藏原生标题栏
        let corner = DWM_WINDOW_CORNER_PREFERENCE(2); // 圆角
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        // 去掉原生标题栏高度（自绘交通灯）
        sync_frame_margins(hwnd);

        // 先初始化应用状态，再显示窗口（否则首次 WM_PAINT 时上下文为空 → 空白窗口）
        let app = App::new();
        CTX.with(|c| {
            *c.borrow_mut() = Some(Ctx {
                app,
                renderer: None,
                target: None,
                hwnd,
                mouse: POINT { x: 0, y: 0 },
                mouse_down: false,
                drag_scroll: None,
                inited_com,
                hits: Vec::new(),
                pending_click: None,
                frame_count: 0,
                pending_action: None,
                last_dark: None,
                resize: None,
            });
        });

        // 首次扫描
        CTX.with(|c| {
            let mut c = c.borrow_mut();
            if let Some(ctx) = c.as_mut() {
                ctx.app.start_scan();
            }
        });

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);

            // 执行需要进入模态对话框的动作
            // 注意：必须在 RefCell 借用之外执行，否则对话框期间的重入会 panic
            let action = CTX.with(|c| c.borrow_mut().as_mut().and_then(|ctx| ctx.pending_action.take()));
            if let Some(action) = action {
                unsafe {
                    match action {
                        PendingAction::Window(cmd) => {
                            match cmd {
                                0 => {
                                    let _ = DestroyWindow(hwnd);
                                }
                                1 => {
                                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                                }
                                _ => {
                                    let is_max = IsZoomed(hwnd).as_bool();
                                    let _ = ShowWindow(
                                        hwnd,
                                        if is_max { SW_RESTORE } else { SW_MAXIMIZE },
                                    );
                                }
                            }
                        }
                        PendingAction::PickFolder => {
                            if let Some(p) = pick_folder_external(hwnd) {
                                CTX.with(|c| {
                                    let mut c = c.borrow_mut();
                                    if let Some(ctx) = c.as_mut() {
                                        // 用规范化路径比较，防止同一目录（大小写/斜杠差异）重复添加
                                        if ctx.app.store.add_root(p.clone()) {
                                            let _ = ctx.app.store.save();
                                            ctx.app.start_scan();
                                        } else {
                                            ctx.app.status = "该目录已在库中".into();
                                        }
                                    }
                                });
                            }
                        }
                        PendingAction::PickCover(id) => {
                            if let Some(p) = pick_cover_external(hwnd) {
                                CTX.with(|c| {
                                    let mut c = c.borrow_mut();
                                    if let Some(ctx) = c.as_mut() {
                                        if let Some(g) = ctx.app.store.games.get_mut(&id) {
                                            g.custom_cover = Some(p);
                                        }
                                        let _ = ctx.app.store.save();
                                    }
                                });
                            }
                        }
                    }
                }
            }
        }

        if inited_com {
            CoUninitialize();
        }
        Ok(())
    }
}

/// 让 DWM 边框延伸到客户区之外，使客户区与窗口矩形重合。
unsafe fn sync_frame_margins(hwnd: HWND) {
    let mut wr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut wr);
    let mut origin = POINT { x: 0, y: 0 };
    let _ = ClientToScreen(hwnd, &mut origin);
    let inset_x = origin.x - wr.left;
    let inset_y = origin.y - wr.top;
    if inset_x <= 0 && inset_y <= 0 {
        return; // 已经贴合，无需再调（也避免 WM_SIZE 递归）
    }
    let mut margins = MARGINS {
        cxLeftWidth: -inset_x,
        cxRightWidth: -inset_x,
        cyTopHeight: -inset_y,
        cyBottomHeight: -inset_y,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &mut margins);
}

/// 让窗口描边颜色跟随主题（否则是半透明黑，叠在壁纸上看会发褐）
unsafe fn sync_border_color(hwnd: HWND, dark: bool) {
    // COLORREF = 0x00BBGGRR
    let color: u32 = if dark { 0x002A2A2C } else { 0x00D8D8DC };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &color as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
}

/// 命中测试
fn hit_at(hits: &[(crate::ui::render::Rect, Hit)], x: f32, y: f32) -> Option<Hit> {
    // 后添加的优先（上层元素）
    for (r, h) in hits.iter().rev() {
        if r.contains(x, y) {
            return Some(h.clone());
        }
    }
    None
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            // DPI 感知已在 run() 开头启用
            LRESULT(0)
        }
        WM_SIZE => {
            // 渲染目标必须跟随窗口尺寸变化
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    if let Some(r) = ctx.renderer.as_ref() {
                        let mut rc = RECT::default();
                        let _ = GetClientRect(hwnd, &mut rc);
                        r.resize(rc.right.max(1) as u32, rc.bottom.max(1) as u32);
                    }
                }
            });
            // 让 DWM 边框延伸到客户区之外，消除窗口四周 1 条透明边
            // （WS_THICKFRAME 会产生约 7pt 的不可见缩放边框，原本渲染不到）
            sync_frame_margins(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            mmi.ptMinTrackSize.x = (900.0 * dpi).round() as i32;
            mmi.ptMinTrackSize.y = (560.0 * dpi).round() as i32;
            // 最大化时贴合显示器工作区，而不是覆盖任务栏
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCPAINT => LRESULT(1),
        WM_NCACTIVATE => {
            // 保持窗口"激活"外观
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(1)
        }
        WM_ACTIVATE => {
            // 记录焦点状态：失焦时交通灯置灰、选中态降级（macOS 行为）
            let active = (wparam.0 & 0xFFFF) as u16 != 0; // LOWORD != WA_INACTIVE
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    if ctx.app.focused != active {
                        ctx.app.focused = active;
                        ctx.app.needs_redraw = true;
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // 无边框窗口：手动实现缩放热区与拖拽
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            // 窗口坐标（用于四边/四角缩放热区）
            let mut rc = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rc);
            let wx = sx - rc.left;
            let wy = sy - rc.top;
            let ww = rc.right - rc.left;
            let wh = rc.bottom - rc.top;

            // 客户区坐标（命中区域与鼠标消息都以此为准）
            let mut pt = POINT { x: sx, y: sy };
            let _ = ScreenToClient(hwnd, &mut pt);
            let cx = pt.x;
            let cy = pt.y;

            let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            // 缩放边框必须按 DPI 缩放，否则高 DPI 下根本抓不到
            let border = (8.0 * dpi).round() as i32;
            // 工具栏高度同样要按 DPI 缩放（此前固定 52 物理像素）
            let title_h = (crate::ui::theme::metrics::TOOLBAR_H * dpi).round() as i32;
            // 交通灯区域：其上永远返回 HTCLIENT，保证点击不被拖拽吞掉
            let traffic_zone = (crate::ui::theme::metrics::TRAFFIC_ZONE * dpi).round() as i32;

            // 四角
            if wx < border && wy < border {
                return LRESULT(HTTOPLEFT as isize);
            }
            if wx >= ww - border && wy < border {
                return LRESULT(HTTOPRIGHT as isize);
            }
            if wx < border && wy >= wh - border {
                return LRESULT(HTBOTTOMLEFT as isize);
            }
            if wx >= ww - border && wy >= wh - border {
                return LRESULT(HTBOTTOMRIGHT as isize);
            }
            // 四边
            if wx < border {
                return LRESULT(HTLEFT as isize);
            }
            if wx >= ww - border {
                return LRESULT(HTRIGHT as isize);
            }
            if wy < border {
                return LRESULT(HTTOP as isize);
            }
            if wy >= wh - border {
                return LRESULT(HTBOTTOM as isize);
            }
            // 标题栏空白处 → 系统拖拽
            // 注意：只有在没有控件占用的区域才允许拖拽，否则会吞掉按钮点击
            if cy >= 0 && cy < title_h && cx >= traffic_zone {
                let in_control = CTX.with(|c| {
                    let c = c.borrow();
                    match c.as_ref() {
                        // ctx.hits 已是物理像素，与客户区物理坐标一致
                        Some(ctx) => ctx
                            .hits
                            .iter()
                            .any(|(r, _)| r.contains(cx as f32, cy as f32)),
                        None => false,
                    }
                });
                if !in_control {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_NCLBUTTONDOWN => {
            // 窗口没有 WS_THICKFRAME，系统不会自动进入缩放循环，这里自己实现
            let dir = wparam.0 as u32;
            let is_edge = dir == HTLEFT as u32
                || dir == HTRIGHT as u32
                || dir == HTTOP as u32
                || dir == HTBOTTOM as u32
                || dir == HTTOPLEFT as u32
                || dir == HTTOPRIGHT as u32
                || dir == HTBOTTOMLEFT as u32
                || dir == HTBOTTOMRIGHT as u32;
            if is_edge {
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                let mut cur = POINT::default();
                let _ = GetCursorPos(&mut cur);
                CTX.with(|c| {
                    let mut c = c.borrow_mut();
                    if let Some(ctx) = c.as_mut() {
                        ctx.resize = Some(ResizeState {
                            dir,
                            start_rect: wr,
                            start_cursor: cur,
                        });
                    }
                });
                SetCapture(hwnd);
                return LRESULT(0);
            }
            // 其余（尤其是 HTCAPTION）交给系统处理，否则标题栏拖拽会失效
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            // 边缘缩放进行中
            let resizing = CTX.with(|c| {
                let c = c.borrow();
                c.as_ref().map(|ctx| ctx.resize.is_some()).unwrap_or(false)
            });
            if resizing {
                let state = CTX.with(|c| {
                    let c = c.borrow();
                    c.as_ref().and_then(|ctx| ctx.resize)
                });
                if let Some(st) = state {
                    let mut cur = POINT::default();
                    let _ = GetCursorPos(&mut cur);
                    let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                    let min_w = (900.0 * dpi).round() as i32;
                    let min_h = (560.0 * dpi).round() as i32;
                    let dx = cur.x - st.start_cursor.x;
                    let dy = cur.y - st.start_cursor.y;
                    let mut r = st.start_rect;
                    let d = st.dir;
                    let left = d == HTLEFT as u32
                        || d == HTTOPLEFT as u32
                        || d == HTBOTTOMLEFT as u32;
                    let right = d == HTRIGHT as u32
                        || d == HTTOPRIGHT as u32
                        || d == HTBOTTOMRIGHT as u32;
                    let top = d == HTTOP as u32
                        || d == HTTOPLEFT as u32
                        || d == HTTOPRIGHT as u32;
                    let bottom = d == HTBOTTOM as u32
                        || d == HTBOTTOMLEFT as u32
                        || d == HTBOTTOMRIGHT as u32;
                    if left {
                        r.left += dx;
                    }
                    if right {
                        r.right += dx;
                    }
                    if top {
                        r.top += dy;
                    }
                    if bottom {
                        r.bottom += dy;
                    }
                    // 最小尺寸约束
                    if r.right - r.left < min_w {
                        if left {
                            r.left = r.right - min_w;
                        } else {
                            r.right = r.left + min_w;
                        }
                    }
                    if r.bottom - r.top < min_h {
                        if top {
                            r.top = r.bottom - min_h;
                        } else {
                            r.bottom = r.top + min_h;
                        }
                    }
                    // 借用之外调用：SetWindowPos 会同步触发 WM_SIZE
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                return LRESULT(0);
            }

            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    ctx.mouse = POINT {
                        x: x as i32,
                        y: y as i32,
                    };
                    ctx.app.mouse_x = x;
                    ctx.app.mouse_y = y;
                    if let Some(start) = ctx.drag_scroll {
                        let delta = start - y;
                        ctx.drag_scroll = Some(y);
                        ctx.app.scroll = (ctx.app.scroll + delta).max(0.0);
                        ctx.app.needs_redraw = true;
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    ctx.mouse_down = true;
                    // 记录命中的元素，供 WM_LBUTTONUP 使用
                    ctx.pending_click = Some((x, y));
                }
            });
            LRESULT(0)
        }
        WM_NCLBUTTONUP | WM_CAPTURECHANGED => {
            // 缩放过程中若鼠标在窗口外松开，收到的可能是 NC 消息或捕获变更
            let was = CTX.with(|c| {
                let mut c = c.borrow_mut();
                c.as_mut()
                    .map(|ctx| {
                        let r = ctx.resize.take().is_some();
                        if r {
                            ctx.mouse_down = false;
                        }
                        r
                    })
                    .unwrap_or(false)
            });
            if was {
                let _ = ReleaseCapture();
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // 结束边缘缩放
            let was_resizing = CTX.with(|c| {
                let mut c = c.borrow_mut();
                match c.as_mut() {
                    Some(ctx) => {
                        let r = ctx.resize.take().is_some();
                        if r {
                            ctx.mouse_down = false;
                        }
                        r
                    }
                    None => false,
                }
            });
            if was_resizing {
                let _ = ReleaseCapture();
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    ctx.mouse_down = false;
                    ctx.drag_scroll = None;
                    unsafe { handle_click(ctx, hwnd, x, y) };
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    unsafe { handle_right_click(ctx, hwnd, x, y) };
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    ctx.app.scroll = (ctx.app.scroll - delta / 120.0 * 60.0).max(0.0);
                    ctx.app.needs_redraw = true;
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_CHAR => {
            let ch = wparam.0 as u16 as u32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    // 对话框输入
                    if ctx.app.dialog.is_some() {
                        match ch {
                            8 => {
                                ctx.app.rename_input.pop();
                                ctx.app.needs_redraw = true;
                            }
                            27 => {
                                ctx.app.dialog = None;
                                ctx.app.needs_redraw = true;
                            }
                            13 => {
                                // 回车确认
                                let dlg = ctx.app.dialog.take();
                                if let Some(Dialog::Rename(id, old)) = dlg {
                                    let name = if ctx.app.rename_input.trim().is_empty() {
                                        old
                                    } else {
                                        ctx.app.rename_input.trim().to_string()
                                    };
                                    if let Some(g) = ctx.app.store.games.get_mut(&id) {
                                        g.name = name;
                                    }
                                    let _ = ctx.app.store.save();
                                } else if let Some(Dialog::ConfirmRemove(id, _)) = dlg {
                                    trash_one(ctx, &id);
                                } else if let Some(Dialog::ConfirmRemoveRoot(idx, _)) = dlg {
                                    confirm_remove_root(ctx, idx);
                                } else if let Some(Dialog::ConfirmBatchRemove(_)) = dlg {
                                    confirm_batch_remove(ctx);
                                } else if let Some(Dialog::ConfirmRestore(id, _)) = dlg {
                                    restore_one(ctx, &id);
                                } else if let Some(Dialog::ConfirmDeleteForever(id, _)) = dlg {
                                    delete_one_forever(ctx, &id);
                                } else if let Some(Dialog::ConfirmBatchRestore(_)) = dlg {
                                    confirm_batch_restore(ctx);
                                } else if let Some(Dialog::ConfirmBatchDeleteForever(_)) = dlg {
                                    confirm_batch_delete_forever(ctx);
                                }
                                ctx.app.needs_redraw = true;
                            }
                            _ if ch >= 32 && ch != 127 => {
                                if let Some(c2) = char::from_u32(ch) {
                                    ctx.app.rename_input.push(c2);
                                    ctx.app.needs_redraw = true;
                                }
                            }
                            _ => {}
                        }
                        return;
                    }
                    // 搜索框输入
                    if ctx.app.search_focused {
                        if ch == 8 {
                            ctx.app.search.pop();
                        } else if ch == 27 {
                            ctx.app.search.clear();
                            ctx.app.search_focused = false;
                        } else if ch >= 32 && ch != 127 {
                            if let Some(c2) = char::from_u32(ch) {
                                ctx.app.search.push(c2);
                            }
                        }
                        ctx.app.needs_redraw = true;
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            // 模态对话框期间的按键由 WM_CHAR 处理，避免回车先启动游戏再执行对话框动作
            let modal = CTX.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|ctx| ctx.app.dialog.is_some())
                    .unwrap_or(false)
            });
            if modal {
                return LRESULT(0);
            }
            let key = wparam.0 as u32;
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    unsafe { handle_key(ctx, hwnd, key) };
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_CLOSE => {
            CTX.with(|c| {
                let mut c = c.borrow_mut();
                if let Some(ctx) = c.as_mut() {
                    let _ = ctx.app.store.save();
                }
            });
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 绘制一帧
unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_invalid() {
        return;
    }

    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
    // 逻辑像素（与 DPI 无关的设计单位）
    let w = ((rc.right - rc.left).max(1) as f32 / dpi).max(1.0);
    let h = ((rc.bottom - rc.top).max(1) as f32 / dpi).max(1.0);

    CTX.with(|c| {
        let mut c = c.borrow_mut();
        let Some(ctx) = c.as_mut() else { return };

        // 确保渲染目标存在
        if ctx.target.is_none() {
            match create_target(hwnd, rc.right as u32, rc.bottom as u32) {
                Ok((t, rt, factory, dpi)) => {
                    ctx.renderer = Some(
                        Renderer::new(t.clone(), rt, factory, dpi).expect("创建渲染器失败"),
                    );
                    ctx.target = Some(t);
                }
                Err(e) => {
                    let _ = EndPaint(hwnd, &ps);
                    return;
                }
            }
        }

        let Some(renderer) = ctx.renderer.as_ref() else {
            return;
        };
        let phys_scale = renderer.dpi_scale;
        let target = ctx.target.as_ref().unwrap();

        // 轮询后台扫描与游戏时长统计
        ctx.app.poll_scan();
        ctx.app.poll_playtime();

        // 主题变化时同步窗口描边颜色
        if ctx.last_dark != Some(ctx.app.theme.is_dark) {
            ctx.last_dark = Some(ctx.app.theme.is_dark);
            sync_border_color(hwnd, ctx.app.theme.is_dark);
        }

        // 诊断：记录客户区尺寸与帧数
        {
            let mut cr = RECT::default();
            let _ = GetClientRect(hwnd, &mut cr);
            ctx.frame_count += 1;
            if ctx.frame_count == 1 {
                let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            }
        }

        target.BeginDraw();
        renderer.begin_frame(ctx.app.theme.window);
        let hits: Vec<(crate::ui::render::Rect, Hit)> = {
            let mut frame = Frame {
                r: renderer,
                app: &mut ctx.app,
                size: (w, h),
                scale: renderer.dpi_scale,
                hits: Vec::new(),
            };
            draw(&mut frame);
            frame.hits
        };
        renderer.end_frame();
        let endres = target.EndDraw(None, None);
        if let Err(e) = endres {
        }

        // 调试：输出命中区域（物理像素）
        if ctx.frame_count == 1 {
            for (r, h) in hits.iter().take(30) {
            }
        }

        // 保存命中区域（统一转为物理像素，与鼠标消息坐标系一致）
        ctx.hits = hits
            .into_iter()
            .map(|(r, h)| (r.scale(phys_scale), h))
            .collect();
        ctx.app.needs_redraw = false;
    });

    let _ = EndPaint(hwnd, &ps);
}

/// 处理点击
unsafe fn handle_click(ctx: &mut Ctx, hwnd: HWND, x: f32, y: f32) {
    // 先处理对话框
    if ctx.app.dialog.is_some() {
        if let Some(hit) = hit_at(&ctx.hits, x, y) {
            match hit {
                Hit::DialogButton(key) => {
                    let dlg = ctx.app.dialog.take();
                    match dlg {
                        Some(Dialog::Rename(id, name)) => {
                            if key == "ok" {
                                let new_name = if ctx.app.rename_input.trim().is_empty() {
                                    name
                                } else {
                                    ctx.app.rename_input.trim().to_string()
                                };
                                if let Some(g) = ctx.app.store.games.get_mut(&id) {
                                    g.name = new_name;
                                }
                                let _ = ctx.app.store.save();
                            }
                        }
                        Some(Dialog::ConfirmRemove(id, _)) => {
                            if key == "ok" {
                                trash_one(ctx, &id);
                            }
                        }
                        Some(Dialog::ConfirmRemoveRoot(idx, _)) => {
                            if key == "ok" {
                                confirm_remove_root(ctx, idx);
                            }
                        }
                        Some(Dialog::ConfirmBatchRemove(_)) => {
                            if key == "ok" {
                                confirm_batch_remove(ctx);
                            }
                        }
                        Some(Dialog::ConfirmRestore(id, _)) => {
                            if key == "ok" {
                                restore_one(ctx, &id);
                            }
                        }
                        Some(Dialog::ConfirmDeleteForever(id, _)) => {
                            if key == "ok" {
                                delete_one_forever(ctx, &id);
                            }
                        }
                        Some(Dialog::ConfirmBatchRestore(_)) => {
                            if key == "ok" {
                                confirm_batch_restore(ctx);
                            }
                        }
                        Some(Dialog::ConfirmBatchDeleteForever(_)) => {
                            if key == "ok" {
                                confirm_batch_delete_forever(ctx);
                            }
                        }
                        Some(Dialog::Info(_)) => {}
                        None => {}
                    }
                }
                Hit::DialogCancel => {
                    ctx.app.dialog = None;
                }
                _ => {}
            }
        }
        ctx.app.needs_redraw = true;
        return;
    }

    // 排序下拉菜单
    if ctx.app.sort_menu_open {
        if let Some(hit) = hit_at(&ctx.hits, x, y) {
            match hit {
                Hit::SortOption(idx) => {
                    ctx.app.sort = match idx {
                        0 => Sort::Name,
                        1 => Sort::Recent,
                        2 => Sort::Plays,
                        _ => Sort::Added,
                    };
                    ctx.app.sort_menu_open = false;
                    ctx.app.needs_redraw = true;
                    return;
                }
                Hit::Toolbar(ToolbarItem::SortMenu) => {
                    ctx.app.sort_menu_open = false;
                    ctx.app.needs_redraw = true;
                    return;
                }
                _ => {
                    ctx.app.sort_menu_open = false;
                    ctx.app.needs_redraw = true;
                    return;
                }
            }
        }
        ctx.app.sort_menu_open = false;
        ctx.app.needs_redraw = true;
        return;
    }

    // 右键菜单
    if ctx.app.context_menu.is_some() {
        if let Some(hit) = hit_at(&ctx.hits, x, y) {
            if let Hit::ContextItem(idx) = hit {
                let (id, _) = ctx.app.context_menu.take().unwrap();
                unsafe { apply_context_action(ctx, hwnd, &id, idx) };
                ctx.app.needs_redraw = true;
                return;
            }
        }
        ctx.app.context_menu = None;
        ctx.app.needs_redraw = true;
        return;
    }

    let hit = hit_at(&ctx.hits, x, y);
    match hit {
        // 交通灯：窗口命令必须延后到消息循环执行（见 PendingAction::Window）
        Some(Hit::TrafficLight(0)) => {
            ctx.pending_action = Some(PendingAction::Window(0));
        }
        Some(Hit::TrafficLight(1)) => {
            ctx.pending_action = Some(PendingAction::Window(1));
        }
        Some(Hit::TrafficLight(2)) => {
            ctx.pending_action = Some(PendingAction::Window(2));
        }
        Some(Hit::Toolbar(ToolbarItem::Search)) => {
            ctx.app.search_focused = true;
        }
        Some(Hit::Toolbar(ToolbarItem::Grid)) => {
            ctx.app.layout = Layout::Grid;
            ctx.app.store.layout = "grid".into();
            let _ = ctx.app.store.save();
        }
        Some(Hit::Toolbar(ToolbarItem::List)) => {
            ctx.app.layout = Layout::List;
            ctx.app.store.layout = "list".into();
            let _ = ctx.app.store.save();
        }
        Some(Hit::Toolbar(ToolbarItem::AddFolder)) => {
            ctx.pending_action = Some(PendingAction::PickFolder);
        }
        Some(Hit::Toolbar(ToolbarItem::Theme)) => {
            ctx.app.toggle_theme();
        }
        Some(Hit::Toolbar(ToolbarItem::Batch)) => {
            ctx.app.multi_mode = !ctx.app.multi_mode;
            if !ctx.app.multi_mode {
                ctx.app.multi_selected.clear();
                ctx.app.selected = None;
            }
            ctx.app.needs_redraw = true;
        }
        Some(Hit::BatchAction(key)) => {
            match key {
                "all" => {
                    for id in ctx.app.visible_ids() {
                        ctx.app.multi_selected.insert(id);
                    }
                }
                "none" => ctx.app.multi_selected.clear(),
                "favorite" => {
                    for id in &ctx.app.multi_selected {
                        if let Some(g) = ctx.app.store.games.get_mut(id) {
                            g.favorite = true;
                        }
                    }
                    let _ = ctx.app.store.save();
                }
                "remove" => {
                    if !ctx.app.multi_selected.is_empty() {
                        ctx.app.dialog = Some(Dialog::ConfirmBatchRemove(
                            ctx.app.multi_selected.len(),
                        ));
                    }
                }
                "restore" => {
                    if !ctx.app.multi_selected.is_empty() {
                        ctx.app.dialog = Some(Dialog::ConfirmBatchRestore(
                            ctx.app.multi_selected.len(),
                        ));
                    }
                }
                "delete_forever" => {
                    if !ctx.app.multi_selected.is_empty() {
                        ctx.app.dialog = Some(Dialog::ConfirmBatchDeleteForever(
                            ctx.app.multi_selected.len(),
                        ));
                    }
                }
                "cancel" => {
                    ctx.app.multi_mode = false;
                    ctx.app.multi_selected.clear();
                }
                _ => {}
            }
            ctx.app.needs_redraw = true;
            return;
        }
        Some(Hit::Toolbar(ToolbarItem::SortMenu)) => {
            ctx.app.sort_menu_open = true;
        }
        Some(Hit::Sidebar(SidebarHit::View(v))) => {
            ctx.app.view = v;
            ctx.app.selected = None;
            ctx.app.scroll = 0.0;
            ctx.app.store.view = match v {
                View::All => "all",
                View::Recent => "recent",
                View::Favorite => "favorite",
                View::Trash => "trash",
                View::Root(_) => "all",
            }
            .into();
            let _ = ctx.app.store.save();
        }
        Some(Hit::Sidebar(SidebarHit::AddFolder)) => {
            ctx.pending_action = Some(PendingAction::PickFolder);
        }
        Some(Hit::Sidebar(SidebarHit::RemoveRoot(idx, name))) => {
            ctx.app.dialog = Some(Dialog::ConfirmRemoveRoot(idx, name));
        }
        Some(Hit::Card(id)) => {
            if ctx.app.multi_mode {
                // 批量模式：点击切换多选，不启动游戏
                if !ctx.app.multi_selected.remove(&id) {
                    ctx.app.multi_selected.insert(id);
                }
            } else if ctx.app.selected.as_deref() == Some(id.as_str()) {
                // 普通模式：若已选中，则视为双击启动
                unsafe { launch_game(ctx, &id) };
            } else {
                ctx.app.selected = Some(id);
            }
        }
        Some(Hit::InspectorButton(key)) => {
            let Some(id) = ctx.app.selected.clone() else { return };
            match key {
                "launch" => launch_game(ctx, &id),
                "restore" => {
                    if let Some(g) = ctx.app.game(&id) {
                        ctx.app.dialog = Some(Dialog::ConfirmRestore(g.id.clone(), g.name.clone()));
                    }
                }
                "delete_forever" => {
                    if let Some(g) = ctx.app.game(&id) {
                        ctx.app.dialog =
                            Some(Dialog::ConfirmDeleteForever(g.id.clone(), g.name.clone()));
                    }
                }
                "folder" => {
                    if let Some(g) = ctx.app.game(&id) {
                        unsafe { open_folder(&g.dir) };
                    }
                }
                "rename" => {
                    if let Some(g) = ctx.app.store.games.get(&id) {
                        ctx.app.rename_input = g.name.clone();
                        ctx.app.dialog = Some(Dialog::Rename(g.id.clone(), g.name.clone()));
                    }
                }
                "cover" => {
                    ctx.pending_action = Some(PendingAction::PickCover(id.clone()));
                }
                "remove" => {
                    if let Some(g) = ctx.app.store.games.get(&id) {
                        ctx.app.dialog = Some(Dialog::ConfirmRemove(g.id.clone(), g.name.clone()));
                    }
                }
                _ => {}
            }
        }
        _ => {
            // 点空白处取消选择
            if ctx.app.selected.is_some() {
                ctx.app.selected = None;
            }
            ctx.app.search_focused = false;
        }
    }
    ctx.app.needs_redraw = true;
}

/// 右键点击
unsafe fn handle_right_click(ctx: &mut Ctx, hwnd: HWND, x: f32, y: f32) {
    if let Some(hit) = hit_at(&ctx.hits, x, y) {
        if let Hit::Card(id) = hit {
            if ctx.app.multi_mode {
                // 批量模式下右键也切换多选
                if !ctx.app.multi_selected.remove(&id) {
                    ctx.app.multi_selected.insert(id.clone());
                }
            } else {
                ctx.app.selected = Some(id.clone());
                ctx.app.context_menu = Some((id, POINT { x: x as i32, y: y as i32 }));
            }
            return;
        }
    }
    ctx.app.context_menu = None;
}

/// 上下文菜单动作
unsafe fn apply_context_action(ctx: &mut Ctx, hwnd: HWND, id: &str, idx: usize) {
    // 回收站里的右键菜单：还原 / 打开目录 / 彻底删除
    if ctx.app.view == View::Trash {
        match idx {
            0 => {
                if let Some(g) = ctx.app.game(id) {
                    ctx.app.dialog =
                        Some(Dialog::ConfirmRestore(g.id.clone(), g.name.clone()));
                }
            }
            1 => {
                if let Some(g) = ctx.app.game(id) {
                    unsafe { open_folder(&g.dir) };
                }
            }
            2 => {
                if let Some(g) = ctx.app.game(id) {
                    ctx.app.dialog =
                        Some(Dialog::ConfirmDeleteForever(g.id.clone(), g.name.clone()));
                }
            }
            _ => {}
        }
        return;
    }
    match idx {
        0 => launch_game(ctx, id),
        1 => {
            if let Some(g) = ctx.app.store.games.get(id) {
                unsafe { open_folder(&g.dir) };
            }
        }
        2 => {
            if let Some(g) = ctx.app.store.games.get_mut(id) {
                g.favorite = !g.favorite;
            }
            let _ = ctx.app.store.save();
        }
        3 => {
            if let Some(g) = ctx.app.store.games.get(id) {
                ctx.app.rename_input = g.name.clone();
                ctx.app.dialog = Some(Dialog::Rename(g.id.clone(), g.name.clone()));
            }
        }
        4 => ctx.pending_action = Some(PendingAction::PickCover(id.to_string())),
        5 => {
            if let Some(g) = ctx.app.store.games.get(id) {
                ctx.app.dialog = Some(Dialog::ConfirmRemove(g.id.clone(), g.name.clone()));
            }
        }
        _ => {}
    }
}

/// 键盘快捷键
unsafe fn handle_key(ctx: &mut Ctx, hwnd: HWND, key: u32) {
    // ESC：退出批量模式 / 清除选择
    if key == 0x1B {
        if ctx.app.multi_mode {
            ctx.app.multi_mode = false;
            ctx.app.multi_selected.clear();
        } else {
            ctx.app.selected = None;
        }
        return;
    }
    // Ctrl+A：批量模式下全选当前视图
    if key == 0x41 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
        if ctx.app.multi_mode {
            for id in ctx.app.visible_ids() {
                ctx.app.multi_selected.insert(id);
            }
        }
        return;
    }
    // Ctrl+F 聚焦搜索
    if key == 0x46 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
        ctx.app.search_focused = true;
        return;
    }
    // Enter 启动选中游戏（批量模式下不启动）
    if key == 0x0D {
        if !ctx.app.multi_mode {
            if let Some(id) = ctx.app.selected.clone() {
                unsafe { launch_game(ctx, &id) };
            }
        }
        return;
    }
    // Delete 移除：批量模式下移除所有选中项
    if key == 0x2E {
        let in_trash = ctx.app.view == View::Trash;
        if ctx.app.multi_mode {
            if !ctx.app.multi_selected.is_empty() {
                let n = ctx.app.multi_selected.len();
                ctx.app.dialog = Some(if in_trash {
                    Dialog::ConfirmBatchDeleteForever(n)
                } else {
                    Dialog::ConfirmBatchRemove(n)
                });
            }
        } else if let Some(id) = ctx.app.selected.clone() {
            if let Some(g) = ctx.app.game(&id) {
                ctx.app.dialog = Some(if in_trash {
                    Dialog::ConfirmDeleteForever(g.id.clone(), g.name.clone())
                } else {
                    Dialog::ConfirmRemove(g.id.clone(), g.name.clone())
                });
            }
        }
        return;
    }
    // Ctrl+Shift+L 切换深浅色
    if key == 0x4C
        && GetKeyState(VK_CONTROL.0 as i32) < 0
        && GetKeyState(VK_SHIFT.0 as i32) < 0
    {
        ctx.app.toggle_theme();
        return;
    }
    // Ctrl+R 重新扫描
    if key == 0x52 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
        ctx.app.start_scan();
        return;
    }
}

/// 确认删除来源目录：只改库，不碰磁盘文件；修正当前视图索引。
fn confirm_remove_root(ctx: &mut Ctx, index: usize) {
    let removed = ctx.app.store.remove_root(index);
    // View::Root(i) 索引会因删除而错位：若删除的是当前视图或其之前的目录，回到"全部游戏"
    if let View::Root(i) = ctx.app.view {
        if i >= index {
            ctx.app.view = View::All;
            ctx.app.store.view = "all".into();
            ctx.app.selected = None;
        }
    }
    ctx.app.status = format!("已删除目录（{} 个游戏移入回收站，磁盘文件未动）", removed);
    let _ = ctx.app.store.save();
}

/// 单个移入回收站：清掉选中态，避免检查器留在已移走的游戏上。
fn trash_one(ctx: &mut Ctx, id: &str) {
    ctx.app.store.trash_game(id);
    if ctx.app.selected.as_deref() == Some(id) {
        ctx.app.selected = None;
    }
    ctx.app.multi_selected.remove(id);
    ctx.app.status = "已移到回收站（磁盘文件未动）".into();
    let _ = ctx.app.store.save();
}

/// 从回收站还原。
fn restore_one(ctx: &mut Ctx, id: &str) {
    ctx.app.store.restore_game(id);
    if ctx.app.selected.as_deref() == Some(id) {
        ctx.app.selected = None;
    }
    ctx.app.multi_selected.remove(id);
    ctx.app.status = "已还原到游戏库".into();
    let _ = ctx.app.store.save();
}

/// 彻底删除：只删库记录，磁盘文件不动。
fn delete_one_forever(ctx: &mut Ctx, id: &str) {
    ctx.app.store.delete_forever(id);
    if ctx.app.selected.as_deref() == Some(id) {
        ctx.app.selected = None;
    }
    ctx.app.multi_selected.remove(id);
    ctx.app.status = "已从库中彻底删除（磁盘文件未动）".into();
    let _ = ctx.app.store.save();
}

/// 批量移入回收站。
fn confirm_batch_remove(ctx: &mut Ctx) {
    let ids: Vec<String> = ctx.app.multi_selected.iter().cloned().collect();
    for id in &ids {
        ctx.app.store.trash_game(&id);
    }
    ctx.app.selected = None;
    ctx.app.multi_selected.clear();
    ctx.app.status = format!("已将 {} 个游戏移到回收站（磁盘文件未动）", ids.len());
    let _ = ctx.app.store.save();
}

/// 批量还原。
fn confirm_batch_restore(ctx: &mut Ctx) {
    let ids: Vec<String> = ctx.app.multi_selected.iter().cloned().collect();
    for id in &ids {
        ctx.app.store.restore_game(&id);
    }
    ctx.app.selected = None;
    ctx.app.multi_selected.clear();
    ctx.app.status = format!("已还原 {} 个游戏", ids.len());
    let _ = ctx.app.store.save();
}

/// 批量彻底删除。
fn confirm_batch_delete_forever(ctx: &mut Ctx) {
    let ids: Vec<String> = ctx.app.multi_selected.iter().cloned().collect();
    for id in &ids {
        ctx.app.store.delete_forever(&id);
    }
    ctx.app.selected = None;
    ctx.app.multi_selected.clear();
    ctx.app.status = format!("已彻底删除 {} 条库记录（磁盘文件未动）", ids.len());
    let _ = ctx.app.store.save();
}

/// 启动游戏，并在后台统计本次运行时长（进程退出后累加到 play_seconds）。
unsafe fn launch_game(ctx: &mut Ctx, id: &str) {
    // 回收站里的条目只是库记录，不允许启动
    if ctx.app.view == View::Trash {
        return;
    }
    let Some(game) = ctx.app.store.games.get(id) else {
        return;
    };
    let exe = game.exe.clone();
    let dir = game.dir.clone();
    let name = game.name.clone();
    ctx.app.store.mark_played(id);
    let _ = ctx.app.store.save();
    let tx = ctx.app.playtime_tx.clone();
    let game_id = id.to_string();

    unsafe {
        let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        let mut file: Vec<u16> = exe.to_string_lossy().encode_utf16().collect();
        file.push(0);
        let mut dirw: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
        dirw.push(0);

        // 用 ShellExecuteExW + SEE_MASK_NOCLOSEPROCESS 取得进程句柄，
        // 才能在游戏退出时算出真实运行时长。
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpDirectory: PCWSTR(dirw.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let ok = ShellExecuteExW(&mut sei).is_ok();
        if !ok || sei.hProcess.is_invalid() {
            // 兜底：某些程序不返回进程句柄时退回普通启动，不计时长
            let res = ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                None,
                PCWSTR(dirw.as_ptr()),
                SW_SHOWNORMAL,
            );
            if res.0 as isize <= 32 {
                ctx.app.status = "启动失败：找不到可执行文件".into();
            } else {
                ctx.app.status = format!("已启动：{}", name);
            }
            return;
        }

        ctx.app.status = format!("已启动：{}", name);
        // 后台线程等待进程退出，把运行时长回传给 UI 累加。
        // HANDLE 不是 Send，转成 isize 传递，线程内再还原为 HANDLE。
        let handle_raw = sei.hProcess.0 as isize;
        std::thread::spawn(move || {
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::System::Threading::WaitForSingleObject;
            let handle = HANDLE(handle_raw as *mut core::ffi::c_void);
            let start = std::time::Instant::now();
            unsafe {
                // INFINITE = 0xFFFFFFFF：一直等到游戏进程结束
                let _ = WaitForSingleObject(handle, 0xFFFF_FFFF);
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
            let secs = start.elapsed().as_secs() as u32;
            if let Some(tx) = tx {
                let _ = tx.send((game_id, secs));
            }
        });
    }
}

/// 打开所在目录
unsafe fn open_folder(dir: &std::path::Path) {
    unsafe {
        let mut verb: Vec<u16> = "open".encode_utf16().collect();
        verb.push(0);
        let mut wide: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
        wide.push(0);
        let res = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if res.0 as isize <= 32 {
            // 回退：explorer
            let mut cmd: Vec<u16> = format!("explorer \"{}\"", dir.to_string_lossy())
                .encode_utf16()
                .collect();
            cmd.push(0);
            let mut verb: Vec<u16> = "open".encode_utf16().collect();
            verb.push(0);
            let _ = ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(cmd.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}

/// 选择文件夹（使用 Shell 原生对话框，兼容性好且无需 COM 交互）
/// 打开目录选择对话框（返回选中的目录）
unsafe fn pick_folder_external(hwnd: HWND) -> Option<std::path::PathBuf> {
    let mut display_name = [0u16; 260];
    let title: Vec<u16> = "选择游戏所在目录".encode_utf16().collect();
    let bi = BROWSEINFOW {
        hwndOwner: hwnd,
        pidlRoot: std::ptr::null_mut(),
        pszDisplayName: windows::core::PWSTR(display_name.as_mut_ptr()),
        lpszTitle: windows::core::PCWSTR(title.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        lpfn: None,
        lParam: windows::Win32::Foundation::LPARAM(0),
        iImage: 0,
    };
    let pidl = SHBrowseForFolderW(&bi as *const BROWSEINFOW);
    if pidl.is_null() {
        return None; // 用户取消
    }
    let mut path_buf = [0u16; 260];
    let mut result = None;
    if SHGetPathFromIDListW(pidl, &mut path_buf).as_bool() {
        // 只取第一个 NUL 之前的内容，避免尾部填充的 NUL
        let len = path_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(path_buf.len());
        result = Some(std::path::PathBuf::from(String::from_utf16_lossy(
            &path_buf[..len],
        )));
    }
    // 释放 PIDL
    CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
    result
}

/// 选择封面图片（使用 Shell 通用文件对话框，避免 COM 交互崩溃）
unsafe fn pick_cover_external(hwnd: HWND) -> Option<std::path::PathBuf> {
    let mut filename = [0u16; 260];
    let mut filter = [0u16; 64];
    // "图片文件\0*.jpg;*.jpeg;*.png;*.bmp;*.webp\0\0"
    let f1: Vec<u16> = "图片文件".encode_utf16().collect();
    let f2: Vec<u16> = "*.jpg;*.jpeg;*.png;*.bmp;*.webp".encode_utf16().collect();
    let mut fi = 0usize;
    for c in &f1 {
        filter[fi] = *c;
        fi += 1;
    }
    filter[fi] = 0;
    fi += 1;
    for c in &f2 {
        filter[fi] = *c;
        fi += 1;
    }
    filter[fi] = 0;
    fi += 1;
    filter[fi] = 0;

    let ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        hInstance: windows::Win32::Foundation::HINSTANCE(std::ptr::null_mut()),
        lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(filename.as_mut_ptr()),
        nMaxFile: 260,
        lpstrTitle: windows::core::PCWSTR(
            "选择封面图片".encode_utf16().collect::<Vec<u16>>().as_ptr(),
        ),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let mut ofn = ofn;
    if GetOpenFileNameW(&mut ofn as *mut OPENFILENAMEW).as_bool() {
        let len = filename
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(filename.len());
        return Some(std::path::PathBuf::from(String::from_utf16_lossy(
            &filename[..len],
        )));
    }
    None
}
