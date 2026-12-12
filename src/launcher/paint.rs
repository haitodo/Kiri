//! Double-buffered GDI rendering and high-quality GDI+ antialiased icons (`paint.rs`).
//!
//! Per Section 2.1 & 7.3 of spec.md:
//! - Reuses cached `HBRUSH` objects via `GdiThemeCache` and releases them in `Drop`.
//! - Uses off-screen memory DC (`CreateCompatibleDC` + `CreateCompatibleBitmap`) to eliminate flicker.
//! - Uses GDI+ with `SmoothingModeAntiAlias` and `InterpolationModeHighQualityBicubic`
//!   to draw crisp, antialiased DPI-scaled vector icons (`"chart"`, `"code"`, `"globe"`),
//!   overflow dots (`"⋯"`), grip dots (`⠿`), and external icons/images without pixelation or jaggies on high-DPI (2K/4K) monitors.
//! - Clearly distinguishes `Active(scene)` (accent highlight + border) vs `Unknown` (unselected,
//!   with an optional subtle underline dot for `last_known_scene_id`).

use crate::config::{Orientation, RectData, Scene};
#[cfg(windows)]
use crate::launcher::app_icons::{AppIconCache, AppIconSource, LauncherIcons};
use crate::launcher::input::{HitTarget, LauncherLayout};
use crate::platform::monitors::dip_to_px;
use crate::scenes::manager::SceneState;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) const DOCK_CORNER_RADIUS_DIP: i32 = 12;

/// Built-in vector icon presets `(id, japanese_label)`.
pub const BUILTIN_ICONS: &[(&str, &str)] = &[
    ("chart", "チャート / トレード"),
    ("code", "コード / 開発"),
    ("globe", "ブラウザ / Web"),
    ("terminal", "ターミナル / CLI"),
    ("folder", "フォルダ / 資料"),
    ("mail", "メール"),
    ("chat", "チャット / 通話"),
    ("star", "お気に入り / 汎用"),
];

pub fn is_builtin_icon(icon_name: &str) -> bool {
    BUILTIN_ICONS.iter().any(|(id, _)| *id == icon_name)
}

pub mod colors {
    pub const BG_ARGB: u32 = 0xFF171A21;
    pub const SURFACE_TOP_ARGB: u32 = 0xFF212530;
    pub const SURFACE_BOTTOM_ARGB: u32 = 0xFF14171F;
    pub const RIM_TOP_ARGB: u32 = 0x38FFFFFF;
    pub const RIM_BOTTOM_ARGB: u32 = 0x10FFFFFF;
    pub const BORDER_ARGB: u32 = 0xFF343944;
    pub const BTN_HOVER_ARGB: u32 = 0x13FFFFFF;
    pub const BTN_HOVER_BORDER_ARGB: u32 = 0x1EFFFFFF;
    pub const BTN_PRESSED_ARGB: u32 = 0x0BFFFFFF;
    pub const BTN_PRESSED_BORDER_ARGB: u32 = 0x14FFFFFF;
    pub const BTN_ACTIVE_TOP_ARGB: u32 = 0xFF2B4B7C;
    pub const BTN_ACTIVE_BOTTOM_ARGB: u32 = 0xFF1B3359;
    pub const BTN_ACTIVE_PRESSED_TOP_ARGB: u32 = 0xFF233E68;
    pub const BTN_ACTIVE_PRESSED_BOTTOM_ARGB: u32 = 0xFF162A4A;
    pub const BTN_ACTIVE_RIM_TOP_ARGB: u32 = 0xCC85C1FF;
    pub const BTN_ACTIVE_RIM_BOTTOM_ARGB: u32 = 0x6E4B8EE8;
    pub const BTN_ACTIVE_ARGB: u32 = 0xFF234272;
    pub const BTN_ACTIVE_PRESSED_ARGB: u32 = 0xFF1A345C;
    pub const BTN_ACTIVE_BORDER_ARGB: u32 = 0xA860A5FA;
    pub const SUBTLE_HINT_ARGB: u32 = 0xCC7CA4D8;
    pub const TEXT_PRIMARY_ARGB: u32 = 0xFFEDF2FA;
    pub const TEXT_MUTED_ARGB: u32 = 0xFF8E99AD;
}

#[cfg(windows)]
use windows::Win32::Foundation::COLORREF;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, HBRUSH, HDC, HGDIOBJ,
};
#[cfg(windows)]
use windows::Win32::Graphics::GdiPlus::{
    DashCapRound, FillModeAlternate, GdipAddPathArc, GdipAddPathLine, GdipClosePathFigure,
    GdipCreateBitmapFromHICON, GdipCreateFromHDC, GdipCreateLineBrushFromRect, GdipCreatePath,
    GdipCreatePen1, GdipCreatePen2, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics,
    GdipDeletePath, GdipDeletePen, GdipDisposeImage, GdipDrawEllipse, GdipDrawImageRect,
    GdipDrawLine, GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipLoadImageFromFile,
    GdipSetInterpolationMode, GdipSetPenLineCap197819, GdipSetPenLineJoin, GdipSetSmoothingMode,
    GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBitmap, GpBrush, GpGraphics, GpImage,
    GpLineGradient, GpPath, GpPen, GpSolidFill, InterpolationModeHighQualityBicubic, LineCapRound,
    LineJoinRound, LinearGradientModeVertical, Ok as GpOk, RectF, SmoothingModeAntiAlias,
    UnitPixel, WrapModeTileFlipXY,
};

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, LoadImageW, HICON, IMAGE_ICON, LR_DEFAULTCOLOR,
    LR_LOADFROMFILE,
};

/// Resource ID of the embedded application icon (`RT_GROUP_ICON`) linked via `build.rs`.
pub const KIRI_APP_ICON_RESOURCE_ID: u16 = 1;

#[cfg(windows)]
const KIRI_ICON_ICO: &[u8] = include_bytes!("../../logo/icon.ico");

#[cfg(windows)]
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

