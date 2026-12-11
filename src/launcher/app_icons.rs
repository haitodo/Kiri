//! Representatives are derived from registered windows, so the launcher can show their icons
//! even when those windows are closed.

use crate::config::{Scene, WindowBinding};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum AppIconSource {
    Executable(String),
    Packaged { aumid: String, exe: Option<String> },
}

impl AppIconSource {
    pub(crate) fn from_binding(binding: &WindowBinding) -> Option<Self> {
        let rule = &binding.match_rule;
        let exe_name = rule.exe_path.rsplit(['\\', '/']).next().unwrap_or_default();
        // ApplicationFrameHost supplies the window frame for multiple unrelated apps.
        let exe = (!exe_name.is_empty()
            && !exe_name.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
        .then(|| rule.exe_path.clone());
        match rule.aumid.as_deref().filter(|id| !id.is_empty()) {
            Some(aumid) => Some(Self::Packaged {
                aumid: aumid.to_owned(),
                exe,
            }),
            None => exe.map(Self::Executable),
        }
    }
}

pub(crate) fn representative_binding<'a>(
    scene: &Scene,
    variant_id: Option<&str>,
    bindings: &'a [WindowBinding],
) -> Option<&'a WindowBinding> {
    let variant = variant_id.and_then(|id| scene.variants.iter().find(|v| v.id == id));
    let variant_id = variant.map(|v| v.id.as_str());
    let explicit_variant = variant.and_then(|v| v.representative_binding_id.as_deref());
    let explicit_scene = scene.representative_binding_id.as_deref();
    bindings
        .iter()
        .filter(|b| b.enabled && b.belongs_to_selection(&scene.id, variant_id))
        .filter(|b| AppIconSource::from_binding(b).is_some())
        .min_by_key(|b| {
            let specific = variant_id.is_some() && !b.belongs_to_selection(&scene.id, None);
            // An explicit choice wins. In automatic mode prefer managed, variant-specific apps,
            // preserving registration order among apps of equal priority.
            (
                explicit_variant != Some(b.id.as_str()),
                explicit_scene != Some(b.id.as_str()),
                b.always_visible,
                !specific,
            )
        })
}

