//! Layered `WS_EX_NOACTIVATE | WS_EX_TRANSPARENT` fan overlay rendered via GDI+ + `UpdateLayeredWindow`.

use super::geometry::{
    FanItemLayout, FanLayout, PILL_DOT_CX_DIP, PILL_DOT_RADIUS_DIP, PILL_ICON_LEFT_DIP,
    PILL_ICON_SIZE_DIP, PILL_TEXT_LEFT_PAD_DIP, PILL_TEXT_RIGHT_PAD_DIP,
};
use super::{bitmap::Bitmap, loader::FanDetails, WindowStatus};
use crate::config::Scene;
use crate::launcher::layered_frame::LayeredFrame;
use crate::launcher::paint::{
    colors, draw_builtin_icon_gdiplus, draw_rounded_rect_gradient_border, fill_circle,
    fill_rounded_gradient, fill_rounded_rect_gdiplus, GdiplusContext,
};
use crate::platform::monitors::dip_to_px;
use std::sync::Once;
use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};
use windows::Win32::Graphics::GdiPlus::{
    DashCapRound, FontStyleBold, FontStyleRegular, GdipCreateFont, GdipCreateFontFamilyFromName,
    GdipCreateFromHDC, GdipCreateLineBrush, GdipCreatePen1, GdipCreatePen2, GdipCreateSolidFill,
    GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeletePen, GdipDeleteStringFormat, GdipDrawBeziers, GdipDrawEllipse,
    GdipDrawString, GdipMeasureString, GdipSetPenLineCap197819, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatFlags, GdipSetStringFormatLineAlign,
    GdipSetStringFormatTrimming, GdipSetTextRenderingHint, GpBrush, GpFont, GpFontFamily,
    GpGraphics, GpLineGradient, GpPen, GpSolidFill, GpStringFormat, LineCapRound, Ok as GpOk,
    PointF, RectF, SmoothingModeAntiAlias, StringAlignmentCenter, StringAlignmentNear,
    StringFormatFlagsNoWrap, StringTrimmingEllipsisCharacter, TextRenderingHintAntiAliasGridFit,
    UnitPixel, WrapModeTileFlipXY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, ShowWindow,
    HWND_TOPMOST, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

struct FontResources {
    dpi: u32,
    family: *mut GpFontFamily,
    label_font: *mut GpFont,
    format_left: *mut GpStringFormat,
    format_measure: *mut GpStringFormat,
}

impl FontResources {
    unsafe fn new(dpi: u32) -> Option<Self> {
        let mut family: *mut GpFontFamily = std::ptr::null_mut();
        if GdipCreateFontFamilyFromName(
            w!("Segoe UI Variable Text"),
            std::ptr::null_mut(),
            &mut family,
        ) != GpOk
            || family.is_null()
        {
            if GdipCreateFontFamilyFromName(w!("Segoe UI"), std::ptr::null_mut(), &mut family)
                != GpOk
                || family.is_null()
            {
                return None;
            }
        }
        let px_size = (12.5 * dpi.max(96) as f32 / 96.0).max(11.0);
        let mut label_font: *mut GpFont = std::ptr::null_mut();
        let _ = GdipCreateFont(family, px_size, FontStyleBold.0, UnitPixel, &mut label_font);
        if label_font.is_null() {
            let _ = GdipCreateFont(
                family,
                px_size,
                FontStyleRegular.0,
                UnitPixel,
                &mut label_font,
            );
        }
        if label_font.is_null() {
            let _ = GdipDeleteFontFamily(family);
            return None;
        }

        let mut format_left: *mut GpStringFormat = std::ptr::null_mut();
        let _ = GdipCreateStringFormat(0, 0, &mut format_left);
        if !format_left.is_null() {
            let _ = GdipSetStringFormatFlags(format_left, StringFormatFlagsNoWrap.0);
            let _ = GdipSetStringFormatAlign(format_left, StringAlignmentNear);
            let _ = GdipSetStringFormatLineAlign(format_left, StringAlignmentCenter);
            let _ = GdipSetStringFormatTrimming(format_left, StringTrimmingEllipsisCharacter);
        }

        let mut format_measure: *mut GpStringFormat = std::ptr::null_mut();
        let _ = GdipCreateStringFormat(0, 0, &mut format_measure);
        if !format_measure.is_null() {
            let _ = GdipSetStringFormatFlags(format_measure, StringFormatFlagsNoWrap.0);
            let _ = GdipSetStringFormatAlign(format_measure, StringAlignmentNear);
            let _ = GdipSetStringFormatLineAlign(format_measure, StringAlignmentCenter);
        }

        Some(Self {
            dpi,
            family,
            label_font,
            format_left,
            format_measure,
        })
    }
}

impl Drop for FontResources {
    fn drop(&mut self) {
        unsafe {
            if !self.format_left.is_null() {
                let _ = GdipDeleteStringFormat(self.format_left);
            }
            if !self.format_measure.is_null() {
                let _ = GdipDeleteStringFormat(self.format_measure);
            }
            let _ = GdipDeleteFont(self.label_font);
            if !self.family.is_null() {
                let _ = GdipDeleteFontFamily(self.family);
            }
        }
    }
}

pub(super) struct FanContent<'a> {
    pub scene: &'a Scene,
    pub preferred_index: Option<usize>,
    pub dpi: u32,
    pub details: Option<&'a FanDetails>,
}

