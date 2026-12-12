//! Representatives are derived from registered windows, so the launcher can show their icons
//! even when those windows are closed.

use crate::config::{Scene, WindowBinding};

#[cfg(windows)]
#[path = "app_icons/packaged.rs"]
mod packaged;

#[cfg(all(test, windows))]
#[path = "app_icons_tests.rs"]
mod regression_tests;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum AppIconSource {
    Executable(String),
    Packaged {
        aumid: String,
        exe: Option<String>,
    },
    #[cfg(windows)]
    Window {
        hwnd: u64,
        pid: u32,
        process_start_time: u64,
        exe: String,
    },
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
fn lion_fx_launcher(exe: &str) -> Option<std::path::PathBuf> {
    let exe = std::path::Path::new(exe);
    let executable = exe.file_name()?.to_str()?;
    let bin = exe.parent()?;
    let runtime = bin.parent()?;
    let app = runtime.parent()?;
    (exe.is_absolute()
        && ["javaw.exe", "java.exe"]
            .iter()
            .any(|name| executable.eq_ignore_ascii_case(name))
        && bin.file_name()?.to_str()?.eq_ignore_ascii_case("bin")
        && runtime.file_name()?.to_str()?.eq_ignore_ascii_case("jre")
        && app.file_name()?.to_str()?.eq_ignore_ascii_case("LIONFX_C2"))
    .then(|| app.join("runrich.exe"))
}

#[cfg(windows)]
mod native {
    use super::{lion_fx_launcher, packaged, representative_binding, AppIconSource};
    use crate::config::{AppConfig, Scene, WindowBinding};
    use crate::launcher::variant_fan::WindowSnapshot;
    use crate::platform::windows::process_start_time;
    use crate::platform::{WindowInstance, WindowSystem};
    use crate::scenes::bindings::{
        matches_window_rule, windowsapps_executable, BindingResolution, BindingResolver,
    };
    use std::collections::{HashMap, HashSet};
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RPC_E_CHANGED_MODE, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::Graphics::GdiPlus::{
        GdipCreateBitmapFromHICON, GdipCreateBitmapFromScan0, GdipDisposeImage, GdipDrawImageRect,
        GdipGetImageHeight, GdipGetImageWidth, GdipSaveImageToStream, GpGraphics, GpImage,
        Ok as GpOk, RectF,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, IStream, COINIT_APARTMENTTHREADED, STREAM_SEEK_SET,
    };
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SHCreateMemStream, SHDefExtractIconW,
        SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CopyIcon, DestroyIcon, GetClassNameW, GetForegroundWindow, GetIconInfo,
        GetWindowThreadProcessId, SendMessageTimeoutW, HICON, ICONINFO, ICON_BIG, ICON_SMALL,
        ICON_SMALL2, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, WM_GETICON,
    };

    impl AppIconSource {
        pub(crate) fn for_display(
            binding: &WindowBinding,
            resolve: impl FnOnce() -> Option<WindowInstance>,
        ) -> Option<Self> {
            let source = Self::from_binding(binding)?;
            let Self::Executable(exe) = &source else {
                return Some(source);
            };
            let window = lion_fx_launcher(exe)
                .and_then(|_| resolve())
                .filter(|window| {
                    matches_window_rule(&binding.match_rule, window)
                        && window.process_start_time != 0
                });
            Some(match window {
                Some(window) => Self::Window {
                    hwnd: window.hwnd,
                    pid: window.pid,
                    process_start_time: window.process_start_time,
                    exe: exe.clone(),
                },
                None => source,
            })
        }
    }

    pub(crate) fn resolve_icon_window(
        binding: &WindowBinding,
        resolver: &mut BindingResolver,
        windows: &[WindowInstance],
        monitor_ids: &[String],
    ) -> Option<WindowInstance> {
        match resolver.resolve_binding_multi_monitor(binding, windows, monitor_ids, &HashSet::new())
        {
            BindingResolution::Resolved(window) => Some(window),
            _ => None,
        }
    }

    #[derive(Default, PartialEq, Eq)]
    pub(crate) struct LauncherIcons {
        scenes: HashMap<String, AppIconSource>,
        variants: HashMap<String, HashMap<String, AppIconSource>>,
    }

    impl LauncherIcons {
        #[cfg(test)]
        pub(crate) fn from_config(config: &AppConfig) -> Self {
            Self::build(config, AppIconSource::from_binding)
        }