#[cfg(windows)]
struct GdiplusToken(usize);

#[cfg(windows)]
impl Drop for GdiplusToken {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                GdiplusShutdown(self.0);
            }
        }
    }
}

/// RAII wrapper for GDI+ library lifecycle.
#[cfg(windows)]
#[derive(Clone)]
pub struct GdiplusContext {
    _token: Arc<GdiplusToken>,
}

#[cfg(windows)]
impl GdiplusContext {
    pub fn init() -> Self {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: false.into(),
            SuppressExternalCodecs: false.into(),
        };
        let mut token = 0usize;
        unsafe {
            let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
        }
        Self {
            _token: Arc::new(GdiplusToken(token)),
        }
    }
}

/// Cached GDI brushes and GDI+ resources so we never leak objects per `WM_PAINT` (Section 7.3).
#[cfg(windows)]
pub struct GdiThemeCache {
    pub(super) app_icons: AppIconCache,
    pub gdiplus: GdiplusContext,
    pub border_brush: HBRUSH,
    pub btn_hover_brush: HBRUSH,
    pub btn_active_brush: HBRUSH,
    pub btn_active_border_brush: HBRUSH,
    pub subtle_hint_brush: HBRUSH,
    pub cached_dpi: u32,
    pub image_cache: HashMap<String, Option<*mut GpImage>>,
}

#[cfg(windows)]
impl GdiThemeCache {
    pub fn new(dpi: u32) -> Self {
        Self::with_context(dpi, GdiplusContext::init())
    }

    pub fn with_context(dpi: u32, gdiplus: GdiplusContext) -> Self {
        unsafe {
            Self {
                app_icons: AppIconCache::default(),
                gdiplus,
                border_brush: CreateSolidBrush(rgb(52, 57, 68)),
                btn_hover_brush: CreateSolidBrush(rgb(42, 46, 56)),
                btn_active_brush: CreateSolidBrush(rgb(33, 76, 138)),
                btn_active_border_brush: CreateSolidBrush(rgb(76, 148, 246)),
                subtle_hint_brush: CreateSolidBrush(rgb(90, 115, 155)),
                cached_dpi: dpi,
                image_cache: HashMap::new(),
            }
        }
    }

    pub fn ensure_dpi(&mut self, dpi: u32) {
        if self.cached_dpi != dpi {
            unsafe {
                for (_, img_opt) in self.image_cache.drain() {
                    if let Some(img) = img_opt {
                        let _ = GdipDisposeImage(img);
                    }
                }
            }
            let ctx = self.gdiplus.clone();
            *self = Self::with_context(dpi, ctx);
        }
    }

    /// Load or retrieve a cached GDI+ image for external icons/images (`.ico`, `.png`, etc.).
    /// For `.ico` files, leverages Windows icon loader to pick the nearest DPI resolution frame,
    /// then wraps it into GDI+ for smooth bicubic scaling.
    pub fn get_or_load_image(&mut self, icon_source: &str, dpi: u32) -> Option<*mut GpImage> {
        // Built-in vector icons never touch the filesystem
        if icon_source.is_empty() || is_builtin_icon(icon_source) {
            return None;
        }
        if let Some(&cached) = self.image_cache.get(icon_source) {
            return cached;
        }
        if self.app_icons.cache_only {
            return None;
        }

        let path = std::path::Path::new(icon_source);
        let loaded = if path.exists() {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let target_size = dip_to_px(18, dpi);

            let mut gp_image: Option<*mut GpImage> = None;
            unsafe {
                // 1. Try loading via LoadImageW (ideal for .ico to pick the right resolution icon entry)
                if let Ok(hicon) = LoadImageW(
                    None,
                    windows::core::PCWSTR(wide.as_ptr()),
                    IMAGE_ICON,
                    target_size,
                    target_size,
                    LR_LOADFROMFILE,
                ) {
                    if !hicon.0.is_null() {
                        let mut bitmap: *mut GpBitmap = std::ptr::null_mut();
                        if GdipCreateBitmapFromHICON(HICON(hicon.0), &mut bitmap) == GpOk
                            && !bitmap.is_null()
                        {
                            gp_image = Some(bitmap as *mut GpImage);
                        }
                        let _ = DestroyIcon(HICON(hicon.0));
                    }
                }

                // 2. If LoadImageW didn't load (e.g. .png / .jpg), load directly via GDI+
                if gp_image.is_none() {
                    let mut img: *mut GpImage = std::ptr::null_mut();
                    if GdipLoadImageFromFile(windows::core::PCWSTR(wide.as_ptr()), &mut img) == GpOk
                        && !img.is_null()
                    {
                        gp_image = Some(img);
                    }
                }
            }
            gp_image
        } else {
            None
        };

        self.image_cache.insert(icon_source.to_string(), loaded);
        loaded
    }
}

#[cfg(windows)]
impl Drop for GdiThemeCache {
    fn drop(&mut self) {
        unsafe {
            for (_, img_opt) in self.image_cache.drain() {
                if let Some(img) = img_opt {
                    let _ = GdipDisposeImage(img);
                }
            }
            let _ = DeleteObject(HGDIOBJ(self.border_brush.0));
            let _ = DeleteObject(HGDIOBJ(self.btn_hover_brush.0));
            let _ = DeleteObject(HGDIOBJ(self.btn_active_brush.0));
            let _ = DeleteObject(HGDIOBJ(self.btn_active_border_brush.0));
            let _ = DeleteObject(HGDIOBJ(self.subtle_hint_brush.0));
        }
    }
}

pub struct PaintState<'a> {
    pub layout: &'a LauncherLayout,
    #[cfg(windows)]
    pub(super) app_icons: &'a LauncherIcons,
    pub scene_state: &'a SceneState,
    pub last_known_scene_id: Option<&'a str>,
    pub active_in_overflow: bool,
    pub hovered: &'a HitTarget,
    pub pressed: &'a HitTarget,
}