#[cfg(windows)]
mod native {
    use super::{representative_binding, AppIconSource};
    use crate::config::{AppConfig, Scene};
    use std::{collections::HashMap, ptr::null_mut};
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::Graphics::GdiPlus::{
        GdipCreateBitmapFromHICON, GdipCreateBitmapFromScan0, GdipDisposeImage, GdipDrawImageRect,
        GdipSaveImageToStream, GpGraphics, GpImage, Ok as GpOk,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, IStream, COINIT_APARTMENTTHREADED, STREAM_SEEK_SET,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SHCreateMemStream, SHDefExtractIconW,
        SIIGBF_ICONONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

    #[derive(Default)]
    pub(crate) struct LauncherIcons {
        scenes: HashMap<String, AppIconSource>,
        variants: HashMap<String, HashMap<String, AppIconSource>>,
    }

    impl LauncherIcons {
        pub(crate) fn from_config(config: &AppConfig) -> Self {
            let mut icons = Self::default();
            for scene in &config.scenes {
                let source = |variant_id| {
                    representative_binding(scene, variant_id, &config.bindings)
                        .and_then(AppIconSource::from_binding)
                };
                if let Some(icon) = source(None) {
                    icons.scenes.insert(scene.id.clone(), icon);
                }
                if !scene.variants.is_empty() {
                    icons.variants.insert(
                        scene.id.clone(),
                        scene
                            .variants
                            .iter()
                            .filter_map(|variant| {
                                source(Some(&variant.id)).map(|icon| (variant.id.clone(), icon))
                            })
                            .collect(),
                    );
                }
            }
            icons
        }

        pub(crate) fn for_scene(&self, scene: &Scene) -> Option<&AppIconSource> {
            match scene.preferred_variant() {
                Some(variant) => self.for_variant(scene, &variant.id),
                None => self.scenes.get(&scene.id),
            }
        }

        pub(crate) fn for_variant(
            &self,
            scene: &Scene,
            variant_id: &str,
        ) -> Option<&AppIconSource> {
            self.variants.get(&scene.id)?.get(variant_id)
        }
    }

    /// Owns the GDI+ bitmaps while the caller's GDI+ context is alive.
    #[derive(Default)]
    pub(crate) struct AppIconCache {
        images: HashMap<(AppIconSource, i32), Option<AppImage>>,
    }

    impl AppIconCache {
        pub(crate) unsafe fn draw(
            &mut self,
            graphics: *mut GpGraphics,
            source: Option<&AppIconSource>,
            x: f32,
            y: f32,
            size: i32,
        ) -> bool {
            let Some(source) = source else { return false };
            self.image(source, size).is_some_and(|image| {
                GdipDrawImageRect(graphics, image.bitmap, x, y, size as f32, size as f32) == GpOk
            })
        }

        pub(crate) fn png_stream(&mut self, source: &AppIconSource, size: i32) -> Option<IStream> {
            // The built-in GDI+ PNG encoder preserves application icon transparency.
            const PNG_ENCODER: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
            unsafe {
                let image = self.image(source, size)?;
                let stream = SHCreateMemStream(None)?;
                if GdipSaveImageToStream(image.bitmap, &stream, &PNG_ENCODER, std::ptr::null())
                    != GpOk
                {
                    return None;
                }
                stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
                Some(stream)
            }
        }

        unsafe fn image(&mut self, source: &AppIconSource, size: i32) -> Option<&AppImage> {
            let key = (source.clone(), size);
            if self.images.len() >= 128 && !self.images.contains_key(&key) {
                self.images.clear();
            }
            self.images
                .entry(key)
                .or_insert_with(|| load_bitmap(source, size))
                .as_ref()
        }
    }

    struct AppImage {
        bitmap: *mut GpImage,
        // GdipCreateBitmapFromScan0 borrows the shell image pixels for the bitmap's lifetime.
        _pixels: Option<Vec<u8>>,
    }

    impl Drop for AppImage {
        fn drop(&mut self) {
            unsafe {
                let _ = GdipDisposeImage(self.bitmap);
            }
        }
    }

    unsafe fn load_bitmap(source: &AppIconSource, size: i32) -> Option<AppImage> {
        let exe = match source {
            AppIconSource::Executable(exe) => executable_icon(exe, size),
            AppIconSource::Packaged { aumid, exe } => {
                if let Some(image) = packaged_image(aumid, size) {
                    return Some(image);
                }
                exe.as_deref().and_then(|exe| executable_icon(exe, size))
            }
        }?;
        let mut bitmap = null_mut();
        let status = GdipCreateBitmapFromHICON(exe, &mut bitmap);
        let _ = DestroyIcon(exe);
        (status == GpOk && !bitmap.is_null()).then(|| AppImage {
            bitmap: bitmap.cast(),
            _pixels: None,
        })
    }

    unsafe fn executable_icon(exe: &str, size: i32) -> Option<HICON> {
        if !std::path::Path::new(exe).is_absolute() || exe.contains('\0') {
            return None;
        }
        let mut icon = HICON::default();
        let _ = SHDefExtractIconW(
            &HSTRING::from(exe),
            0,
            0,
            Some(&mut icon),
            None,
            size as u32,
        );
        (!icon.0.is_null()).then_some(icon)
    }

    unsafe fn packaged_image(aumid: &str, size: i32) -> Option<AppImage> {
        if aumid.contains(['\\', '/', ':', '\0']) {
            return None;
        }
        struct ShellApartment;
        impl Drop for ShellApartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apartment = ShellApartment;
        let path = HSTRING::from(format!(r"shell:AppsFolder\{aumid}"));
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
        let bitmap = factory
            .GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY)
            .ok()?;
        let image = copy_shell_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        image
    }