        pub(crate) fn from_live_config(
            config: &AppConfig,
            resolver: &BindingResolver,
            sys: &dyn WindowSystem,
            status_snapshot: Option<&WindowSnapshot>,
        ) -> Self {
            let mut state = None;
            let mut resolved = HashMap::new();
            let icons = Self::build(config, |binding| {
                resolved
                    .entry(binding.id.as_str())
                    .or_insert_with(|| {
                        AppIconSource::for_display(binding, || {
                            let (resolver, windows, monitor_ids) = state.get_or_insert_with(|| {
                                let monitors = sys.monitors();
                                let windows =
                                    sys.enumerate_windows_for_matching_with_monitors(&monitors);
                                let monitor_ids = monitors
                                    .into_iter()
                                    .map(|m| m.monitor_id)
                                    .collect::<Vec<_>>();
                                (resolver.clone(), windows, monitor_ids)
                            });
                            resolve_icon_window(binding, resolver, windows.as_deref()?, monitor_ids)
                        })
                    })
                    .clone()
            });
            if let (Some(snapshot), Some((_, windows, _))) = (status_snapshot, state) {
                let _ = snapshot.set(windows);
            }
            icons
        }

        fn sources(&self) -> impl Iterator<Item = &AppIconSource> {
            self.scenes
                .values()
                .chain(self.variants.values().flat_map(HashMap::values))
        }

        pub(crate) fn tracks_live_apps(&self) -> bool {
            self.sources().any(|source| match source {
                AppIconSource::Window { .. } => true,
                AppIconSource::Executable(exe) => lion_fx_launcher(exe).is_some(),
                AppIconSource::Packaged { .. } => false,
            })
        }

        pub(crate) fn live_sources_may_have_changed(&self) -> bool {
            if !self.tracks_live_apps() {
                return false;
            }
            unsafe {
                // Avoid a full window snapshot for unrelated foreground and minimize events.
                let mut class = [0; 16];
                let len = GetClassNameW(GetForegroundWindow(), &mut class).max(0) as usize;
                class[..len]
                    .iter()
                    .copied()
                    .eq("SunAwtFrame".encode_utf16())
                    || self.sources().any(|source| {
                        matches!(source, AppIconSource::Window { hwnd, pid, process_start_time, .. }
                            if !window_identity_is_current(*hwnd, *pid, *process_start_time))
                    })
            }
        }