#[cfg(windows)]
unsafe fn create_rounded_rect_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
) -> Option<*mut GpPath> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut path: *mut GpPath = std::ptr::null_mut();
    if GdipCreatePath(FillModeAlternate, &mut path) != GpOk || path.is_null() {
        return None;
    }
    let r = radius.clamp(0.5, (w.min(h)) / 2.0);
    let d = r * 2.0;
    let _ = GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    let _ = GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    let _ = GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    let _ = GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    let _ = GdipClosePathFigure(path);
    Some(path)
}

#[cfg(windows)]
pub unsafe fn fill_rounded_rect_gdiplus(
    graphics: *mut GpGraphics,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    argb: u32,
) {
    let Some(path) = create_rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(argb, &mut brush) == GpOk && !brush.is_null() {
        let _ = GdipFillPath(graphics, brush as *mut GpBrush, path);
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }
    let _ = GdipDeletePath(path);
}

#[cfg(windows)]
pub(super) unsafe fn fill_rounded_gradient(
    graphics: *mut GpGraphics,
    rect: RectF,
    radius: f32,
    top: u32,
    bottom: u32,
) {
    let Some(path) = create_rounded_rect_path(rect.X, rect.Y, rect.Width, rect.Height, radius)
    else {
        return;
    };
    let mut gradient: *mut GpLineGradient = std::ptr::null_mut();
    let brush = if GdipCreateLineBrushFromRect(
        &rect,
        top,
        bottom,
        LinearGradientModeVertical,
        WrapModeTileFlipXY,
        &mut gradient,
    ) == GpOk
        && !gradient.is_null()
    {
        gradient as *mut GpBrush
    } else {
        let mut solid: *mut GpSolidFill = std::ptr::null_mut();
        let _ = GdipCreateSolidFill(top, &mut solid);
        solid as *mut GpBrush
    };
    if !brush.is_null() {
        let _ = GdipFillPath(graphics, brush, path);
        let _ = GdipDeleteBrush(brush);
    }
    let _ = GdipDeletePath(path);
}

#[cfg(windows)]
pub unsafe fn draw_rounded_rect_border_gdiplus(
    graphics: *mut GpGraphics,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    argb: u32,
    stroke_w: f32,
) {
    let Some(path) = create_rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreatePen1(argb, stroke_w, UnitPixel, &mut pen) == GpOk && !pen.is_null() {
        let _ = GdipSetPenLineJoin(pen, LineJoinRound);
        let _ = GdipDrawPath(graphics, pen, path);
        let _ = GdipDeletePen(pen);
    }
    let _ = GdipDeletePath(path);
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn draw_rounded_rect_gradient_border(
    graphics: *mut GpGraphics,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    top: u32,
    bottom: u32,
    stroke_w: f32,
) {
    let Some(path) = create_rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let grad_rect = RectF {
        X: x - stroke_w,
        Y: y - stroke_w,
        Width: (w + stroke_w * 2.0).max(1.0),
        Height: (h + stroke_w * 2.0).max(1.0),
    };
    let mut gradient: *mut GpLineGradient = std::ptr::null_mut();
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreateLineBrushFromRect(
        &grad_rect,
        top,
        bottom,
        LinearGradientModeVertical,
        WrapModeTileFlipXY,
        &mut gradient,
    ) == GpOk
        && !gradient.is_null()
    {
        let _ = GdipCreatePen2(gradient as *mut GpBrush, stroke_w, UnitPixel, &mut pen);
    }
    if pen.is_null() {
        let _ = GdipCreatePen1(top, stroke_w, UnitPixel, &mut pen);
    }
    if !pen.is_null() {
        let _ = GdipSetPenLineJoin(pen, LineJoinRound);
        let _ = GdipDrawPath(graphics, pen, path);
        let _ = GdipDeletePen(pen);
    }
    if !gradient.is_null() {
        let _ = GdipDeleteBrush(gradient as *mut GpBrush);
    }
    let _ = GdipDeletePath(path);
}

/// Crisp antialiased vector checkmark centered inside `(cx, cy)` with half-size `half`.
#[cfg(windows)]
pub(super) unsafe fn draw_checkmark_gdiplus(
    graphics: *mut GpGraphics,
    cx: f32,
    cy: f32,
    half: f32,
    stroke_w: f32,
    argb: u32,
) {
    let mut path: *mut GpPath = std::ptr::null_mut();
    if GdipCreatePath(FillModeAlternate, &mut path) != GpOk || path.is_null() {
        return;
    }
    let x1 = cx - half * 0.85;
    let y1 = cy + half * 0.05;
    let x2 = cx - half * 0.22;
    let y2 = cy + half * 0.72;
    let x3 = cx + half * 0.92;
    let y3 = cy - half * 0.62;
    let _ = GdipAddPathLine(path, x1, y1, x2, y2);
    let _ = GdipAddPathLine(path, x2, y2, x3, y3);
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreatePen1(argb, stroke_w, UnitPixel, &mut pen) == GpOk && !pen.is_null() {
        let _ = GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
        let _ = GdipSetPenLineJoin(pen, LineJoinRound);
        let _ = GdipDrawPath(graphics, pen, path);
        let _ = GdipDeletePen(pen);
    }
    let _ = GdipDeletePath(path);
}

#[cfg(windows)]
pub unsafe fn paint_launcher(hdc: HDC, theme: &mut GdiThemeCache, state: &PaintState<'_>) {
    let w = state.layout.width_px.max(1);
    let h = state.layout.height_px.max(1);
    let dpi = state.layout.dpi;
    theme.ensure_dpi(dpi);

    let mut graphics: *mut GpGraphics = std::ptr::null_mut();
    if GdipCreateFromHDC(hdc, &mut graphics) == GpOk && !graphics.is_null() {
        let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        let _ = GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);

        let scale = dpi as f32 / 96.0;
        let outer_radius = DOCK_CORNER_RADIUS_DIP as f32 * scale;
        let btn_radius = 9.0 * scale;
        let stroke = scale.max(1.0);

        fill_rounded_gradient(
            graphics,
            RectF {
                X: 0.0,
                Y: 0.0,
                Width: w as f32,
                Height: h as f32,
            },
            outer_radius,
            colors::SURFACE_TOP_ARGB,
            colors::SURFACE_BOTTOM_ARGB,
        );
        // Keep the top-lit rim stroke cleanly inside the rounded silhouette.
        let inset = stroke / 2.0;
        draw_rounded_rect_gradient_border(
            graphics,
            inset,
            inset,
            w as f32 - stroke,
            h as f32 - stroke,
            outer_radius - inset,
            colors::RIM_TOP_ARGB,
            colors::RIM_BOTTOM_ARGB,
            stroke,
        );

        // Scene button backgrounds
        for (idx, slot) in state.layout.scene_buttons.iter().enumerate() {
            let is_active = matches!(state.scene_state, SceneState::Active { scene_id, .. } if scene_id == &slot.scene.id);
            let is_last_hint = matches!(state.scene_state, SceneState::Unknown)
                && state.last_known_scene_id == Some(slot.scene.id.as_str())
                && slot.scene.variants.len() < 2;
            let is_hovered = matches!(
                state.hovered,
                HitTarget::SceneButton { index, .. } if *index == idx
            );
            let is_pressed = matches!(
                state.pressed,
                HitTarget::SceneButton { index, .. } if *index == idx
            );

            draw_button_bg_gdiplus(
                graphics,
                &slot.rect,
                btn_radius,
                is_active,
                is_hovered,
                is_pressed,
                is_last_hint,
                dpi,
            );
        }

        // Overflow button background
        if let Some(ref ov_rect) = state.layout.overflow_button_rect {
            let is_active = state.active_in_overflow;
            let is_hovered = matches!(state.hovered, HitTarget::OverflowButton);
            let is_pressed = matches!(state.pressed, HitTarget::OverflowButton);
            draw_button_bg_gdiplus(
                graphics,
                ov_rect,
                btn_radius,
                is_active,
                is_hovered,
                is_pressed,
                false,
                dpi,
            );
        }

        draw_dock_grip(
            graphics,
            &state.layout.grip_rect,
            state.layout.orientation,
            *state.hovered == HitTarget::Grip || *state.pressed == HitTarget::Grip,
            scale,
        );

        for slot in &state.layout.scene_buttons {
            let is_active = matches!(state.scene_state, SceneState::Active { scene_id, .. } if scene_id == &slot.scene.id);
            let mut icon_rect = slot.rect;
            if slot.scene.variants.len() > 1 {
                icon_rect.bottom -= dip_to_px(6, dpi);
            }
            draw_scene_icon(
                graphics,
                theme,
                &icon_rect,
                &slot.scene.icon,
                &slot.scene.name,
                is_active,
                dpi,
                state.app_icons.for_scene(&slot.scene),
            );
            if slot.scene.variants.len() > 1 {
                draw_dock_variant_marks(
                    graphics,
                    slot.rect,
                    &slot.scene,
                    state.scene_state,
                    state.last_known_scene_id,
                    scale,
                );
            }
        }

        // Overflow dots (`⋯`)
        if let Some(ref ov_rect) = state.layout.overflow_button_rect {
            let is_active = state.active_in_overflow;
            let is_hovered = matches!(state.hovered, HitTarget::OverflowButton);
            draw_overflow_dots_gdiplus(graphics, ov_rect, is_active, is_hovered, dpi);
        }

        let _ = GdipDeleteGraphics(graphics);
    }
}