    unsafe fn copy_shell_bitmap(bitmap: HBITMAP) -> Option<AppImage> {
        let mut details = BITMAP::default();
        let len = std::mem::size_of::<BITMAP>() as i32;
        if GetObjectW(
            bitmap.into(),
            len,
            Some((&mut details as *mut BITMAP).cast()),
        ) != len
        {
            return None;
        }
        let (width, height) = (details.bmWidth, details.bmHeight);
        if width <= 0 || height <= 0 {
            return None;
        }
        let stride = width.checked_mul(4)?;
        let mut pixels = vec![0; stride.checked_mul(height)? as usize];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if rows != height {
            return None;
        }
        // The shell provides straight BGRA bytes. Preserve their alpha on the layered fan.
        const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;
        let mut image = null_mut();
        let status = GdipCreateBitmapFromScan0(
            width,
            height,
            stride,
            PIXEL_FORMAT_32BPP_ARGB,
            Some(pixels.as_ptr()),
            &mut image,
        );
        (status == GpOk && !image.is_null()).then(|| AppImage {
            bitmap: image.cast(),
            _pixels: Some(pixels),
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::launcher::paint::GdiplusContext;

        #[test]
        fn executable_icon_can_be_served_as_png_and_missing_resource_uses_fallback() {
            let _gdiplus = GdiplusContext::init();
            let mut cache = AppIconCache::default();
            let explorer = std::env::var_os("SystemRoot").expect("Windows directory");
            let explorer = std::path::Path::new(&explorer).join("explorer.exe");
            let source = AppIconSource::Executable(explorer.to_str().unwrap().into());
            let stream = cache.png_stream(&source, 32).expect("Explorer app icon");
            let mut signature = [0u8; 8];
            unsafe {
                stream
                    .Read(signature.as_mut_ptr().cast(), 8, None)
                    .ok()
                    .unwrap()
            };
            assert_eq!(&signature, b"\x89PNG\r\n\x1a\n");

            let missing = AppIconSource::Executable(
                explorer
                    .with_file_name("missing-kiri-test.exe")
                    .to_str()
                    .unwrap()
                    .into(),
            );
            assert!(cache.png_stream(&missing, 32).is_none());
        }
    }
}

#[cfg(windows)]
pub(crate) use native::{AppIconCache, LauncherIcons};

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::config::{AppConfig, SceneVariant};

    #[test]
    fn prefers_the_current_variant_app_and_honors_eligible_explicit_representatives() {
        let mut config = AppConfig::default();
        let scene = &mut config.scenes[0];
        scene.variants = ["a", "b"]
            .into_iter()
            .map(|id| SceneVariant {
                id: id.into(),
                name: id.into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            })
            .collect();
        let mut common = config.bindings[0].clone();
        common.enabled = true;
        common.id = "common".into();
        let mut a = common.clone();
        a.id = "editor".into();
        a.match_rule.exe_path = r"C:\Apps\Editor.exe".into();
        a.remove_from_scene(&scene.id, None);
        a.add_to_scene(&scene.id, Some("a"));
        let mut b = a.clone();
        b.id = "browser".into();
        b.match_rule.exe_path = r"C:\Apps\Browser.exe".into();
        b.remove_from_scene(&scene.id, Some("a"));
        b.add_to_scene(&scene.id, Some("b"));
        config.bindings = vec![common, a, b];
        assert_eq!(
            representative_binding(scene, Some("a"), &config.bindings)
                .unwrap()
                .id,
            "editor"
        );
        scene.last_variant_id = Some("b".into());
        let icons = LauncherIcons::from_config(&config);
        assert_eq!(
            icons.for_scene(&config.scenes[0]),
            Some(&AppIconSource::Executable(r"C:\Apps\Browser.exe".into()))
        );

        let scene = &mut config.scenes[0];
        scene.representative_binding_id = Some("common".into());
        scene.variants[0].representative_binding_id = Some("editor".into());
        assert_eq!(
            representative_binding(scene, Some("a"), &config.bindings)
                .unwrap()
                .id,
            "editor"
        );
        assert_eq!(
            representative_binding(scene, Some("b"), &config.bindings)
                .unwrap()
                .id,
            "common"
        );
        config.bindings[1].enabled = false;
        assert_eq!(
            representative_binding(scene, Some("a"), &config.bindings)
                .unwrap()
                .id,
            "common"
        );
        config.bindings[0].scene_ids.clear();
        assert!(representative_binding(scene, Some("a"), &config.bindings).is_none());
    }
}