        fn build<'a>(
            config: &'a AppConfig,
            mut source_for: impl FnMut(&'a WindowBinding) -> Option<AppIconSource>,
        ) -> Self {
            let mut icons = Self::default();
            for scene in &config.scenes {
                let mut source = |variant_id| {
                    representative_binding(scene, variant_id, &config.bindings)
                        .and_then(&mut source_for)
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
        images: HashMap<(AppIconSource, i32), CachedIcon>,
        /// While handling a drag, even an expired entry is preferable to
        /// blocking the input thread on WM_GETICON or a shell extension.
        pub(crate) cache_only: bool,
    }

    struct CachedIcon {
        image: Option<AppImage>,
        retry_after: Option<Instant>,
    }

    impl AppIconCache {
        pub(crate) unsafe fn draw(
            &mut self,
            graphics: *mut GpGraphics,
            source: Option<&AppIconSource>,
            square: RectF,
        ) -> bool {
            let Some(source) = source else { return false };
            self.image(source, square.Width.ceil() as i32)
                .is_some_and(|image| {
                    let mut width = 0;
                    let mut height = 0;
                    if GdipGetImageWidth(image.bitmap, &mut width) != GpOk
                        || GdipGetImageHeight(image.bitmap, &mut height) != GpOk
                        || width == 0
                        || height == 0
                    {
                        return false;
                    }
                    let scale = (square.Width / width as f32).min(square.Height / height as f32);
                    let width = width as f32 * scale;
                    let height = height as f32 * scale;
                    let x = square.X + (square.Width - width) / 2.0;
                    let y = square.Y + (square.Height - height) / 2.0;
                    GdipDrawImageRect(graphics, image.bitmap, x, y, width, height) == GpOk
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
            // Reuse larger sources across nearby display sizes and let the renderer downsample.
            let source_size = (size.clamp(1, 128) as u32 * 2).next_power_of_two().max(48) as i32;
            let mut source = source.clone();
            if self.cache_only {
                return self.images.get(&(source, source_size))?.image.as_ref();
            }
            if let AppIconSource::Window {
                hwnd,
                pid,
                process_start_time,
                exe,
            } = &source
            {
                if !window_identity_is_current(*hwnd, *pid, *process_start_time) {
                    source = AppIconSource::Executable(exe.clone());
                }
            }
            let key = (source, source_size);
            if self.images.len() >= 128 && !self.images.contains_key(&key) {
                self.images.clear();
            }
            let load = |source: &AppIconSource| {
                let live_image = if let AppIconSource::Window {
                    hwnd,
                    pid,
                    process_start_time,
                    ..
                } = source
                {
                    window_image(*hwnd, *pid, *process_start_time)
                } else {
                    None
                };
                let retry_live =
                    live_image.is_none() && matches!(source, AppIconSource::Window { .. });
                let image = live_image.or_else(|| load_bitmap(source, source_size));
                CachedIcon {
                    retry_after: (retry_live || image.is_none())
                        .then(|| Instant::now() + Duration::from_secs(15)),
                    image,
                }
            };
            let cached = match self.images.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    if entry
                        .get()
                        .retry_after
                        .is_some_and(|at| Instant::now() >= at)
                    {
                        let next = load(&entry.key().0);
                        entry.insert(next);
                    }
                    entry.into_mut()
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let cached = load(&entry.key().0);
                    entry.insert(cached)
                }
            };
            cached.image.as_ref()
        }
    }

    struct AppImage {
        bitmap: *mut GpImage,
        // GdipCreateBitmapFromScan0 borrows the pixels for the bitmap's lifetime.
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
        match source {
            AppIconSource::Executable(exe) | AppIconSource::Window { exe, .. } => {
                executable_image(exe, size)
            }
            AppIconSource::Packaged { aumid, exe } => {
                packaged_image(aumid, size).or_else(|| executable_image(exe.as_deref()?, size))
            }
        }
    }

    unsafe fn window_identity_is_current(hwnd: u64, pid: u32, start_time: u64) -> bool {
        let hwnd = HWND(hwnd as usize as *mut _);
        let mut actual_pid = 0;
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut actual_pid));
        if start_time == 0 || thread == 0 || actual_pid != pid {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let valid = process_start_time(process) == Some(start_time);
        let _ = CloseHandle(process);
        valid
            && GetWindowThreadProcessId(hwnd, Some(&mut actual_pid)) == thread
            && actual_pid == pid
    }

    unsafe fn window_image(hwnd: u64, pid: u32, start_time: u64) -> Option<AppImage> {
        for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut result = 0;
            if SendMessageTimeoutW(
                HWND(hwnd as usize as *mut _),
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                40,
                Some(&mut result),
            )
            .0 == 0
            {
                return None;
            }
            if result == 0 {
                continue;
            }
            if !window_identity_is_current(hwnd, pid, start_time) {
                return None;
            }
            let icon = CopyIcon(HICON(result as *mut _)).ok()?;
            let image = copy_icon(icon);
            let _ = DestroyIcon(icon);
            return image;
        }
        None
    }

    unsafe fn executable_image(exe: &str, size: i32) -> Option<AppImage> {
        if !std::path::Path::new(exe).is_absolute() || exe.contains('\0') {
            return None;
        }
        let package_image = windowsapps_executable(exe).and_then(|package| {
            let _apartment = ShellApartment::init()?;
            let installed = packaged::installed_app(exe, package)?;
            installed
                .aumid
                .as_deref()
                .and_then(|aumid| shell_image(aumid, size))
                .or_else(|| extract_executable_image(&HSTRING::from(installed.exe), size))
        });
        if package_image.is_some() {
            return package_image;
        }
        // LION FX C2 runs its windows in a bundled JRE. Its installed launcher bears the app icon.
        if let Some(launcher) = lion_fx_launcher(exe).filter(|path| path.is_file()) {
            let image = extract_executable_image(&HSTRING::from(launcher.as_os_str()), size);
            if image.is_some() {
                return image;
            }
        }
        extract_executable_image(&HSTRING::from(exe), size)
    }