#[cfg(windows)]
unsafe fn draw_dock_grip(
    graphics: *mut GpGraphics,
    rect: &RectData,
    orientation: Orientation,
    highlighted: bool,
    scale: f32,
) {
    let shift = 1.0 * scale;
    let (cx, cy) = match orientation {
        Orientation::Horizontal => (
            (rect.left + rect.right) as f32 / 2.0 - shift,
            (rect.top + rect.bottom) as f32 / 2.0,
        ),
        Orientation::Vertical => (
            (rect.left + rect.right) as f32 / 2.0,
            (rect.top + rect.bottom) as f32 / 2.0 - shift,
        ),
    };
    let dot_r = 1.05 * scale;
    let spacing = 4.5 * scale;
    let color = if highlighted { 0xB8F1F5F9 } else { 0x52E2E8F0 };
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) == GpOk && !brush.is_null() {
        for short in [-0.5, 0.5] {
            for long in [-1.0, 0.0, 1.0] {
                let (dx, dy) = match orientation {
                    Orientation::Horizontal => (short, long),
                    Orientation::Vertical => (long, short),
                };
                let _ = GdipFillEllipse(
                    graphics,
                    brush as *mut GpBrush,
                    cx + dx * spacing - dot_r,
                    cy + dy * spacing - dot_r,
                    dot_r * 2.0,
                    dot_r * 2.0,
                );
            }
        }
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }

    let thickness = scale.max(1.0);
    let divider_inset = 1.5 * scale;
    let (x, y, w, h) = match orientation {
        Orientation::Horizontal => (
            rect.right as f32 - divider_inset,
            cy - 8.5 * scale,
            thickness,
            17.0 * scale,
        ),
        Orientation::Vertical => (
            cx - 8.5 * scale,
            rect.bottom as f32 - divider_inset,
            17.0 * scale,
            thickness,
        ),
    };
    fill_rounded_rect_gdiplus(graphics, x, y, w, h, thickness / 2.0, 0x1CFFFFFF);
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
unsafe fn draw_button_bg_gdiplus(
    graphics: *mut GpGraphics,
    rect: &RectData,
    radius: f32,
    is_active: bool,
    is_hovered: bool,
    is_pressed: bool,
    is_last_hint: bool,
    dpi: u32,
) {
    let scale = dpi as f32 / 96.0;
    let stroke = (1.0 * scale).max(1.0);
    let inset = stroke / 2.0;
    let x = rect.left as f32 + inset;
    let y = rect.top as f32 + inset;
    let w = (rect.right - rect.left) as f32 - stroke;
    let h = (rect.bottom - rect.top) as f32 - stroke;
    let inner_r = (radius - inset).max(1.0);

    if is_active {
        let (top, bottom) = if is_pressed {
            (
                colors::BTN_ACTIVE_PRESSED_TOP_ARGB,
                colors::BTN_ACTIVE_PRESSED_BOTTOM_ARGB,
            )
        } else {
            (colors::BTN_ACTIVE_TOP_ARGB, colors::BTN_ACTIVE_BOTTOM_ARGB)
        };
        fill_rounded_gradient(
            graphics,
            RectF {
                X: rect.left as f32,
                Y: rect.top as f32,
                Width: (rect.right - rect.left) as f32,
                Height: (rect.bottom - rect.top) as f32,
            },
            radius,
            top,
            bottom,
        );
        draw_rounded_rect_gradient_border(
            graphics,
            x,
            y,
            w,
            h,
            inner_r,
            colors::BTN_ACTIVE_RIM_TOP_ARGB,
            colors::BTN_ACTIVE_RIM_BOTTOM_ARGB,
            stroke,
        );
    } else if is_pressed {
        fill_rounded_rect_gdiplus(
            graphics,
            rect.left as f32,
            rect.top as f32,
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
            radius,
            colors::BTN_PRESSED_ARGB,
        );
        draw_rounded_rect_border_gdiplus(
            graphics,
            x,
            y,
            w,
            h,
            inner_r,
            colors::BTN_PRESSED_BORDER_ARGB,
            stroke,
        );
    } else if is_hovered {
        fill_rounded_rect_gdiplus(
            graphics,
            rect.left as f32,
            rect.top as f32,
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
            radius,
            colors::BTN_HOVER_ARGB,
        );
        draw_rounded_rect_border_gdiplus(
            graphics,
            x,
            y,
            w,
            h,
            inner_r,
            colors::BTN_HOVER_BORDER_ARGB,
            stroke,
        );
    }

    // Sleek centered bottom pill when state is Unknown and this was the previous scene (Section 2.1 & 12)
    if !is_active && is_last_hint {
        let bar_h = 2.5 * scale;
        let hint_w = (9.5 * scale).min(((rect.right - rect.left) as f32 - 8.0 * scale).max(4.0));
        let cx = (rect.left + rect.right) as f32 / 2.0;
        let bar_y = rect.bottom as f32 - 5.0 * scale;
        fill_rounded_rect_gdiplus(
            graphics,
            cx - hint_w / 2.0,
            bar_y,
            hint_w,
            bar_h,
            bar_h / 2.0,
            colors::SUBTLE_HINT_ARGB,
        );
    }
}

