//! Custom non-activating (`WS_EX_NOACTIVATE`) overflow popup window for `⋯` scenes.
//!
//! Per Section 2.1, 2.3, AT-11, and AT-29 of spec.md:
//! - Standard Win32 `TrackPopupMenu` requires the owner window to take foreground focus to close on outside click.
//! - Because scene switching must NEVER steal foreground keyboard focus from trading/coding apps,
//!   the `⋯` popup is implemented as a custom `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`
//!   window that returns `MA_NOACTIVATE` on `WM_MOUSEACTIVATE`.
//! - Opens in the direction that fits inside the monitor's `work_area`.
//! - Closes automatically on item selection, clicking `⋯` again, or a short one-shot timer after pointer leave.

use crate::config::{RectData, Scene, WindowBinding};
use crate::launcher::app_icons::LauncherIcons;
use crate::launcher::input::SceneWheel;
#[cfg(windows)]
use crate::launcher::layered_frame::LayeredFrame;
use crate::launcher::paint::{
    colors, draw_checkmark_gdiplus, draw_rounded_rect_border_gdiplus,
    draw_rounded_rect_gradient_border, draw_scene_icon, draw_variant_dots_at, fill_rounded_gradient,
    fill_rounded_rect_gdiplus, GdiThemeCache, GdiplusContext,
};
use crate::launcher::variant_fan::{
    FanAxis, FanOutcome, VariantFanHost, WindowSnapshot, HOLD_OPEN_DELAY_MS,
};
use crate::platform::monitors::dip_to_px;
use crate::platform::WindowSystem;
use crate::scenes::bindings::BindingResolver;
use std::rc::Rc;

/// Custom message sent to the main launcher HWND when an overflow scene item is selected.
/// `WPARAM` contains the index into the current `overflow_scenes` list.
/// `LPARAM` is `0` for the preferred/default variant, or `variant_index + 1` for a specific variant.
pub const WM_APP_OVERFLOW_SELECT: u32 = 0x8000 + 3; // WM_APP + 3
/// Posted to the launcher host with the owning bar HWND in WPARAM.
pub(super) const WM_APP_OVERFLOW_FAN_OPENED: u32 = 0x8000 + 17;

const TIMER_OVERFLOW_MOUSE_CHECK: usize = 301;
const TIMER_OVERFLOW_FAN_HOLD: usize = 302;
const ROW_HEIGHT_DIP: i32 = 34;
const POPUP_WIDTH_DIP: i32 = 176;
const POPUP_PAD_DIP: i32 = 5;
const OVERFLOW_CORNER_RADIUS_DIP: i32 = 10;

fn overflow_content_height(item_count: usize, dpi: u32) -> i32 {
    let rows = i32::try_from(item_count.max(1)).unwrap_or(i32::MAX);
    rows.saturating_mul(dip_to_px(ROW_HEIGHT_DIP, dpi))
        .saturating_add(2 * dip_to_px(POPUP_PAD_DIP, dpi))
}

/// Compute the screen rectangle for the overflow popup so it stays within `work_area` (Section 2.3).
pub fn compute_overflow_popup_rect(
    anchor_screen_rect: RectData,
    item_count: usize,
    dpi: u32,
    work_area: RectData,
) -> RectData {
    let width = dip_to_px(POPUP_WIDTH_DIP, dpi).min(work_area.width().max(0));
    let height = overflow_content_height(item_count, dpi).min(work_area.height().max(0));
    let gap = dip_to_px(4, dpi);

    // Prefer opening below the anchor button; if it overflows bottom of work_area, open above
    let mut y = anchor_screen_rect.bottom + gap;
    if y + height > work_area.bottom && anchor_screen_rect.top - gap - height >= work_area.top {
        y = anchor_screen_rect.top - gap - height;
    }
    y = y.clamp(
        work_area.top,
        (work_area.bottom - height).max(work_area.top),
    );

    // Prefer aligning left edge with anchor button; clamp to right edge of work_area
    let mut x = anchor_screen_rect.left;
    if x + width > work_area.right {
        x = anchor_screen_rect.right - width;
    }
    x = x.clamp(work_area.left, (work_area.right - width).max(work_area.left));

    RectData {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

#[cfg(windows)]
pub struct OverflowPopup {
    hwnd: windows::Win32::Foundation::HWND,
    parent_hwnd: windows::Win32::Foundation::HWND,
    host_hwnd: windows::Win32::Foundation::HWND,
    scenes: Vec<Scene>,
    app_icons: Rc<LauncherIcons>,
    active_scene_id: Option<String>,
    hovered_idx: Option<usize>,
    pressed: Option<usize>,
    tracking_leave: bool,
    window_width: i32,
    width: i32,
    height: i32,
    scroll: i32,
    wheel: SceneWheel,
    dpi: u32,
    font_dpi: u32,
    font: windows::Win32::Graphics::Gdi::HFONT,
    visible: bool,
    work_area: RectData,
    theme: GdiThemeCache,
    variant_fan: VariantFanHost,
}

#[cfg(windows)]
impl Drop for OverflowPopup {
    fn drop(&mut self) {
        use windows::Win32::Graphics::Gdi::{DeleteObject, HGDIOBJ};
        unsafe {
            if !self.font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.font.0));
            }
        }
    }
}