pub struct VariantFanWindow {
    hwnd: HWND,
    fonts: Option<FontResources>,
    visible: bool,
    frame: Option<LayeredFrame>,
    pills: Vec<[Option<Bitmap>; 2]>,
    last_frame: Option<(Option<usize>, bool)>,
    _gdiplus: GdiplusContext,
}

impl VariantFanWindow {
    pub fn create(gdiplus: GdiplusContext) -> Result<Self, String> {
        static REGISTER_ONCE: Once = Once::new();
        let class = w!("KiriVariantFanOverlayClass");

        unsafe {
            let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            REGISTER_ONCE.call_once(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(fan_wndproc),
                    hInstance: hinstance.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            });

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW,
                class,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .map_err(|e| format!("Failed to create variant fan overlay: {e}"))?;

            Ok(Self {
                hwnd,
                fonts: None,
                visible: false,
                frame: None,
                pills: Vec::new(),
                last_frame: None,
                _gdiplus: gdiplus,
            })
        }
    }

    pub fn hide(&mut self) {
        self.frame = None;
        self.pills.clear();
        self.last_frame = None;
        if self.visible {
            self.visible = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn ensure_fonts(&mut self, dpi: u32) {
        let dpi = dpi.max(96);
        if self.fonts.as_ref().is_none_or(|f| f.dpi != dpi) {
            self.fonts = unsafe { FontResources::new(dpi) };
        }
    }

    /// Measure label widths in physical pixels at `dpi` so `FanLayout` sizes pills accurately.
    pub fn measure_label_widths(&mut self, scene: &Scene, dpi: u32) -> Vec<i32> {
        self.ensure_fonts(dpi);
        let fallback_per_char = dip_to_px(10, dpi);
        let Some(ref fonts) = self.fonts else {
            return scene
                .variants
                .iter()
                .map(|v| (v.name.chars().count() as i32) * fallback_per_char)
                .collect();
        };
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            let mut graphics: *mut GpGraphics = std::ptr::null_mut();
            let ok = !mem_dc.is_invalid()
                && GdipCreateFromHDC(mem_dc, &mut graphics) == GpOk
                && !graphics.is_null();
            if ok {
                // Match the rendering hints used in `render` so glyph metrics align accurately.
                let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
                let _ = GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
            }
            let widths = scene
                .variants
                .iter()
                .map(|v| {
                    if !ok {
                        return (v.name.chars().count() as i32) * fallback_per_char;
                    }
                    let wide: Vec<u16> = v.name.encode_utf16().collect();
                    if wide.is_empty() {
                        return dip_to_px(24, dpi);
                    }
                    let layout_rect = RectF {
                        X: 0.0,
                        Y: 0.0,
                        Width: 4096.0,
                        Height: 256.0,
                    };
                    let mut bounds = RectF::default();
                    let status = GdipMeasureString(
                        graphics,
                        windows::core::PCWSTR(wide.as_ptr()),
                        wide.len() as i32,
                        fonts.label_font,
                        &layout_rect,
                        fonts.format_measure,
                        &mut bounds,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                    if status == GpOk {
                        bounds.Width.ceil() as i32
                    } else {
                        (v.name.chars().count() as i32) * fallback_per_char
                    }
                })
                .collect();
            if !graphics.is_null() {
                let _ = GdipDeleteGraphics(graphics);
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            widths
        }
    }

    pub(super) fn render(
        &mut self,
        layout: &FanLayout,
        selected_index: Option<usize>,
        content: &FanContent<'_>,
    ) {
        // Layout and labels are immutable for this gesture. A completed lookup
        // invalidates the placeholder pills once, keeping the current selection.
        let key = (selected_index, content.details.is_some());
        if self.last_frame == Some(key) {
            return;
        }
        if self.last_frame.is_some_and(|(_, ready)| ready != key.1) {
            self.pills.clear();
        }
        self.ensure_fonts(content.dpi);
        let w = layout.bounds.width().max(1);
        let h = layout.bounds.height().max(1);
        unsafe {
            let Some(mut frame) = self.frame.take().or_else(|| LayeredFrame::allocate(w, h)) else {
                return;
            };
            frame.clear_transparent();
            let mut graphics = std::ptr::null_mut();
            if GdipCreateFromHDC(frame.dc, &mut graphics) != GpOk || graphics.is_null() {
                return;
            }
            let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            self.paint_scene_fan(graphics, layout, selected_index, content);
            let _ = GdipDeleteGraphics(graphics);

            let destination = POINT {
                x: layout.bounds.left,
                y: layout.bounds.top,
            };
            if !self.visible {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    destination.x,
                    destination.y,
                    w,
                    h,
                    SWP_NOACTIVATE,
                );
            }
            if frame.present_at(self.hwnd, Some(&destination), 255).is_ok() {
                self.last_frame = Some(key);
                if !self.visible {
                    self.visible = true;
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
            }
            self.frame = Some(frame);
        }
    }

    unsafe fn paint_scene_fan(
        &mut self,
        graphics: *mut GpGraphics,
        layout: &FanLayout,
        selected_index: Option<usize>,
        content: &FanContent<'_>,
    ) {
        let dpi = content.dpi;
        let scale = dpi as f32 / 96.0;
        let origin = PointF {
            X: (layout.origin_x - layout.bounds.left) as f32,
            Y: (layout.origin_y - layout.bounds.top) as f32,
        };
        let dz = layout.deadzone_radius as f32;

        // The ring marks the area the user can return to in order to cancel.
        let (ring_fill, ring_color, center_dot) = if selected_index.is_none() {
            (0x5A141821, 0xB86EAFFA, 0xA893C5FD)
        } else {
            (0x2E141821, 0x5260A5FA, 0x5293C5FD)
        };
        fill_circle(graphics, origin.X, origin.Y, dz, ring_fill);
        draw_circle_outline(graphics, origin.X, origin.Y, dz, ring_color, 1.35 * scale);
        fill_circle(graphics, origin.X, origin.Y, 2.0 * scale, center_dot);
        let tether_end = selected_index
            .and_then(|i| layout.items.get(i))
            .map(|item| draw_selected_tether(graphics, layout, item, origin, scale));

        // Cache each normal/selected pill only when first needed. The curved
        // tether stays behind the translucent pills even in a multi-column list.
        self.pills.resize_with(layout.items.len(), Default::default);
        let pad = dip_to_px(9, dpi);
        for item in &layout.items {
            let selected = selected_index == Some(item.index);
            let cached = &mut self.pills[item.index][usize::from(selected)];
            let width = item.rect.width();
            let height = item.rect.height();
            let x = item.rect.left - layout.bounds.left;
            let y = item.rect.top - layout.bounds.top;
            let fonts = self.fonts.as_ref();
            let draw = |g, x: i32, y: i32| {
                paint_pill(g, fonts, content, item, selected, x as f32, y as f32);
                true
            };
            if cached.is_none() {
                if let Some(mut image) = Bitmap::new(width + 2 * pad, height + 2 * pad) {
                    if image.paint(|g| draw(g, pad, pad)) {
                        *cached = Some(image);
                    }
                }
            }
            if !cached
                .as_ref()
                .is_some_and(|image| image.draw(graphics, x - pad, y - pad))
            {
                draw(graphics, x, y);
            }
        }

        if let Some(end) = tether_end {
            fill_circle(graphics, end.X, end.Y, 4.2 * scale, 0x3660A5FA);
            fill_circle(graphics, end.X, end.Y, 2.4 * scale, 0xFF9DD0FF);
        }
    }
}

unsafe fn paint_pill(
    graphics: *mut GpGraphics,
    fonts: Option<&FontResources>,
    content: &FanContent<'_>,
    item: &FanItemLayout,
    is_selected: bool,
    x: f32,
    y: f32,
) {
    let dpi = content.dpi;
    let label = &content.scene.variants[item.index].name;
    let status = content.details.and_then(|d| d.statuses.get(item.index));
    let icon = content
        .details
        .and_then(|d| d.icons.get(item.index)?.as_ref());
    let is_preferred = content.preferred_index == Some(item.index);
    let pw = item.rect.width() as f32;
    let ph = item.rect.height() as f32;
    let scale = dpi as f32 / 96.0;
    let radius = 11.5 * scale;
    let stroke = scale.max(1.0);
    let inset = stroke / 2.0;
    let dot_r = (PILL_DOT_RADIUS_DIP as f32 * 0.85) * scale;
    let icon_size = dip_to_px(PILL_ICON_SIZE_DIP, dpi) as f32;
    // Soft 3-step concentric ambient + contact drop shadow without stepped hard edges.
    let (ambient, mid) = if is_selected {
        (0x182563EB, 0x221D4ED8)
    } else {
        (0x14000000, 0x22000000)
    };
    fill_rounded_rect_gdiplus(
        graphics,
        x - 2.0 * scale,
        y + 4.0 * scale,
        pw + 4.0 * scale,
        ph + 3.0 * scale,
        radius + 2.0 * scale,
        ambient,
    );
    fill_rounded_rect_gdiplus(
        graphics,
        x - 1.0 * scale,
        y + 2.5 * scale,
        pw + 2.0 * scale,
        ph + 1.5 * scale,
        radius + 1.0 * scale,
        mid,
    );
    fill_rounded_rect_gdiplus(
        graphics,
        x,
        y + 1.25 * scale,
        pw,
        ph + 0.5 * scale,
        radius,
        0x36000000,
    );

    let (top, bottom, rim_top, rim_bottom, text_argb) = if is_selected {
        (
            colors::BTN_ACTIVE_TOP_ARGB,
            colors::BTN_ACTIVE_BOTTOM_ARGB,
            0xDC8BC5FF,
            0x844B8EE8,
            0xFFFFFFFF,
        )
    } else if is_preferred {
        (
            0xFA242A37,
            0xFC171B24,
            0x9C72A6ED,
            0x464B76B8,
            colors::TEXT_PRIMARY_ARGB,
        )
    } else {
        (
            0xF8212530,
            0xFC151820,
            colors::RIM_TOP_ARGB,
            colors::RIM_BOTTOM_ARGB,
            0xFFD4DCE9,
        )
    };

    fill_rounded_gradient(
        graphics,
        RectF {
            X: x,
            Y: y,
            Width: pw,
            Height: ph,
        },
        radius,
        top,
        bottom,
    );
    draw_rounded_rect_gradient_border(
        graphics,
        x + inset,
        y + inset,
        pw - stroke,
        ph - stroke,
        (radius - inset).max(1.0),
        rim_top,
        rim_bottom,
        stroke,
    );

    let dot_cx = x + (PILL_DOT_CX_DIP as f32 * scale);
    let dot_cy = y + ph / 2.0;
    match status {
        Some(WindowStatus::Open) => {
            fill_circle(graphics, dot_cx, dot_cy, dot_r + 1.8 * scale, 0x325CF29B);
            fill_circle(graphics, dot_cx, dot_cy, dot_r, 0xFF5CF29B);
        }
        Some(WindowStatus::Missing) => {
            fill_circle(graphics, dot_cx, dot_cy, dot_r, 0xFF8490A3);
        }
        Some(WindowStatus::Unknown) | None => {}
    }

    let icon_x = x + PILL_ICON_LEFT_DIP as f32 * scale;
    let icon_y = y + (ph - icon_size) / 2.0;
    let size = icon_size as i32;
    let loaded = icon
        .and_then(|pixels| Bitmap::from_pixels(size, size, pixels.clone()))
        .is_some_and(|image| image.draw(graphics, icon_x.round() as i32, icon_y.round() as i32));
    if !loaded {
        draw_builtin_icon_gdiplus(
            graphics,
            icon_x + icon_size / 2.0,
            icon_y + icon_size / 2.0,
            icon_size * 0.45,
            dpi,
            &content.scene.icon,
            text_argb,
        );
    }

    if let Some(fonts) = fonts {
        let text_left = x + PILL_TEXT_LEFT_PAD_DIP as f32 * scale;
        let text_rect = RectF {
            X: text_left,
            Y: y,
            Width: (x + pw - (PILL_TEXT_RIGHT_PAD_DIP as f32 * scale) - text_left).max(10.0),
            Height: ph,
        };
        let wide: Vec<u16> = label.encode_utf16().collect();
        let mut text_brush: *mut GpSolidFill = std::ptr::null_mut();
        if GdipCreateSolidFill(text_argb, &mut text_brush) == GpOk && !text_brush.is_null() {
            let _ = GdipDrawString(
                graphics,
                windows::core::PCWSTR(wide.as_ptr()),
                wide.len() as i32,
                fonts.label_font,
                &text_rect,
                fonts.format_left,
                text_brush as *mut GpBrush,
            );
            let _ = GdipDeleteBrush(text_brush as *mut GpBrush);
        }
    }
}

unsafe fn draw_selected_tether(
    graphics: *mut GpGraphics,
    layout: &FanLayout,
    item: &FanItemLayout,
    origin: PointF,
    scale: f32,
) -> PointF {
    let target = PointF {
        X: (item.center_x - layout.bounds.left) as f32,
        Y: (item.center_y - layout.bounds.top) as f32,
    };
    let radius = layout.deadzone_radius as f32;
    let dx = target.X - origin.X;
    let dy = target.Y - origin.Y;
    let half_w = item.rect.width() as f32 / 2.0;
    let half_h = item.rect.height() as f32 / 2.0;
    let gap_x = dx.abs() - half_w;
    let gap_y = dy.abs() - half_h;
    // Follow the opening axis where there is room, and use the closest facing
    // side for pills pushed sideways or inward by the monitor edge.
    let horizontal = if layout.base_angle.cos().abs() > 0.5 {
        gap_x > radius || gap_x >= gap_y
    } else {
        gap_y <= radius && gap_x > gap_y
    };

    let point = |x, y| PointF { X: x, Y: y };
    let points = if horizontal {
        let start_x = origin.X + dx.signum() * radius;
        let end_x = target.X - dx.signum() * half_w;
        let middle_x = (start_x + end_x) / 2.0;
        [
            point(start_x, origin.Y),
            point(middle_x, origin.Y),
            point(middle_x, target.Y),
            point(end_x, target.Y),
        ]
    } else {
        let start_y = origin.Y + dy.signum() * radius;
        let end_y = target.Y - dy.signum() * half_h;
        let middle_y = (start_y + end_y) / 2.0;
        [
            point(origin.X, start_y),
            point(origin.X, middle_y),
            point(target.X, middle_y),
            point(target.X, end_y),
        ]
    };

    let start = points[0];
    let end = points[3];
    let mut glow_pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreatePen1(0x2260A5FA, 4.6 * scale, UnitPixel, &mut glow_pen) == GpOk
        && !glow_pen.is_null()
    {
        let _ = GdipSetPenLineCap197819(glow_pen, LineCapRound, LineCapRound, DashCapRound);
        let _ = GdipDrawBeziers(graphics, glow_pen, points.as_ptr(), points.len() as i32);
        let _ = GdipDeletePen(glow_pen);
    }
    let mut gradient: *mut GpLineGradient = std::ptr::null_mut();
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreateLineBrush(
        &start,
        &end,
        0x5E60A5FA,
        0xEC93C5FD,
        WrapModeTileFlipXY,
        &mut gradient,
    ) == GpOk
        && !gradient.is_null()
    {
        let _ = GdipCreatePen2(gradient as *mut GpBrush, 1.85 * scale, UnitPixel, &mut pen);
    }
    if pen.is_null() {
        let _ = GdipCreatePen1(0xA660A5FA, 1.85 * scale, UnitPixel, &mut pen);
    }
    if !pen.is_null() {
        let _ = GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
        let _ = GdipDrawBeziers(graphics, pen, points.as_ptr(), points.len() as i32);
        let _ = GdipDeletePen(pen);
    }
    if !gradient.is_null() {
        let _ = GdipDeleteBrush(gradient as *mut GpBrush);
    }
    fill_circle(graphics, start.X, start.Y, 2.2 * scale, 0xE074B4FF);
    end
}

impl Drop for VariantFanWindow {
    fn drop(&mut self) {
        self.fonts = None;
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe fn draw_circle_outline(
    graphics: *mut GpGraphics,
    cx: f32,
    cy: f32,
    radius: f32,
    argb: u32,
    stroke: f32,
) {
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreatePen1(argb, stroke, UnitPixel, &mut pen) == GpOk && !pen.is_null() {
        let _ = GdipDrawEllipse(
            graphics,
            pen,
            cx - radius,
            cy - radius,
            radius * 2.0,
            radius * 2.0,
        );
        let _ = GdipDeletePen(pen);
    }
}

unsafe extern "system" fn fan_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{MA_NOACTIVATE, WM_MOUSEACTIVATE};
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{RectData, SceneVariant};
    use crate::launcher::variant_fan::geometry::{FanAxis, FanLayout};
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::GetPixel;

    #[test]
    fn fan_window_measures_and_renders_offscreen_without_focus() {
        let mut scene = Scene::default();
        scene.id = "code".into();
        scene.name = "Code".into();
        scene.variants = vec![
            SceneVariant {
                id: "a".into(),
                name: "Antigravity".into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            },
            SceneVariant {
                id: "b".into(),
                name: "Codex".into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            },
        ];
        let ctx = GdiplusContext::init();
        let mut win = VariantFanWindow::create(ctx).unwrap();
        let widths = win.measure_label_widths(&scene, 96);
        let work = RectData {
            left: -20000,
            top: -20000,
            right: -18976,
            bottom: -19232,
        };
        let anchor = RectData {
            left: -19500,
            top: -19500,
            right: -19400,
            bottom: -19440,
        };
        let layout = FanLayout::compute(anchor, &widths, work, FanAxis::Vertical, 96);
        let details = FanDetails {
            statuses: vec![WindowStatus::Open, WindowStatus::Missing],
            icons: Vec::new(),
        };
        let mut content = FanContent {
            scene: &scene,
            preferred_index: Some(0),
            dpi: 96,
            details: None,
        };
        win.render(&layout, Some(0), &content);
        assert!(win.visible);
        let dc = win.frame.as_ref().unwrap().dc;
        assert_eq!(win.last_frame, Some((Some(0), false)));
        content.details = Some(&details);
        win.render(&layout, Some(0), &content);
        assert_eq!(win.last_frame, Some((Some(0), true)));
        unsafe {
            let frame = win.frame.as_ref().unwrap();

            let mark_pixel = |index: usize| {
                let item = layout
                    .items
                    .iter()
                    .find(|item| item.index == index)
                    .unwrap();
                let x = item.rect.left - layout.bounds.left + PILL_DOT_CX_DIP;
                let y = item.center_y - layout.bounds.top;
                GetPixel(frame.dc, x, y)
            };
            assert_eq!(mark_pixel(0), COLORREF(0x009BF25C));
            assert_eq!(mark_pixel(1), COLORREF(0x00A39084));
        }

        win.render(&layout, Some(1), &content);
        assert_eq!(dc, win.frame.as_ref().unwrap().dc);
        assert!(win.pills.iter().flatten().all(Option::is_some));
        win.hide();
        assert!(!win.visible);
        assert!(win.pills.is_empty() && win.frame.is_none() && win.last_frame.is_none());
    }

    #[test]
    fn variant_labels_fit_without_clipping_at_multiple_dpis() {
        let mut scene = Scene::default();
        for name in [
            "Antigravity",
            "codex",
            "Codex",
            "Claude Code",
            "Cursor",
            "日本語構成名",
            "作業用 (メイン)",
            "WWWWWWWWWW",
            "fff",
            "yyy",
            "xxx",
        ] {
            scene.variants.push(SceneVariant {
                id: name.into(),
                name: name.into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            });
        }
        let ctx = GdiplusContext::init();
        let mut win = VariantFanWindow::create(ctx).unwrap();
        let work = RectData {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let anchor = RectData {
            left: 1000,
            top: 1000,
            right: 1040,
            bottom: 1040,
        };

        for dpi in [96u32, 120, 144, 192] {
            let widths = win.measure_label_widths(&scene, dpi);
            let layout = FanLayout::compute(anchor, &widths, work, FanAxis::Vertical, dpi);
            let fonts = win.fonts.as_ref().unwrap();
            let scale = dpi as f32 / 96.0;
            let left_consumed = PILL_TEXT_LEFT_PAD_DIP as f32 * scale;
            let right_consumed = PILL_TEXT_RIGHT_PAD_DIP as f32 * scale;

            unsafe {
                let mem_dc = CreateCompatibleDC(None);
                let mut graphics: *mut GpGraphics = std::ptr::null_mut();
                assert_eq!(GdipCreateFromHDC(mem_dc, &mut graphics), GpOk);
                let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
                let _ = GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);

                for (i, v) in scene.variants.iter().enumerate() {
                    let pw = layout.items[i].rect.width() as f32;
                    let ph = layout.items[i].rect.height() as f32;
                    let avail_w = (pw - left_consumed - right_consumed).max(10.0);
                    let fit_rect = RectF {
                        X: 0.0,
                        Y: 0.0,
                        Width: avail_w,
                        Height: ph,
                    };
                    let wide: Vec<u16> = v.name.encode_utf16().collect();
                    let mut bound = RectF::default();
                    let mut codepoints_fitted = 0i32;
                    let status = GdipMeasureString(
                        graphics,
                        windows::core::PCWSTR(wide.as_ptr()),
                        wide.len() as i32,
                        fonts.label_font,
                        &fit_rect,
                        fonts.format_left,
                        &mut bound,
                        &mut codepoints_fitted,
                        std::ptr::null_mut(),
                    );
                    assert_eq!(status, GpOk);
                    assert_eq!(
                        codepoints_fitted,
                        wide.len() as i32,
                        "dpi={dpi} name={:?} clipped ({codepoints_fitted}/{}) in avail_w={avail_w}",
                        v.name,
                        wide.len()
                    );
                }
                let _ = GdipDeleteGraphics(graphics);
                let _ = DeleteDC(mem_dc);
            }
        }
    }
}