#[cfg(windows)]
unsafe fn draw_dock_variant_marks(
    graphics: *mut GpGraphics,
    rect: RectData,
    scene: &Scene,
    scene_state: &SceneState,
    last_known_scene_id: Option<&str>,
    scale: f32,
) {
    let (active, active_variant) = match scene_state {
        SceneState::Active {
            scene_id,
            variant_id,
        } if scene_id == &scene.id => (true, variant_id.as_deref()),
        _ => (false, None),
    };
    let current_variant = active_variant
        .and_then(|id| scene.variants.iter().position(|variant| variant.id == id))
        .or_else(|| {
            let preferred = scene.preferred_variant()?;
            scene
                .variants
                .iter()
                .position(|variant| variant.id == preferred.id)
        })
        .unwrap_or(0);

    let diameter = 2.5 * scale;
    let current_width = 6.0 * scale;
    let gap = 2.0 * scale;
    let available_width = rect.width() as f32 - 5.0 * scale;
    let capacity = 1 + ((available_width - current_width) / (diameter + gap)) as usize;
    let variant_count = scene.variants.len();
    let count = variant_count.min(capacity).min(5);
    // When there are more variants than fit, keep the mark's position proportional.
    let current = (current_variant * (count - 1) + (variant_count - 1) / 2) / (variant_count - 1);
    let width = current_width + (count - 1) as f32 * (diameter + gap);
    let mut x = rect.left as f32 + (rect.width() as f32 - width) / 2.0;
    let y = rect.bottom as f32 - 5.0 * scale;
    let is_last_hint = matches!(scene_state, SceneState::Unknown)
        && last_known_scene_id == Some(scene.id.as_str());
    let current_color = if active {
        0xFF93C5FD
    } else if is_last_hint {
        0xDE7897C0
    } else {
        0xB8E2E8F0
    };
    let other_color = if active { 0x5293C5FD } else { 0x38FFFFFF };
    for index in 0..count {
        let (mark_width, color) = if index == current {
            (current_width, current_color)
        } else {
            (diameter, other_color)
        };
        fill_rounded_rect_gdiplus(graphics, x, y, mark_width, diameter, diameter / 2.0, color);
        x += mark_width + gap;
    }
}

/// Draw a subtle two-dot indicator centered at `(right_cx, cy)`.
#[cfg(windows)]
pub(super) unsafe fn draw_variant_dots_at(
    graphics: *mut GpGraphics,
    right_cx: f32,
    cy: f32,
    color: u32,
    dpi: u32,
) {
    let scale = dpi as f32 / 96.0;
    let r = (1.2 * scale).max(1.0);
    let step = (3.4 * scale).max(2.8);
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) == GpOk && !brush.is_null() {
        for cx in [right_cx - step, right_cx] {
            let _ = GdipFillEllipse(
                graphics,
                brush as *mut GpBrush,
                cx - r,
                cy - r,
                r * 2.0,
                r * 2.0,
            );
        }
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }
}

