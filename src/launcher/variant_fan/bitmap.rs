//! Small premultiplied images. Only pixel buffers, never GDI+ objects, cross threads.

use std::ptr::null_mut;
use windows::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromScan0, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI,
    GdipGetImageGraphicsContext, GdipSetInterpolationMode, GdipSetSmoothingMode,
    GdipSetTextRenderingHint, GpGraphics, GpImage, InterpolationModeHighQualityBicubic, Ok as GpOk,
    SmoothingModeAntiAlias, TextRenderingHintAntiAliasGridFit,
};

pub(super) struct Bitmap {
    image: *mut GpImage,
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

impl Bitmap {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        let len = usize::try_from(width.checked_mul(4)?.checked_mul(height)?).ok()?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).ok()?;
        pixels.resize(len, 0);
        Self::from_pixels(width, height, pixels)
    }

    pub fn from_pixels(width: i32, height: i32, mut pixels: Vec<u8>) -> Option<Self> {
        const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;
        let stride = width.checked_mul(4)?;
        if width <= 0 || height <= 0 || stride.checked_mul(height)? as usize != pixels.len() {
            return None;
        }
        let mut image = null_mut();
        unsafe {
            if GdipCreateBitmapFromScan0(
                width,
                height,
                stride,
                PIXEL_FORMAT_32BPP_PARGB,
                Some(pixels.as_mut_ptr()),
                &mut image,
            ) != GpOk
                || image.is_null()
            {
                return None;
            }
        }
        Some(Self {
            image: image.cast(),
            width,
            height,
            pixels,
        })
    }

    pub fn into_pixels(mut self) -> Vec<u8> {
        // The bitmap borrows this allocation until GdipDisposeImage.
        let pixels = std::mem::take(&mut self.pixels);
        drop(self);
        pixels
    }

    pub unsafe fn paint(&mut self, draw: impl FnOnce(*mut GpGraphics) -> bool) -> bool {
        let mut graphics = null_mut();
        if GdipGetImageGraphicsContext(self.image, &mut graphics) != GpOk || graphics.is_null() {
            return false;
        }
        let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        let _ = GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
        let _ = GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
        let result = draw(graphics);
        let _ = GdipDeleteGraphics(graphics);
        result
    }

    pub unsafe fn draw(&self, graphics: *mut GpGraphics, x: i32, y: i32) -> bool {
        GdipDrawImageRectI(graphics, self.image, x, y, self.width, self.height) == GpOk
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = GdipDisposeImage(self.image);
        }
    }
}