#[cfg(windows)]
unsafe fn create_popup_font(dpi: u32) -> windows::Win32::Graphics::Gdi::HFONT {
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, FF_DONTCARE,
        FW_NORMAL, OUT_DEFAULT_PRECIS,
    };
    CreateFontW(
        -dip_to_px(13, dpi.max(96)),
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        FF_DONTCARE.0 as u32,
        w!("Segoe UI Variable Text"),
    )
}

#[cfg(windows)]
impl OverflowPopup {
    pub fn create(
        parent_hwnd: windows::Win32::Foundation::HWND,
        host_hwnd: windows::Win32::Foundation::HWND,
        gdiplus: GdiplusContext,
    ) -> Result<Box<Self>, String> {
        use std::sync::Once;
        use windows::core::w;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, LoadCursorW, RegisterClassW, SetWindowLongPtrW, CS_DROPSHADOW,
            CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, IDC_ARROW, WNDCLASSW, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VSCROLL,
        };

        static REGISTER_ONCE: Once = Once::new();
        let class_name = w!("KiriOverflowPopupClass");

        unsafe {
            let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            REGISTER_ONCE.call_once(|| {
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                    lpfnWndProc: Some(overflow_wndproc),
                    hInstance: hinstance.into(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            });

            let mut popup = Box::new(Self {
                hwnd: HWND::default(),
                parent_hwnd,
                host_hwnd,
                scenes: Vec::new(),
                app_icons: Rc::new(LauncherIcons::default()),
                active_scene_id: None,
                hovered_idx: None,
                pressed: None,
                tracking_leave: false,
                window_width: 0,
                width: 0,
                height: 0,
                scroll: 0,
                wheel: SceneWheel::default(),
                dpi: 96,
                font_dpi: 96,
                font: create_popup_font(96),
                visible: false,
                work_area: RectData::default(),
                theme: GdiThemeCache::with_context(96, gdiplus.clone()),
                variant_fan: VariantFanHost::new(gdiplus),
            });

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class_name,
                w!(""),
                WS_POPUP | WS_VSCROLL,
                0,
                0,
                10,
                10,
                Some(parent_hwnd),
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| format!("Failed to create overflow popup: {}", e))?;

            popup.hwnd = hwnd;
            let ptr = &mut *popup as *mut Self as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);

            Ok(popup)
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub(super) fn populate_fan_window_status(
        &mut self,
        bindings: &[WindowBinding],
        resolver: &BindingResolver,
        sys: &dyn WindowSystem,
    ) {
        self.variant_fan.populate_window_status(
            bindings,
            resolver,
            sys,
            &WindowSnapshot::default(),
        );
    }

    fn apply_fan_update(&mut self, update: impl FnOnce(&mut VariantFanHost) -> FanOutcome) -> bool {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

        if !matches!(update(&mut self.variant_fan), FanOutcome::Opened) {
            return false;
        }

        unsafe {
            let _ = PostMessageW(
                Some(self.host_hwnd),
                WM_APP_OVERFLOW_FAN_OPENED,
                WPARAM(self.parent_hwnd.0 as usize),
                LPARAM(0),
            );
        }
        true
    }