#[cfg(windows)]
pub(super) unsafe fn draw_scene_icon(
    graphics: *mut GpGraphics,
    theme: &mut GdiThemeCache,
    rect: &RectData,
    icon_name: &str,
    _scene_name: &str,
    is_active: bool,
    dpi: u32,
    app_icon: Option<&AppIconSource>,
) {
    let cx = (rect.left + rect.right) as f32 / 2.0;
    let cy = (rect.top + rect.bottom) as f32 / 2.0;
    let scale = dpi as f32 / 96.0;
    let button_size = rect.width().min(rect.height()) as f32;
    let size = (button_size * 0.66).clamp(1.0, 26.0 * scale);
    let vector_half = (button_size * 0.25).clamp(5.5 * scale, 10.0 * scale);
    let color = if is_active { 0xFFFFFFFF } else { 0xFFCDD4E0 };
    draw_scene_icon_in_square(
        graphics,
        theme,
        RectF {
            X: cx - size / 2.0,
            Y: cy - size / 2.0,
            Width: size,
            Height: size,
        },
        icon_name,
        vector_half,
        color,
        app_icon,
    );
}

#[cfg(windows)]
pub(super) unsafe fn draw_scene_icon_in_square(
    graphics: *mut GpGraphics,
    theme: &mut GdiThemeCache,
    square: RectF,
    icon_name: &str,
    vector_half: f32,
    color: u32,
    app_icon: Option<&AppIconSource>,
) {
    if draw_scene_image(graphics, theme, square, icon_name, app_icon) {
        return;
    }

    draw_builtin_icon_gdiplus(
        graphics,
        square.X + square.Width / 2.0,
        square.Y + square.Height / 2.0,
        vector_half,
        theme.cached_dpi,
        icon_name,
        color,
    );
}

/// Resolving these sources can involve the shell, files or a different process.
#[cfg(windows)]
pub(super) unsafe fn draw_scene_image(
    graphics: *mut GpGraphics,
    theme: &mut GdiThemeCache,
    square: RectF,
    icon_name: &str,
    app_icon: Option<&AppIconSource>,
) -> bool {
    theme.app_icons.draw(graphics, app_icon, square)
        || theme.get_or_load_image(icon_name, theme.cached_dpi).is_some_and(|img| {
            GdipDrawImageRect(graphics, img, square.X, square.Y, square.Width, square.Height) == GpOk
        })
}

