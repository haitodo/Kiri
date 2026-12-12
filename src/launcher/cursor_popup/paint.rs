//! Paint the cursor launcher's panel, scene tiles, and shortcut rows.

use super::{win_rect, CursorPopup, Hit, WindowStatus, CORNER_RADIUS_DIP};
use crate::config::{RectData, ShortcutKind};
use crate::launcher::layered_frame::LayeredFrame;
use crate::launcher::paint::{
    colors, draw_rounded_rect_border_gdiplus, draw_rounded_rect_gradient_border,
    draw_scene_icon_in_square, draw_variant_dots_at, fill_circle, fill_rounded_gradient,
    fill_rounded_rect_gdiplus,
};
use crate::platform::monitors::dip_to_px;
use crate::platform::windows::apps_use_dark_theme;
use std::ptr::null_mut;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, DrawTextW, GetStockObject, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_GUI_FONT,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::Graphics::GdiPlus::{
    DashCapRound, GdipCreateFromHDC, GdipCreatePen1, GdipDeleteGraphics, GdipDeletePen,
    GdipDrawLines, GdipSetInterpolationMode, GdipSetPenLineCap197819, GdipSetPenLineJoin,
    GdipSetSmoothingMode, GpGraphics, InterpolationModeHighQualityBicubic, LineCapRound,
    LineJoinRound, Ok as GpOk, PointF, RectF, SmoothingModeAntiAlias, UnitPixel,
};

use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, PRF_NONCLIENT, WM_PRINT};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PopupPalette {
    surface: u32,
    surface_top: u32,
    surface_bottom: u32,
    rim_top: u32,
    rim_bottom: u32,
    divider: u32,
    tile: u32,
    tile_border: u32,
    hover: u32,
    hover_border: u32,
    active_top: u32,
    active_bottom: u32,
    active_rim_top: u32,
    active_rim_bottom: u32,
    focus_ring: u32,
    text: u32,
    active_text: u32,
    muted: u32,
    accent: u32,
    window_open: u32,
    window_open_halo: u32,
    window_missing: u32,
}

impl PopupPalette {
    const LIGHT: Self = Self {
        surface: 0xfbfcfe,
        surface_top: 0xFFffffff,
        surface_bottom: 0xFFf5f7fb,
        rim_top: 0xFFc4cfdf,
        rim_bottom: 0xFFd1dbe8,
        divider: 0xFFe6ecf3,
        tile: 0xFFf2f5f9,
        tile_border: 0xFFe3e9f2,
        hover: 0xFFe8eef7,
        hover_border: 0xFFced8e7,
        active_top: 0xFFedf4ff,
        active_bottom: 0xFFddeaff,
        active_rim_top: 0xFF5b94eb,
        active_rim_bottom: 0xFF7eaeeF,
        focus_ring: 0xFF3b82f6,
        text: 0x172030,
        active_text: 0x154b96,
        muted: 0x566478,
        accent: 0x1a56ad,
        window_open: 0xFF108946,
        window_open_halo: 0x2E16A34A,
        window_missing: 0xFF8390A3,
    };
    const DARK: Self = Self {
        surface: 0x191c24,
        surface_top: colors::SURFACE_TOP_ARGB,
        surface_bottom: colors::SURFACE_BOTTOM_ARGB,
        rim_top: colors::RIM_TOP_ARGB,
        rim_bottom: colors::RIM_BOTTOM_ARGB,
        divider: 0x1AFFFFFF,
        tile: 0xFF232834,
        tile_border: 0x16FFFFFF,
        hover: 0xFF2C3343,
        hover_border: 0x28FFFFFF,
        active_top: colors::BTN_ACTIVE_TOP_ARGB,
        active_bottom: colors::BTN_ACTIVE_BOTTOM_ARGB,
        active_rim_top: colors::BTN_ACTIVE_RIM_TOP_ARGB,
        active_rim_bottom: colors::BTN_ACTIVE_RIM_BOTTOM_ARGB,
        focus_ring: 0xCC60A5FA,
        text: 0xecf1f9,
        active_text: 0xffffff,
        muted: 0x9aa6ba,
        accent: 0xc2ddff,
        window_open: 0xFF5CF29B,
        window_open_halo: 0x365CF29B,
        window_missing: 0xFF7F8B9F,
    };