    pub fn hide(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, ShowWindow, SW_HIDE};
        if self.variant_fan.is_active() {
            self.variant_fan.cancel();
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        if !self.visible {
            return;
        }
        self.visible = false;
        self.hovered_idx = None;
        self.pressed = None;
        self.tracking_leave = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_OVERFLOW_FAN_HOLD);
            let _ = KillTimer(Some(self.hwnd), TIMER_OVERFLOW_MOUSE_CHECK);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub(super) fn toggle_or_show(
        &mut self,
        scenes: Vec<Scene>,
        active_scene_id: Option<String>,
        anchor_screen_rect: RectData,
        work_area: RectData,
        dpi: u32,
        app_icons: Rc<LauncherIcons>,
    ) {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::InvalidateRect;
        use windows::Win32::UI::Controls::SetScrollInfo;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClientRect, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST, SB_VERT, SCROLLINFO,
            SIF_PAGE, SIF_POS, SIF_RANGE, SWP_NOACTIVATE, SW_SHOWNOACTIVATE,
        };

        if self.visible {
            self.hide();
            return;
        }
        if scenes.is_empty() {
            return;
        }

        let rc = compute_overflow_popup_rect(anchor_screen_rect, scenes.len(), dpi, work_area);
        if rc.width() <= 0 || rc.height() <= 0 {
            return;
        }
        self.scenes = scenes;
        self.app_icons = app_icons;
        self.active_scene_id = active_scene_id;
        self.work_area = work_area;
        self.dpi = dpi.max(96);
        self.theme.ensure_dpi(self.dpi);
        if self.font_dpi != self.dpi {
            unsafe {
                let new_font = create_popup_font(self.dpi);
                if !self.font.0.is_null() {
                    let _ = windows::Win32::Graphics::Gdi::DeleteObject(
                        windows::Win32::Graphics::Gdi::HGDIOBJ(self.font.0),
                    );
                }
                self.font = new_font;
                self.font_dpi = self.dpi;
            }
        }
        self.hovered_idx = None;
        self.pressed = None;
        self.tracking_leave = false;
        self.window_width = rc.width();
        self.scroll = 0;
        self.wheel = SceneWheel::default();

