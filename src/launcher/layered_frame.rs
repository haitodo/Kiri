//! Present GDI-painted popup content with an antialiased outer silhouette.

use std::{mem::size_of, ptr::null_mut, slice};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub(super) struct LayeredFrame {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u32,
    size: SIZE,
}

impl LayeredFrame {
    pub(super) unsafe fn new(width: i32, height: i32, background: u32) -> Option<Self> {
        let frame = Self::allocate(width, height)?;
        for index in 0..width as usize * height as usize {
            frame.pixels.add(index).write(background | 0xff00_0000);
        }
        Some(frame)
    }

    pub(super) unsafe fn allocate(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        let previous = SelectObject(dc, bitmap.into());
        if previous.is_invalid() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            return None;
        }
        Some(Self {
            dc,
            bitmap,
            previous,
            pixels: bits.cast(),
            size: SIZE { cx: width, cy: height },
        })
    }

    pub(super) unsafe fn clear_transparent(&mut self) {
        // Finish batched drawing before reusing the same DIB from the CPU.
        let _ = GdiFlush();
        self.pixels.write_bytes(0, self.size.cx as usize * self.size.cy as usize);
    }

    pub(super) unsafe fn present(
        mut self,
        hwnd: HWND,
        radius: i32,
        opacity: u8,
    ) -> windows::core::Result<()> {
        // GDI writes RGB scanlines and does not populate their alpha channel.
        let _ = GdiFlush();
        self.apply_rounding(radius);
        self.present_at(hwnd, None, opacity)
    }

    pub(super) unsafe fn present_at(
        &self,
        hwnd: HWND,
        destination: Option<&POINT>,
        opacity: u8,
    ) -> windows::core::Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            None,
            destination.map(std::ptr::from_ref),
            Some(&self.size),
            Some(self.dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }

    unsafe fn apply_rounding(&mut self, radius: i32) {
        let w = self.size.cx as usize;
        let h = self.size.cy as usize;
        let pixels = slice::from_raw_parts_mut(self.pixels, w * h);
        apply_rounded_alpha(pixels, w, h, radius.max(0) as usize);
    }
}

impl Drop for LayeredFrame {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn apply_rounded_alpha(pixels: &mut [u32], width: usize, height: usize, radius: usize) {
    for pixel in pixels.iter_mut() {
        *pixel |= 0xff00_0000;
    }
    let radius = radius.min(width / 2).min(height / 2);
    const SAMPLES: u32 = 8;
    let r = radius as f32;
    for y in 0..radius {
        for x in 0..radius {
            let mut inside = 0;
            for sy in 0..SAMPLES {
                let dy = r - y as f32 - (sy as f32 + 0.5) / SAMPLES as f32;
                for sx in 0..SAMPLES {
                    let dx = r - x as f32 - (sx as f32 + 0.5) / SAMPLES as f32;
                    inside += u32::from(dx * dx + dy * dy <= r * r);
                }
            }
            let total = SAMPLES * SAMPLES;
            let alpha = ((inside * 255 + total / 2) / total) as u8;
            for row in [y, height - 1 - y] {
                for col in [x, width - 1 - x] {
                    let pixel = &mut pixels[row * width + col];
                    let [b, g, r, _] = pixel.to_le_bytes();
                    let premultiply = |c| ((u16::from(c) * u16::from(alpha) + 127) / 255) as u8;
                    *pixel =
                        u32::from_le_bytes([premultiply(b), premultiply(g), premultiply(r), alpha]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::apply_rounded_alpha;

    #[test]
    fn rounded_frame_has_smooth_premultiplied_corners() {
        for radius in [6, 8, 12, 18, 24] {
            let (w, h) = (96, 52);
            let mut pixels = vec![0x00ff_8000; w * h];
            apply_rounded_alpha(&mut pixels, w, h, radius);
            assert_eq!(pixels[0], 0);
            assert_eq!(pixels[w / 2], 0xffff_8000);
            assert_eq!(pixels[h / 2 * w + w / 2], 0xffff_8000);
            let [_, _, red, alpha] = pixels[..radius]
                .iter()
                .map(|pixel| pixel.to_le_bytes())
                .find(|channels| (1..255).contains(&channels[3]))
                .expect("partially transparent pixel on the rounded edge");
            assert_eq!(red, alpha);
            for x in 0..radius {
                assert_eq!(pixels[x], pixels[w - 1 - x]);
                assert_eq!(pixels[x], pixels[(h - 1) * w + x]);
            }
        }
    }
}