    pub(super) fn system() -> Self {
        if apps_use_dark_theme() {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

pub(super) struct PopupFonts {
    body: HFONT,
    tile: HFONT,
    tile_active: HFONT,
}

impl PopupFonts {
    pub(super) fn new(dpi: u32) -> Self {
        let create = |size, weight| unsafe {
            CreateFontW(
                -dip_to_px(size, dpi),
                0,
                0,
                0,
                weight,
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
        };
        Self {
            body: create(12, FW_NORMAL.0 as i32),
            tile: create(11, FW_NORMAL.0 as i32),
            tile_active: create(11, FW_SEMIBOLD.0 as i32),
        }
    }
}

impl Drop for PopupFonts {
    fn drop(&mut self) {
        for font in [self.body, self.tile, self.tile_active] {
            if !font.is_invalid() {
                let _ = unsafe { DeleteObject(font.into()) };
            }
        }
    }
}

impl CursorPopup {
    pub(super) unsafe fn paint(&mut self) -> bool {
        self.icon_cache.app_icons.cache_only = self.variant_fan.is_active();
        let Some(layer) = LayeredFrame::new(self.window_width, self.height, self.palette.surface)
        else {
            return false;
        };
        let frame = RectData {
            right: self.window_width,
            bottom: self.height,
            ..Default::default()
        };
        if let Some(canvas) = Canvas::new(layer.dc) {
            self.paint_shapes(&canvas, frame);
        }
        self.paint_labels(layer.dc);

        // Ask Win32 to paint the standard scrollbar into the same surface.
        if self.width < self.window_width {
            DefWindowProcW(
                self.hwnd,
                WM_PRINT,
                WPARAM(layer.dc.0 as usize),
                LPARAM(PRF_NONCLIENT as isize),
            );
        }

        layer
            .present(self.hwnd, dip_to_px(CORNER_RADIUS_DIP, self.dpi), 255)
            .is_ok()
    }

    unsafe fn paint_shapes(&mut self, canvas: &Canvas, frame: RectData) {
        let px = |dip| dip_to_px(dip, self.dpi);
        let scale = self.dpi as f32 / 96.0;
        let palette = self.palette;
        let stroke = scale.max(1.0);
        let inset = stroke / 2.0;
        let outer_radius = CORNER_RADIUS_DIP as f32 * scale;

        fill_rounded_gradient(
            canvas.graphics,
            RectF {
                X: frame.left as f32,
                Y: frame.top as f32,
                Width: frame.width() as f32,
                Height: frame.height() as f32,
            },
            outer_radius,
            palette.surface_top,
            palette.surface_bottom,
        );
        draw_rounded_rect_gradient_border(
            canvas.graphics,
            frame.left as f32 + inset,
            frame.top as f32 + inset,
            (frame.width() as f32 - stroke).max(1.0),
            (frame.height() as f32 - stroke).max(1.0),
            (outer_radius - inset).max(1.0),
            palette.rim_top,
            palette.rim_bottom,
            stroke,
        );

        if let Some(top) = self.layout.divider_top {
            let line_h = stroke.min(1.5).max(1.0);
            if let Some(rect) = self.viewport_rect(RectData {
                left: self.layout.pad + px(2),
                right: self.width - self.layout.pad - px(2),
                top,
                bottom: top + line_h.ceil() as i32,
            }) {
                fill_rounded_rect_gdiplus(
                    canvas.graphics,
                    rect.left as f32,
                    rect.top as f32,
                    rect.width() as f32,
                    line_h,
                    line_h / 2.0,
                    palette.divider,
                );
            }
        }

        let icon_size = px(16);
        let tile_radius = 7.0 * scale;
        let dot_r = 2.15 * scale;
        for (index, scene) in self.scenes.iter().enumerate() {
            let Some(rect) = self.viewport_rect(self.layout.scene(index, self.width)) else {
                continue;
            };
            let active = self.active_scene_id.as_deref() == Some(scene.id.as_str());
            let focused = self.keyboard_focus == Some(Hit::Scene(index));
            let hovered = self.hover == Some(Hit::Scene(index));

            let rx = rect.left as f32;
            let ry = rect.top as f32;
            let rw = rect.width() as f32;
            let rh = rect.height() as f32;
            let bx = rx + inset;
            let by = ry + inset;
            let bw = (rw - stroke).max(1.0);
            let bh = (rh - stroke).max(1.0);
            let inner_r = (tile_radius - inset).max(1.0);

            if active {
                fill_rounded_gradient(
                    canvas.graphics,
                    RectF {
                        X: rx,
                        Y: ry,
                        Width: rw,
                        Height: rh,
                    },
                    tile_radius,
                    palette.active_top,
                    palette.active_bottom,
                );
                draw_rounded_rect_gradient_border(
                    canvas.graphics,
                    bx,
                    by,
                    bw,
                    bh,
                    inner_r,
                    palette.active_rim_top,
                    palette.active_rim_bottom,
                    stroke,
                );
            } else if focused {
                fill_rounded_rect_gdiplus(canvas.graphics, rx, ry, rw, rh, tile_radius, palette.hover);
                draw_rounded_rect_border_gdiplus(
                    canvas.graphics,
                    bx,
                    by,
                    bw,
                    bh,
                    inner_r,
                    palette.focus_ring,
                    stroke,
                );
            } else if hovered {
                fill_rounded_rect_gdiplus(canvas.graphics, rx, ry, rw, rh, tile_radius, palette.hover);
                draw_rounded_rect_border_gdiplus(
                    canvas.graphics,
                    bx,
                    by,
                    bw,
                    bh,
                    inner_r,
                    palette.hover_border,
                    stroke,
                );
            } else {
                fill_rounded_rect_gdiplus(canvas.graphics, rx, ry, rw, rh, tile_radius, palette.tile);
                draw_rounded_rect_border_gdiplus(
                    canvas.graphics,
                    bx,
                    by,
                    bw,
                    bh,
                    inner_r,
                    palette.tile_border,
                    stroke,
                );
            }

            let x = rect.left + (rect.width() - icon_size) / 2;
            let y = rect.top + px(5);
            draw_scene_icon_in_square(
                canvas.graphics,
                &mut self.icon_cache,
                RectF {
                    X: x as f32,
                    Y: y as f32,
                    Width: icon_size as f32,
                    Height: icon_size as f32,
                },
                &scene.icon,
                icon_size as f32 * 0.42,
                0xFF00_0000 | if active { palette.active_text } else { palette.text },
                self.app_icons.for_scene(scene),
            );

            let corner_cy = rect.top as f32 + 6.5 * scale;
            let status = self.scene_window_statuses.get(index).copied();
            match status {
                Some(WindowStatus::Open) => {
                    let dot_cx = rect.right as f32 - 6.5 * scale;
                    fill_circle(
                        canvas.graphics,
                        dot_cx,
                        corner_cy,
                        dot_r + 1.5 * scale,
                        palette.window_open_halo,
                    );
                    fill_circle(canvas.graphics, dot_cx, corner_cy, dot_r, palette.window_open);
                }
                Some(WindowStatus::Missing) => {
                    let dot_cx = rect.right as f32 - 6.5 * scale;
                    fill_circle(
                        canvas.graphics,
                        dot_cx,
                        corner_cy,
                        dot_r,
                        palette.window_missing,
                    );
                }
                Some(WindowStatus::Unknown) | None => {}
            }
            if scene.variants.len() > 1 {
                let badge_color = 0xC400_0000 | if active { palette.accent } else { palette.muted };
                let has_dot = matches!(status, Some(WindowStatus::Open | WindowStatus::Missing));
                let right_cx = rect.right as f32 - if has_dot { 12.5 * scale } else { 5.8 * scale };
                draw_variant_dots_at(canvas.graphics, right_cx, corner_cy, badge_color, self.dpi);
            }
        }

        let shortcut_icon = px(14);
        let row_radius = 6.0 * scale;
        for index in 0..self.shortcuts.len().max(1) {
            let Some(rect) = self.viewport_rect(self.layout.shortcut(index, self.width)) else {
                continue;
            };
            let shortcut = self.shortcuts.get(index);
            let hit = if shortcut.is_some() {
                Hit::Shortcut(index)
            } else {
                Hit::Settings
            };
            let focused = self.keyboard_focus == Some(hit);
            let hovered = self.hover == Some(hit);

            let rx = rect.left as f32;
            let ry = rect.top as f32;
            let rw = rect.width() as f32;
            let rh = rect.height() as f32;
            let bx = rx + inset;
            let by = ry + inset;
            let bw = (rw - stroke).max(1.0);
            let bh = (rh - stroke).max(1.0);
            let inner_r = (row_radius - inset).max(1.0);

            if focused {
                fill_rounded_rect_gdiplus(canvas.graphics, rx, ry, rw, rh, row_radius, palette.hover);
                draw_rounded_rect_border_gdiplus(
                    canvas.graphics,
                    bx,
                    by,
                    bw,
                    bh,
                    inner_r,
                    palette.focus_ring,
                    stroke,
                );
            } else if hovered {
                fill_rounded_rect_gdiplus(canvas.graphics, rx, ry, rw, rh, row_radius, palette.hover);
                draw_rounded_rect_border_gdiplus(
                    canvas.graphics,
                    bx,
                    by,
                    bw,
                    bh,
                    inner_r,
                    palette.hover_border,
                    stroke,
                );
            }
            if let Some(shortcut) = shortcut {
                let icon = match shortcut.kind {
                    ShortcutKind::Folder => Icon::Folder,
                    ShortcutKind::File => Icon::File,
                    ShortcutKind::Website => Icon::Website,
                };
                let x = rect.left + px(7);
                let y = rect.top + (rect.height() - shortcut_icon) / 2;
                let icon_color = if hovered || focused {
                    palette.text
                } else {
                    palette.muted
                };
                canvas.icon(icon, x, y, shortcut_icon, icon_color);
            }
        }
    }

    unsafe fn paint_labels(&self, hdc: HDC) {
        let px = |dip| dip_to_px(dip, self.dpi);
        let palette = self.palette;
        let _ = SetBkMode(hdc, TRANSPARENT);
        let old_font = select_font(hdc, self.fonts.tile);

        for (index, scene) in self.scenes.iter().enumerate() {
            let Some(rect) = self.viewport_rect(self.layout.scene(index, self.width)) else {
                continue;
            };
            let active = self.active_scene_id.as_deref() == Some(scene.id.as_str());
            select_font(
                hdc,
                if active {
                    self.fonts.tile_active
                } else {
                    self.fonts.tile
                },
            );
            let color = if active {
                palette.active_text
            } else {
                palette.text
            };
            draw_text(
                hdc,
                &scene.name,
                RectData {
                    left: rect.left + px(3),
                    right: rect.right - px(3),
                    top: rect.top + px(22),
                    bottom: rect.top + px(39),
                },
                DT_CENTER,
                color,
            );
        }

        select_font(hdc, self.fonts.body);
        for index in 0..self.shortcuts.len().max(1) {
            let Some(rect) = self.viewport_rect(self.layout.shortcut(index, self.width)) else {
                continue;
            };
            if let Some(shortcut) = self.shortcuts.get(index) {
                let name = RectData {
                    left: rect.left + px(27),
                    right: rect.right - px(7),
                    ..rect
                };
                draw_text(hdc, &shortcut.name, name, DT_LEFT, palette.text);
            } else {
                let hovered = self.hover == Some(Hit::Settings)
                    || self.keyboard_focus == Some(Hit::Settings);
                draw_text(
                    hdc,
                    "ショートカットを追加…",
                    RectData {
                        left: rect.left + px(7),
                        right: rect.right - px(7),
                        ..rect
                    },
                    DT_LEFT,
                    if hovered { palette.text } else { palette.muted },
                );
            }
        }
        let _ = SelectObject(hdc, old_font);
    }
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF((rgb >> 16) | (rgb & 0xff00) | ((rgb & 0xff) << 16))
}

unsafe fn select_font(hdc: HDC, font: HFONT) -> HGDIOBJ {
    let font = if font.is_invalid() {
        GetStockObject(DEFAULT_GUI_FONT)
    } else {
        font.into()
    };
    SelectObject(hdc, font)
}

unsafe fn draw_text(hdc: HDC, text: &str, rect: RectData, alignment: DRAW_TEXT_FORMAT, rgb: u32) {
    if rect.width() <= 0 {
        return;
    }
    let mut text: Vec<u16> = text.encode_utf16().collect();
    let _ = SetTextColor(hdc, colorref(rgb));
    let _ = DrawTextW(
        hdc,
        &mut text,
        &mut win_rect(rect),
        alignment | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
}

struct Canvas {
    graphics: *mut GpGraphics,
}

impl Canvas {
    unsafe fn new(hdc: HDC) -> Option<Self> {
        let mut graphics = null_mut();
        if GdipCreateFromHDC(hdc, &mut graphics) != GpOk {
            return None;
        }
        let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        let _ = GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
        Some(Self { graphics })
    }

    unsafe fn icon(&self, icon: Icon, x: i32, y: i32, size: i32, rgb: u32) {
        let scale = size as f32 / 24.0;
        let mut pen = null_mut();
        if GdipCreatePen1(0xff000000 | rgb, 1.9 * scale, UnitPixel, &mut pen) != GpOk {
            return;
        }
        let _ = GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
        let _ = GdipSetPenLineJoin(pen, LineJoinRound);
        let line = |points: &[(f32, f32)]| {
            let points: Vec<_> = points
                .iter()
                .map(|&(px, py)| PointF {
                    X: x as f32 + px * scale,
                    Y: y as f32 + py * scale,
                })
                .collect();
            let _ = GdipDrawLines(self.graphics, pen, points.as_ptr(), points.len() as i32);
        };
        match icon {
            Icon::Folder => {
                line(&[
                    (3.0, 7.0),
                    (5.0, 5.0),
                    (9.0, 5.0),
                    (11.0, 7.0),
                    (19.0, 7.0),
                    (21.0, 9.0),
                    (21.0, 18.0),
                    (19.0, 20.0),
                    (5.0, 20.0),
                    (3.0, 18.0),
                    (3.0, 7.0),
                ]);
            }
            Icon::File => {
                line(&[
                    (6.0, 3.0),
                    (14.0, 3.0),
                    (19.0, 8.0),
                    (19.0, 21.0),
                    (6.0, 21.0),
                    (6.0, 3.0),
                ]);
                line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
                line(&[(9.0, 13.0), (16.0, 13.0)]);
                line(&[(9.0, 17.0), (16.0, 17.0)]);
            }
            Icon::Website => {
                line(&[
                    (13.0, 5.0),
                    (6.0, 5.0),
                    (4.0, 7.0),
                    (4.0, 18.0),
                    (6.0, 20.0),
                    (17.0, 20.0),
                    (19.0, 18.0),
                    (19.0, 12.0),
                ]);
                line(&[(14.0, 3.0), (21.0, 3.0), (21.0, 10.0)]);
                line(&[(10.0, 14.0), (21.0, 3.0)]);
            }
        }
        let _ = GdipDeletePen(pen);
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = GdipDeleteGraphics(self.graphics);
        }
    }
}

enum Icon {
    Folder,
    File,
    Website,
}