        unsafe {
            SetScrollInfo(
                self.hwnd,
                SB_VERT,
                &SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                    nMax: overflow_content_height(self.scenes.len(), self.dpi) - 1,
                    nPage: rc.height() as u32,
                    ..Default::default()
                },
                false,
            );
            let mut client = RECT::default();
            if SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                rc.width(),
                rc.height(),
                SWP_NOACTIVATE,
            )
            .is_err()
                || GetClientRect(self.hwnd, &mut client).is_err()
            {
                return;
            }
            self.width = client.right;
            self.height = client.bottom;
            self.visible = true;
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            // Fallback outside-close timer while popup is open
            let _ = SetTimer(Some(self.hwnd), TIMER_OVERFLOW_MOUSE_CHECK, 350, None);
        }
    }

    fn row_height(&self) -> i32 {
        dip_to_px(ROW_HEIGHT_DIP, self.dpi)
    }

    fn viewport(&self) -> RectData {
        let pad = dip_to_px(POPUP_PAD_DIP, self.dpi);
        RectData {
            left: pad,
            top: pad,
            right: self.width - pad,
            bottom: self.height - pad,
        }
    }

    fn visible_rows(&self) -> std::ops::Range<usize> {
        let viewport = self.viewport();
        if viewport.width() <= 0 || viewport.height() <= 0 {
            return 0..0;
        }
        let row_height = self.row_height();
        let first = (self.scroll / row_height) as usize;
        let last = ((self.scroll + viewport.height() - 1) / row_height) as usize;
        first..(last + 1).min(self.scenes.len())
    }

    fn row_view_rect(&self, index: usize) -> RectData {
        let viewport = self.viewport();
        let top = viewport.top + (index as i32) * self.row_height() - self.scroll;
        RectData {
            left: viewport.left,
            top,
            right: viewport.right,
            bottom: top + self.row_height(),
        }
    }

    fn row_screen_rect(&self, index: usize) -> Option<RectData> {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        if !self.visible_rows().contains(&index) {
            return None;
        }
        let row = self.row_view_rect(index);
        let viewport = self.viewport();
        let mut origin = POINT::default();
        if !unsafe { ClientToScreen(self.hwnd, &mut origin) }.as_bool() {
            return None;
        }
        Some(RectData {
            left: origin.x + row.left,
            top: origin.y + row.top.max(viewport.top),
            right: origin.x + row.right,
            bottom: origin.y + row.bottom.min(viewport.bottom),
        })
    }

    fn hit_test(&self, lparam: windows::Win32::Foundation::LPARAM) -> Option<usize> {
        let x = lparam.0 as i16 as i32;
        let y = (lparam.0 >> 16) as i16 as i32;
        let viewport = self.viewport();
        if !crate::launcher::input::point_in_rect(x, y, &viewport) {
            return None;
        }
        let index = ((y - viewport.top + self.scroll) / self.row_height()) as usize;
        (index < self.scenes.len()).then_some(index)
    }

    fn max_scroll(&self) -> i32 {
        (overflow_content_height(self.scenes.len(), self.dpi) - self.height).max(0)
    }

    fn scroll_to(&mut self, requested: i32) {
        use windows::Win32::Graphics::Gdi::InvalidateRect;
        use windows::Win32::UI::Controls::SetScrollInfo;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture};
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SB_VERT, SCROLLINFO, SIF_POS};

        let next = requested.clamp(0, self.max_scroll());
        if next == self.scroll {
            return;
        }
        self.scroll = next;
        self.hovered_idx = None;
        self.pressed = None;
        let cancel_fan = self.variant_fan.is_active();
        if cancel_fan {
            self.variant_fan.cancel();
        }
        let hwnd = self.hwnd;
        unsafe {
            if cancel_fan {
                let _ = KillTimer(Some(hwnd), TIMER_OVERFLOW_FAN_HOLD);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            SetScrollInfo(
                hwnd,
                SB_VERT,
                &SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_POS,
                    nPos: next,
                    ..Default::default()
                },
                true,
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn overflow_wndproc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{COLORREF, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, DrawTextW, EndPaint, GetStockObject, IntersectClipRect, InvalidateRect,
        RestoreDC, SaveDC, SelectObject, SetBkMode, SetTextColor, DEFAULT_GUI_FONT,
        DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ,
        PAINTSTRUCT, TRANSPARENT,
    };
    use windows::Win32::Graphics::GdiPlus::{
        CombineModeReplace, GdipCreateFromHDC, GdipDeleteGraphics, GdipSetClipRectI,
        GdipSetInterpolationMode, GdipSetSmoothingMode, GpGraphics, InterpolationModeHighQualityBicubic,
        Ok as GpOk, SmoothingModeAntiAlias,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetCursorPos, GetScrollInfo, GetWindowLongPtrW, GetWindowRect, KillTimer,
        PostMessageW, SetTimer, GWLP_USERDATA, MA_NOACTIVATE, PRF_NONCLIENT, SB_BOTTOM, SB_LINEDOWN,
        SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT,
        SCROLLBAR_COMMAND, SCROLLINFO, SIF_TRACKPOS, WM_CAPTURECHANGED, WM_DPICHANGED,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN,
        WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_PAINT, WM_PRINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
        WM_VSCROLL,
    };
    const WM_MOUSELEAVE: u32 = 0x02A3;

    let res = std::panic::catch_unwind(|| {
        // Scrollbar handling by Win32 can synchronously send messages to this window.
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_DPICHANGED => return LRESULT(0),
            WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_NCLBUTTONDOWN => {
                let result = DefWindowProcW(hwnd, msg, wparam, lparam);
                let _ = InvalidateRect(Some(hwnd), None, false);
                return result;
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN
            | WM_RBUTTONUP | WM_CAPTURECHANGED | WM_TIMER | WM_MOUSEWHEEL | WM_VSCROLL
            | WM_PAINT => {}
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverflowPopup;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let popup = &mut *ptr;

        match msg {
            WM_MOUSEMOVE => {
                if popup.variant_fan.is_active() {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok()
                        && popup.apply_fan_update(|fan| fan.on_move(pt.x, pt.y))
                    {
                        let _ = KillTimer(Some(hwnd), TIMER_OVERFLOW_FAN_HOLD);
                    }
                    return LRESULT(0);
                }
                if !popup.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    popup.tracking_leave = TrackMouseEvent(&mut tme).is_ok();
                }
                let new_hover = popup.hit_test(lparam);
                if new_hover != popup.hovered_idx {
                    popup.hovered_idx = new_hover;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                popup.tracking_leave = false;
                if popup.variant_fan.is_active() {
                    return LRESULT(0);
                }
                let had_press = popup.pressed.take().is_some();
                if popup.hovered_idx.take().is_some() || had_press {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                if popup.variant_fan.is_sticky() {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok()
                        && matches!(popup.variant_fan.on_down(pt.x, pt.y), FanOutcome::Cancelled)
                    {
                        let _ = ReleaseCapture();
                        popup.pressed = None;
                        let mut win_rc = RECT::default();
                        if GetWindowRect(hwnd, &mut win_rc).is_ok()
                            && (pt.x < win_rc.left
                                || pt.x >= win_rc.right
                                || pt.y < win_rc.top
                                || pt.y >= win_rc.bottom)
                        {
                            popup.hide();
                        } else {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                    return LRESULT(0);
                }
                let hit = popup.hit_test(lparam);
                popup.pressed = hit;
                if let Some(idx) = hit {
                    if popup.scenes[idx].variants.len() > 1 {
                        if let Some(anchor) = popup.row_screen_rect(idx) {
                            let mut pt = POINT::default();
                            if GetCursorPos(&mut pt).is_ok()
                                && popup.variant_fan.begin_press(
                                    &popup.scenes[idx],
                                    anchor,
                                    popup.work_area,
                                    FanAxis::Horizontal,
                                    popup.dpi,
                                    pt.x,
                                    pt.y,
                                    popup.app_icons.clone(),
                                )
                            {
                                let _ = SetCapture(hwnd);
                                let _ = SetTimer(
                                    Some(hwnd),
                                    TIMER_OVERFLOW_FAN_HOLD,
                                    HOLD_OPEN_DELAY_MS,
                                    None,
                                );
                            }
                        }
                    }
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => {
                if popup.variant_fan.is_active() {
                    let _ = KillTimer(Some(hwnd), TIMER_OVERFLOW_FAN_HOLD);
                    let _ = popup.variant_fan.cancel();
                    let _ = ReleaseCapture();
                    popup.pressed = None;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                if popup.variant_fan.is_active() {
                    let _ = KillTimer(Some(hwnd), TIMER_OVERFLOW_FAN_HOLD);
                    let _ = popup.variant_fan.cancel();
                    popup.pressed = None;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if popup.variant_fan.is_active() {
                    let _ = KillTimer(Some(hwnd), TIMER_OVERFLOW_FAN_HOLD);
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    match popup.variant_fan.on_up(pt.x, pt.y) {
                        FanOutcome::EnteredSticky => return LRESULT(0),
                        FanOutcome::ClickDefault { .. } => {
                            let _ = ReleaseCapture();
                            let pressed = popup.pressed.take();
                            if let Some(idx) =
                                popup.hit_test(lparam).filter(|hit| Some(*hit) == pressed)
                            {
                                let parent = popup.parent_hwnd;
                                popup.hide();
                                let _ = PostMessageW(
                                    Some(parent),
                                    WM_APP_OVERFLOW_SELECT,
                                    WPARAM(idx),
                                    windows::Win32::Foundation::LPARAM(0),
                                );
                                return LRESULT(0);
                            }
                            let _ = InvalidateRect(Some(hwnd), None, false);
                            return LRESULT(0);
                        }
                        FanOutcome::CommitVariant {
                            scene_id,
                            variant_id,
                        } => {
                            let _ = ReleaseCapture();
                            popup.pressed = None;
                            if let Some((idx, scene)) = popup
                                .scenes
                                .iter()
                                .enumerate()
                                .find(|(_, s)| s.id == scene_id)
                            {
                                let v_param = scene
                                    .variants
                                    .iter()
                                    .position(|v| v.id == variant_id)
                                    .map_or(0, |vi| (vi + 1) as isize);
                                let parent = popup.parent_hwnd;
                                popup.hide();
                                let _ = PostMessageW(
                                    Some(parent),
                                    WM_APP_OVERFLOW_SELECT,
                                    WPARAM(idx),
                                    windows::Win32::Foundation::LPARAM(v_param),
                                );
                                return LRESULT(0);
                            }
                            let _ = InvalidateRect(Some(hwnd), None, false);
                            return LRESULT(0);
                        }
                        FanOutcome::Cancelled => {
                            let _ = ReleaseCapture();
                            popup.pressed = None;
                            let _ = InvalidateRect(Some(hwnd), None, false);
                            return LRESULT(0);
                        }
                        FanOutcome::None | FanOutcome::Opened | FanOutcome::Updated => {
                            return LRESULT(0);
                        }
                    }
                }
                let pressed = popup.pressed.take();
                if let Some(idx) = popup.hit_test(lparam).filter(|hit| Some(*hit) == pressed) {
                    let parent = popup.parent_hwnd;
                    popup.hide();
                    let _ = PostMessageW(
                        Some(parent),
                        WM_APP_OVERFLOW_SELECT,
                        WPARAM(idx),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                    return LRESULT(0);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_OVERFLOW_FAN_HOLD {
                    let _ = KillTimer(Some(hwnd), TIMER_OVERFLOW_FAN_HOLD);
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok() {
                        popup.apply_fan_update(|fan| fan.on_hold_timer(pt.x, pt.y));
                    }
                    return LRESULT(0);
                }
                if wparam.0 == TIMER_OVERFLOW_MOUSE_CHECK
                    && popup.visible
                    && !popup.variant_fan.is_active()
                    && GetCapture() != hwnd
                {
                    let mut pt = POINT::default();
                    let mut win_rc = RECT::default();
                    if GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut win_rc).is_ok() {
                        let margin = dip_to_px(28, popup.dpi);
                        let inside = pt.x >= win_rc.left - margin
                            && pt.x <= win_rc.right + margin
                            && pt.y >= win_rc.top - margin
                            && pt.y <= win_rc.bottom + margin;
                        if !inside {
                            popup.hide();
                        }
                    }
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let x = lparam.0 as i16 as i32;
                let y = (lparam.0 >> 16) as i16 as i32;
                let mut bounds = RECT::default();
                if popup.visible
                    && popup.max_scroll() > 0
                    && GetWindowRect(hwnd, &mut bounds).is_ok()
                    && (bounds.left..bounds.right).contains(&x)
                    && (bounds.top..bounds.bottom).contains(&y)
                {
                    let steps = popup.wheel.steps((wparam.0 >> 16) as i16);
                    popup.scroll_to(popup.scroll.saturating_add(steps * popup.row_height()));
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
            WM_VSCROLL => {
                if !popup.visible {
                    return LRESULT(0);
                }
                let page = popup.viewport().height().max(1);
                let next = match SCROLLBAR_COMMAND((wparam.0 & 0xffff) as i32) {
                    SB_LINEUP => popup.scroll - popup.row_height(),
                    SB_LINEDOWN => popup.scroll.saturating_add(popup.row_height()),
                    SB_PAGEUP => popup.scroll - page,
                    SB_PAGEDOWN => popup.scroll.saturating_add(page),
                    SB_TOP => 0,
                    SB_BOTTOM => popup.max_scroll(),
                    SB_THUMBTRACK | SB_THUMBPOSITION => {
                        let mut info = SCROLLINFO {
                            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                            fMask: SIF_TRACKPOS,
                            ..Default::default()
                        };
                        if GetScrollInfo(hwnd, SB_VERT, &mut info).is_err() {
                            return LRESULT(0);
                        }
                        info.nTrackPos
                    }
                    _ => return LRESULT(0),
                };
                popup.scroll_to(next);
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                if !popup.visible {
                    return LRESULT(0);
                }
                let w = popup.window_width;
                let h = popup.height;
                let Some(frame) = LayeredFrame::new(w, h, colors::BG_ARGB) else {
                    return LRESULT(0);
                };
                let mem_dc = frame.dc;
                let font_obj = if !popup.font.0.is_null() {
                    HGDIOBJ(popup.font.0)
                } else {
                    GetStockObject(DEFAULT_GUI_FONT)
                };
                let old_font = SelectObject(mem_dc, font_obj);

                let _ = SetBkMode(mem_dc, TRANSPARENT);

                let viewport = popup.viewport();
                let rows = popup.visible_rows();
                let row_h = popup.row_height();
                let scale = popup.dpi as f32 / 96.0;
                let outer_r = (OVERFLOW_CORNER_RADIUS_DIP as f32 * scale).max(6.0);
                let row_r = (7.0 * scale).max(4.5);
                let stroke = (1.0 * scale).max(1.0);
                let inset = stroke / 2.0;

                // First pass (GDI+): obsidian gradient shell, top-lit rim, rounded row fills,
                // antialiased scene icons, variant dots, and vector checkmark
                let mut graphics: *mut GpGraphics = std::ptr::null_mut();
                if GdipCreateFromHDC(mem_dc, &mut graphics) == GpOk && !graphics.is_null() {
                    let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
                    let _ = GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);

                    fill_rounded_gradient(
                        graphics,
                        windows::Win32::Graphics::GdiPlus::RectF {
                            X: 0.0,
                            Y: 0.0,
                            Width: w as f32,
                            Height: h as f32,
                        },
                        outer_r,
                        colors::SURFACE_TOP_ARGB,
                        colors::SURFACE_BOTTOM_ARGB,
                    );
                    draw_rounded_rect_gradient_border(
                        graphics,
                        inset,
                        inset,
                        (w as f32 - stroke).max(1.0),
                        (h as f32 - stroke).max(1.0),
                        (outer_r - inset).max(1.0),
                        colors::RIM_TOP_ARGB,
                        colors::RIM_BOTTOM_ARGB,
                        stroke,
                    );

                    let _ = GdipSetClipRectI(
                        graphics,
                        viewport.left,
                        viewport.top,
                        viewport.width(),
                        viewport.height(),
                        CombineModeReplace,
                    );
                    for idx in rows.clone() {
                        let scene = &popup.scenes[idx];
                        let row = popup.row_view_rect(idx);
                        let top = row.top;
                        let row_left = row.left;
                        let row_right = row.right;
                        let row_w = (row_right - row_left).max(1) as f32;
                        let row_hf = (row_h - dip_to_px(2, popup.dpi)).max(1) as f32;
                        let row_y = (top + dip_to_px(1, popup.dpi)) as f32;
                        let bx = row_left as f32 + inset;
                        let by = row_y + inset;
                        let bw = (row_w - stroke).max(1.0);
                        let bh = (row_hf - stroke).max(1.0);
                        let inner_r = (row_r - inset).max(1.0);

                        let is_active =
                            popup.active_scene_id.as_deref() == Some(scene.id.as_str());
                        let is_hovered = popup.hovered_idx == Some(idx);
                        let is_pressed = popup.pressed == Some(idx);

                        if is_active {
                            let (fill_top, fill_bottom) = if is_pressed {
                                (
                                    colors::BTN_ACTIVE_PRESSED_TOP_ARGB,
                                    colors::BTN_ACTIVE_PRESSED_BOTTOM_ARGB,
                                )
                            } else {
                                (colors::BTN_ACTIVE_TOP_ARGB, colors::BTN_ACTIVE_BOTTOM_ARGB)
                            };
                            fill_rounded_gradient(
                                graphics,
                                windows::Win32::Graphics::GdiPlus::RectF {
                                    X: row_left as f32,
                                    Y: row_y,
                                    Width: row_w,
                                    Height: row_hf,
                                },
                                row_r,
                                fill_top,
                                fill_bottom,
                            );
                            draw_rounded_rect_gradient_border(
                                graphics,
                                bx,
                                by,
                                bw,
                                bh,
                                inner_r,
                                colors::BTN_ACTIVE_RIM_TOP_ARGB,
                                colors::BTN_ACTIVE_RIM_BOTTOM_ARGB,
                                stroke,
                            );
                        } else if is_pressed {
                            fill_rounded_rect_gdiplus(
                                graphics,
                                row_left as f32,
                                row_y,
                                row_w,
                                row_hf,
                                row_r,
                                colors::BTN_PRESSED_ARGB,
                            );
                            draw_rounded_rect_border_gdiplus(
                                graphics,
                                bx,
                                by,
                                bw,
                                bh,
                                inner_r,
                                colors::BTN_PRESSED_BORDER_ARGB,
                                stroke,
                            );
                        } else if is_hovered {
                            fill_rounded_rect_gdiplus(
                                graphics,
                                row_left as f32,
                                row_y,
                                row_w,
                                row_hf,
                                row_r,
                                colors::BTN_HOVER_ARGB,
                            );
                            draw_rounded_rect_border_gdiplus(
                                graphics,
                                bx,
                                by,
                                bw,
                                bh,
                                inner_r,
                                colors::BTN_HOVER_BORDER_ARGB,
                                stroke,
                            );
                        }

                        let icon_box = RectData {
                            left: row_left + dip_to_px(7, popup.dpi),
                            top,
                            right: row_left + dip_to_px(29, popup.dpi),
                            bottom: top + row_h,
                        };
                        draw_scene_icon(
                            graphics,
                            &mut popup.theme,
                            &icon_box,
                            &scene.icon,
                            &scene.name,
                            is_active,
                            popup.dpi,
                            popup.app_icons.for_scene(scene),
                        );

                        let row_cy = top as f32 + row_h as f32 / 2.0;
                        if scene.variants.len() > 1 {
                            let badge_color = if is_active {
                                0xD8B4D4FF
                            } else {
                                0xA88E99AD
                            };
                            let right_cx = row_right as f32
                                - if is_active { 24.0 * scale } else { 10.5 * scale };
                            draw_variant_dots_at(graphics, right_cx, row_cy, badge_color, popup.dpi);
                        }
                        if is_active {
                            draw_checkmark_gdiplus(
                                graphics,
                                row_right as f32 - 12.5 * scale,
                                row_cy,
                                4.1 * scale,
                                (1.65 * scale).max(1.3),
                                0xFF93C5FD,
                            );
                        }
                    }

                    let _ = GdipDeleteGraphics(graphics);
                }

                // Second pass (GDI ClearType): scene labels
                let saved_dc = SaveDC(mem_dc);
                if saved_dc != 0 {
                    let _ = IntersectClipRect(
                        mem_dc, viewport.left, viewport.top, viewport.right, viewport.bottom,
                    );
                }
                for idx in rows {
                    let scene = &popup.scenes[idx];
                    let top = popup.row_view_rect(idx).top;
                    let is_active = popup.active_scene_id.as_deref() == Some(scene.id.as_str());
                    let has_variants = scene.variants.len() > 1;
                    let text_rgb = if is_active {
                        COLORREF(0x00FF_FFFF)
                    } else {
                        COLORREF(0x00F6_EEE7) // rgb(231, 238, 246) in BGR
                    };
                    let _ = SetTextColor(mem_dc, text_rgb);

                    let right_pad = if is_active && has_variants {
                        dip_to_px(34, popup.dpi)
                    } else if is_active {
                        dip_to_px(24, popup.dpi)
                    } else if has_variants {
                        dip_to_px(21, popup.dpi)
                    } else {
                        dip_to_px(10, popup.dpi)
                    };
                    let content_right = viewport.right;
                    let mut text_rc = RECT {
                        left: viewport.left + dip_to_px(34, popup.dpi),
                        top,
                        right: content_right - right_pad,
                        bottom: top + row_h,
                    };
                    let mut wide: Vec<u16> = scene.name.encode_utf16().collect();
                    let _ = DrawTextW(
                        mem_dc,
                        &mut wide,
                        &mut text_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                }

                if saved_dc != 0 {
                    let _ = RestoreDC(mem_dc, saved_dc);
                }
                let _ = SelectObject(mem_dc, old_font);
                if popup.width < popup.window_width {
                    DefWindowProcW(
                        hwnd,
                        WM_PRINT,
                        WPARAM(mem_dc.0 as usize),
                        LPARAM(PRF_NONCLIENT as isize),
                    );
                }
                let _ = frame.present(
                    hwnd,
                    dip_to_px(OVERFLOW_CORNER_RADIUS_DIP, popup.dpi),
                    255,
                );
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    });

    res.unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

#[cfg(all(test, windows))]
#[path = "overflow_tests.rs"]
mod tests;