/// Shared antialiased built-in vector icon renderer used by Fixed Bar, OverflowPopup, and CursorPopup.
#[cfg(windows)]
pub unsafe fn draw_builtin_icon_gdiplus(
    graphics: *mut GpGraphics,
    cx: f32,
    cy: f32,
    half: f32,
    dpi: u32,
    icon_name: &str,
    color: u32,
) {
    let stroke_w = (1.75 * dpi as f32 / 96.0).clamp(1.4, 2.6);
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreatePen1(color, stroke_w, UnitPixel, &mut pen) != GpOk {
        return;
    }
    let _ = GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
    let _ = GdipSetPenLineJoin(pen, LineJoinRound);

    match icon_name {
        "chart" => {
            // Rising trend line + arrowhead
            let x1 = cx - half;
            let y1 = cy + half * 0.45;
            let x2 = cx - half / 3.0;
            let y2 = cy - half * 0.22;
            let x3 = cx + half / 3.0;
            let y3 = cy + half * 0.22;
            let x4 = cx + half;
            let y4 = cy - half * 0.45;

            let _ = GdipDrawLine(graphics, pen, x1, y1, x2, y2);
            let _ = GdipDrawLine(graphics, pen, x2, y2, x3, y3);
            let _ = GdipDrawLine(graphics, pen, x3, y3, x4, y4);

            let arrow = half * 0.44;
            let _ = GdipDrawLine(graphics, pen, x4 - arrow, y4, x4, y4);
            let _ = GdipDrawLine(graphics, pen, x4, y4, x4, y4 + arrow);
        }
        "code" => {
            // `< / >` brackets
            let w_brk = half * 0.44;
            let h_brk = half * 0.62;
            let slash_ext = half * 0.14;

            let _ = GdipDrawLine(graphics, pen, cx - w_brk, cy - h_brk, cx - half, cy);
            let _ = GdipDrawLine(graphics, pen, cx - half, cy, cx - w_brk, cy + h_brk);

            let _ = GdipDrawLine(graphics, pen, cx + w_brk, cy - h_brk, cx + half, cy);
            let _ = GdipDrawLine(graphics, pen, cx + half, cy, cx + w_brk, cy + h_brk);

            let slash_x = half * 0.22;
            let _ = GdipDrawLine(
                graphics,
                pen,
                cx + slash_x,
                cy - h_brk - slash_ext,
                cx - slash_x,
                cy + h_brk + slash_ext,
            );
        }
        "globe" => {
            let _ = GdipDrawEllipse(graphics, pen, cx - half, cy - half, half * 2.0, half * 2.0);
            let _ = GdipDrawLine(graphics, pen, cx - half, cy, cx + half, cy);
            let v_half = half * 0.45;
            let _ = GdipDrawEllipse(
                graphics,
                pen,
                cx - v_half,
                cy - half,
                v_half * 2.0,
                half * 2.0,
            );
        }
        "terminal" => {
            // Soft-rounded prompt frame with `>_`
            let bw = half * 1.92;
            let bh = half * 1.56;
            let left = cx - bw / 2.0;
            let top = cy - bh / 2.0;
            if let Some(frame) = create_rounded_rect_path(left, top, bw, bh, half * 0.28) {
                let _ = GdipDrawPath(graphics, pen, frame);
                let _ = GdipDeletePath(frame);
            }
            let px = cx - half * 0.50;
            let py = cy;
            let _ = GdipDrawLine(graphics, pen, px, py - half * 0.26, px + half * 0.32, py);
            let _ = GdipDrawLine(graphics, pen, px + half * 0.32, py, px, py + half * 0.26);
            let _ = GdipDrawLine(
                graphics,
                pen,
                cx + half * 0.08,
                cy + half * 0.26,
                cx + half * 0.52,
                cy + half * 0.26,
            );
        }
        "folder" => {
            let left = cx - half;
            let right = cx + half;
            let top = cy - half * 0.68;
            let bottom = cy + half * 0.72;
            let tab_mid = cx - half * 0.22;
            let notch_y = top + half * 0.32;
            let mut path: *mut GpPath = std::ptr::null_mut();
            if GdipCreatePath(FillModeAlternate, &mut path) == GpOk && !path.is_null() {
                let _ = GdipAddPathLine(path, left, top, tab_mid, top);
                let _ = GdipAddPathLine(path, tab_mid, top, tab_mid + half * 0.22, notch_y);
                let _ = GdipAddPathLine(path, tab_mid + half * 0.22, notch_y, right, notch_y);
                let _ = GdipAddPathLine(path, right, notch_y, right, bottom);
                let _ = GdipAddPathLine(path, right, bottom, left, bottom);
                let _ = GdipClosePathFigure(path);
                let _ = GdipDrawPath(graphics, pen, path);
                let _ = GdipDeletePath(path);
            }
        }
        "mail" => {
            let bw = half * 1.94;
            let bh = half * 1.42;
            let left = cx - bw / 2.0;
            let top = cy - bh / 2.0;
            if let Some(env) = create_rounded_rect_path(left, top, bw, bh, half * 0.26) {
                let _ = GdipDrawPath(graphics, pen, env);
                let _ = GdipDeletePath(env);
            }
            let inset = half * 0.14;
            let _ = GdipDrawLine(graphics, pen, left + inset, top + inset, cx, cy + half * 0.12);
            let _ = GdipDrawLine(
                graphics,
                pen,
                left + bw - inset,
                top + inset,
                cx,
                cy + half * 0.12,
            );
        }
        "chat" => {
            let left = cx - half;
            let top = cy - half * 0.76;
            let bw = half * 2.0;
            let bh = half * 1.32;
            let r = half * 0.28;
            let d = r * 2.0;
            let mut path: *mut GpPath = std::ptr::null_mut();
            if GdipCreatePath(FillModeAlternate, &mut path) == GpOk && !path.is_null() {
                let _ = GdipAddPathArc(path, left, top, d, d, 180.0, 90.0);
                let _ = GdipAddPathArc(path, left + bw - d, top, d, d, 270.0, 90.0);
                let _ = GdipAddPathArc(path, left + bw - d, top + bh - d, d, d, 0.0, 90.0);
                let _ = GdipAddPathLine(
                    path,
                    left + bw - r,
                    top + bh,
                    cx - half * 0.06,
                    top + bh,
                );
                let _ = GdipAddPathLine(
                    path,
                    cx - half * 0.06,
                    top + bh,
                    cx - half * 0.56,
                    cy + half * 0.88,
                );
                let _ = GdipAddPathLine(
                    path,
                    cx - half * 0.56,
                    cy + half * 0.88,
                    cx - half * 0.46,
                    top + bh,
                );
                let _ = GdipAddPathArc(path, left, top + bh - d, d, d, 90.0, 90.0);
                let _ = GdipClosePathFigure(path);
                let _ = GdipDrawPath(graphics, pen, path);
                let _ = GdipDeletePath(path);
            }
        }
        "star" => {
            let r_outer = half;
            let r_inner = half * 0.42;
            let mut pts = [(0.0f32, 0.0f32); 10];
            for (i, pt) in pts.iter_mut().enumerate() {
                let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                let r = if i % 2 == 0 { r_outer } else { r_inner };
                *pt = (cx + r * angle.cos(), cy + r * angle.sin());
            }
            let mut path: *mut GpPath = std::ptr::null_mut();
            if GdipCreatePath(FillModeAlternate, &mut path) == GpOk && !path.is_null() {
                for i in 0..10 {
                    let (x1, y1) = pts[i];
                    let (x2, y2) = pts[(i + 1) % 10];
                    let _ = GdipAddPathLine(path, x1, y1, x2, y2);
                }
                let _ = GdipClosePathFigure(path);
                let _ = GdipDrawPath(graphics, pen, path);
                let _ = GdipDeletePath(path);
            }
        }
        _ => {
            // Fallback outline circle
            let _ = GdipDrawEllipse(graphics, pen, cx - half, cy - half, half * 2.0, half * 2.0);
        }
    }

    let _ = GdipDeletePen(pen);
}