    unsafe fn extract_executable_image(exe: &HSTRING, size: i32) -> Option<AppImage> {
        let mut icon = HICON::default();
        let _ = SHDefExtractIconW(exe, 0, 0, Some(&mut icon), None, size as u32);
        if icon.0.is_null() {
            return None;
        }
        let image = copy_icon(icon);
        let _ = DestroyIcon(icon);
        image
    }

    unsafe fn copy_icon(icon: HICON) -> Option<AppImage> {
        let mut info = ICONINFO::default();
        if GetIconInfo(icon, &mut info).is_ok() {
            // GDI+ conversion can reduce a 32-bit icon's alpha to a binary mask.
            let image = copy_bitmap(info.hbmColor);
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            if image.is_some() {
                return image;
            }
        }

        // Older icons carry transparency in the mask instead of the color bitmap.
        let mut bitmap = null_mut();
        let status = GdipCreateBitmapFromHICON(icon, &mut bitmap);
        (status == GpOk && !bitmap.is_null()).then(|| AppImage {
            bitmap: bitmap.cast(),
            _pixels: None,
        })
    }

    unsafe fn packaged_image(aumid: &str, size: i32) -> Option<AppImage> {
        let _apartment = ShellApartment::init()?;
        shell_image(aumid, size)
    }

    struct ShellApartment(bool);

    impl ShellApartment {
        unsafe fn init() -> Option<Self> {
            let result = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            (result.is_ok() || result == RPC_E_CHANGED_MODE).then_some(Self(result.is_ok()))
        }
    }

    impl Drop for ShellApartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe fn shell_image(aumid: &str, size: i32) -> Option<AppImage> {
        if aumid.contains(['\\', '/', ':', '\0']) {
            return None;
        }
        let path = HSTRING::from(format!(r"shell:AppsFolder\{aumid}"));
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
        let bitmap = factory
            .GetImage(
                SIZE { cx: size, cy: size },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let image = copy_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        image
    }

    unsafe fn copy_bitmap(bitmap: HBITMAP) -> Option<AppImage> {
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
        if width <= 0 || height <= 0 || details.bmBitsPixel != 32 {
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
        if rows != height || !pixels.chunks_exact(4).any(|pixel| pixel[3] != 0) {
            return None;
        }
        // Preserve the original straight BGRA channels for drawing and PNG encoding.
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
        use windows::Win32::Graphics::GdiPlus::GdipBitmapGetPixel;

        #[test]
        fn drag_paint_neither_loads_nor_retries_icon_sources() {
            let _gdiplus = GdiplusContext::init();
            let source = AppIconSource::Executable(
                std::env::current_exe().unwrap().to_string_lossy().into_owned(),
            );
            let mut cache = AppIconCache {
                cache_only: true,
                ..Default::default()
            };
            assert!(unsafe { cache.image(&source, 26) }.is_none());
            assert!(cache.images.is_empty());
            cache.cache_only = false;
            assert!(unsafe { cache.image(&source, 26) }.is_some());
            let expired = Instant::now();
            cache.images.values_mut().next().unwrap().retry_after = Some(expired);
            cache.cache_only = true;
            assert!(unsafe { cache.image(&source, 26) }.is_some());
            assert_eq!(cache.images.values().next().unwrap().retry_after, Some(expired));
        }

        #[test]
        fn app_icon_keeps_the_larger_source_and_its_partial_alpha() {
            let _gdiplus = GdiplusContext::init();
            let source = AppIconSource::Executable(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("logo/icon.ico")
                    .to_str()
                    .unwrap()
                    .into(),
            );
            let mut cache = AppIconCache::default();
            let image = unsafe { cache.image(&source, 26) }.expect("Kiri app icon");
            let mut width = 0;
            let mut height = 0;
            unsafe {
                assert_eq!(GdipGetImageWidth(image.bitmap, &mut width), GpOk);
                assert_eq!(GdipGetImageHeight(image.bitmap, &mut height), GpOk);
                assert!(width >= 52 && height >= 52);
                assert!((0..height as i32).any(|y| (0..width as i32).any(|x| {
                    let mut pixel = 0;
                    GdipBitmapGetPixel(image.bitmap.cast(), x, y, &mut pixel) == GpOk
                        && (1..255).contains(&(pixel >> 24))
                })));
            }
        }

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
pub(crate) use native::{resolve_icon_window, AppIconCache, LauncherIcons};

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