#[cfg(windows)]
fn parse_ico_entries(ico: &[u8]) -> impl Iterator<Item = (i32, i32, &'static [u8])> + '_ {
    let count = if ico.len() >= 6
        && u16::from_le_bytes([ico[0], ico[1]]) == 0
        && u16::from_le_bytes([ico[2], ico[3]]) == 1
    {
        u16::from_le_bytes([ico[4], ico[5]]) as usize
    } else {
        0
    };
    let dir_len = 6 + count * 16;
    let valid_count = if ico.len() >= dir_len { count } else { 0 };
    (0..valid_count).filter_map(move |idx| {
        let entry = &ico[6 + idx * 16..6 + (idx + 1) * 16];
        let w = if entry[0] == 0 { 256 } else { entry[0] as i32 };
        let h = if entry[1] == 0 { 256 } else { entry[1] as i32 };
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let end = offset.checked_add(bytes_in_res)?;
        let payload = KIRI_ICON_ICO.get(offset..end)?;
        Some((w, h, payload))
    })
}

#[cfg(windows)]
fn select_ico_payload(ico: &[u8], target_px: i32) -> Option<&'static [u8]> {
    let mut best_ge: Option<(i32, &'static [u8])> = None;
    let mut best_lt: Option<(i32, &'static [u8])> = None;
    for (w, _h, payload) in parse_ico_entries(ico) {
        if w == target_px {
            return Some(payload);
        }
        if w > target_px {
            if best_ge.is_none_or(|(bw, _)| w < bw) {
                best_ge = Some((w, payload));
            }
        } else if best_lt.is_none_or(|(bw, _)| w > bw) {
            best_lt = Some((w, payload));
        }
    }
    best_ge.or(best_lt).map(|(_, payload)| payload)
}

#[cfg(windows)]
fn create_hicon_from_ico_bytes(ico: &[u8], size_px: i32) -> Option<HICON> {
    let payload = select_ico_payload(ico, size_px)?;
    unsafe {
        let hicon = CreateIconFromResourceEx(
            payload,
            true,
            0x0003_0000,
            size_px,
            size_px,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        (!hicon.0.is_null()).then_some(hicon)
    }
}

/// Returns Kiri's embedded PNG brand icon bytes (used by the Settings UI sidebar).
#[cfg(windows)]
pub fn kiri_brand_png_bytes() -> &'static [u8] {
    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut best: Option<(i32, &'static [u8])> = None;
    for (w, _h, payload) in parse_ico_entries(KIRI_ICON_ICO) {
        if payload.starts_with(PNG_MAGIC) {
            if w == 128 {
                return payload;
            }
            if best.is_none_or(|(bw, _)| w > bw) {
                best = Some((w, payload));
            }
        }
    }
    best.map(|(_, payload)| payload).unwrap_or(&[])
}

/// Loads Kiri's application icon (`HICON`) at the requested pixel size from the bundled icon asset.
/// Caller owns the returned `HICON` and must call `DestroyIcon` when done.
#[cfg(windows)]
pub fn create_kiri_hicon(size_px: i32) -> Option<HICON> {
    let size = size_px.clamp(16, 256);
    unsafe {
        if let Ok(module) = GetModuleHandleW(None) {
            if let Ok(handle) = LoadImageW(
                Some(module.into()),
                PCWSTR(KIRI_APP_ICON_RESOURCE_ID as usize as *const u16),
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            ) {
                if !handle.is_invalid() && !handle.0.is_null() {
                    return Some(HICON(handle.0));
                }
            }
        }
    }
    create_hicon_from_ico_bytes(KIRI_ICON_ICO, size)
}

#[cfg(windows)]
unsafe fn draw_overflow_dots_gdiplus(
    graphics: *mut GpGraphics,
    rect: &RectData,
    is_active: bool,
    is_hovered: bool,
    dpi: u32,
) {
    let cx = (rect.left + rect.right) as f32 / 2.0;
    let cy = (rect.top + rect.bottom) as f32 / 2.0;
    let dot_r = (1.5 * dpi as f32 / 96.0).max(1.2);
    let spacing = (5.8 * dpi as f32 / 96.0).max(4.5);

    let color = if is_active {
        0xFFEBF4FF
    } else if is_hovered {
        0xFFC8D3E4
    } else {
        0xFF7D889C
    };

    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) == GpOk {
        for offset in [-1.0f32, 0.0f32, 1.0f32] {
            let x = cx + offset * spacing;
            let _ = GdipFillEllipse(
                graphics,
                brush as *mut GpBrush,
                x - dot_r,
                cy - dot_r,
                dot_r * 2.0,
                dot_r * 2.0,
            );
        }
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }
}

#[cfg(windows)]
pub(super) unsafe fn fill_circle(
    graphics: *mut GpGraphics,
    cx: f32,
    cy: f32,
    radius: f32,
    argb: u32,
) {
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(argb, &mut brush) == GpOk && !brush.is_null() {
        let _ = GdipFillEllipse(
            graphics,
            brush as *mut GpBrush,
            cx - radius,
            cy - radius,
            radius * 2.0,
            radius * 2.0,
        );
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;

    #[test]
    fn test_gdiplus_context_and_theme_cache() {
        let mut theme = GdiThemeCache::new(96);
        assert_eq!(theme.cached_dpi, 96);

        // Test ensure_dpi updates without error
        theme.ensure_dpi(120);
        assert_eq!(theme.cached_dpi, 120);
        theme.ensure_dpi(144);
        assert_eq!(theme.cached_dpi, 144);
    }

    #[test]
    fn test_gdiplus_icon_rendering_all_dpis() {
        use windows::Win32::Graphics::Gdi::*;
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let mut theme = GdiThemeCache::new(96);

            for &dpi in &[96u32, 120, 144, 192] {
                theme.ensure_dpi(dpi);
                let w = dip_to_px(32, dpi);
                let h = dip_to_px(32, dpi);
                let bmp = CreateCompatibleBitmap(hdc, w, h);
                let old_bmp = SelectObject(hdc, HGDIOBJ(bmp.0));

                let mut graphics: *mut GpGraphics = std::ptr::null_mut();
                assert_eq!(GdipCreateFromHDC(hdc, &mut graphics), GpOk);
                assert_eq!(GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias), GpOk);

                let rect = RectData {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };

                for (id, _) in BUILTIN_ICONS {
                    draw_scene_icon(graphics, &mut theme, &rect, id, "Test", true, dpi, None);
                    draw_scene_icon(graphics, &mut theme, &rect, id, "Test", false, dpi, None);
                }
                draw_scene_icon(
                    graphics,
                    &mut theme,
                    &rect,
                    "custom_fallback",
                    "Test",
                    false,
                    dpi,
                    None,
                );

                let scale = dpi as f32 / 96.0;
                draw_dock_grip(graphics, &rect, Orientation::Horizontal, false, scale);
                draw_dock_grip(graphics, &rect, Orientation::Vertical, true, scale);
                draw_overflow_dots_gdiplus(graphics, &rect, true, false, dpi);
                draw_overflow_dots_gdiplus(graphics, &rect, false, true, dpi);

                let _ = GdipDeleteGraphics(graphics);
                let _ = SelectObject(hdc, old_bmp);
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }

            let _ = DeleteDC(hdc);

            for size in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
                let hicon = create_kiri_hicon(size).expect("create_kiri_hicon should succeed");
                assert!(!hicon.0.is_null(), "icon size {size} should be non-null");
                let _ = DestroyIcon(hicon);
            }
            let png = kiri_brand_png_bytes();
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }
}


