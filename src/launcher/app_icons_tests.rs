use super::{AppIconCache, AppIconSource, LauncherIcons};
use crate::config::{AppConfig, TitleRule};
use crate::launcher::paint::GdiplusContext;
use crate::platform::{fake::FakeWindowSystem, WindowInstance};
use crate::scenes::bindings::{windowsapps_executable, BindingResolver};
use std::{fs, path::Path};

fn icon_png(cache: &mut AppIconCache, source: &AppIconSource) -> Vec<u8> {
    let stream = cache.png_stream(source, 32).expect("PNG icon stream");
    let mut png = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let mut read = 0;
        unsafe {
            stream.Read(
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                Some(&mut read),
            )
        }
        .ok()
        .unwrap();
        if read == 0 {
            return png;
        }
        png.extend_from_slice(&buffer[..read as usize]);
    }
}

fn executable(path: &Path) -> AppIconSource {
    AppIconSource::Executable(path.to_str().unwrap().to_owned())
}

#[test]
fn versioned_package_path_keeps_the_manifest_executable() {
    let package = windowsapps_executable(
        r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1123.13983.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe",
    )
    .expect("versioned WindowsApps path");
    assert_eq!(
        package.package_full_name,
        "OpenAI.Codex_26.1123.13983.0_x64__2p2nqsd0c76g0"
    );
    assert_eq!(package.relative_exe, r"app\ChatGPT.exe");
}

#[test]
fn lion_fx_scene_uses_the_registered_quick_order_window() {
    let mut config = AppConfig::default();
    let mut system = FakeWindowSystem::default();
    let monitor = &system.monitors[0];
    let exe = r"C:\Apps\LIONFX_C2\jre\bin\javaw.exe";
    let binding = &mut config.bindings[0];
    binding.enabled = true;
    binding.match_rule.exe_path = exe.into();
    binding.match_rule.window_class = "SunAwtFrame".into();
    binding.match_rule.title_rule = TitleRule::contains("クイック注文");
    binding.match_rule.monitor_id = Some(monitor.monitor_id.clone());
    let main_window = WindowInstance {
        hwnd: 100,
        pid: 20,
        process_start_time: 21,
        exe_path: exe.into(),
        window_class: "SunAwtFrame".into(),
        title: "LION FX C2".into(),
        aumid: None,
        monitor_id: monitor.monitor_id.clone(),
        is_visible: true,
        is_iconic: false,
        is_topmost: false,
        is_enabled: true,
        is_hung: false,
        is_maximized: false,
        has_taskbar_button: true,
        is_elevated: false,
        normal_rect: monitor.monitor_rect,
        window_rect: monitor.monitor_rect,
        z_order: 0,
    };
    let quick_order = WindowInstance {
        hwnd: 200,
        title: "クイック注文".into(),
        ..main_window.clone()
    };
    system.add_window(main_window);
    system.add_window(quick_order);

    let resolver = BindingResolver::default();
    let scene = config.scene("trade").unwrap();
    let icons = LauncherIcons::from_live_config(&config, &resolver, &system, None);
    assert_eq!(
        icons.for_scene(scene),
        Some(&AppIconSource::Window {
            hwnd: 200,
            pid: 20,
            process_start_time: 21,
            exe: exe.into(),
        })
    );
    system.windows.retain(|window| window.hwnd != 200);
    let icons = LauncherIcons::from_live_config(&config, &resolver, &system, None);
    assert_eq!(
        icons.for_scene(scene),
        Some(&AppIconSource::Executable(exe.into()))
    );
}

#[test]
fn lion_fx_java_binding_uses_its_launcher_icon_when_available() {
    let _gdiplus = GdiplusContext::init();
    let fixture = std::env::temp_dir().join(format!(
        "kiri_icon_test_{}_{}",
        std::process::id(),
        crate::diagnostics::current_unix_ms()
    ));
    let platform = fixture.join("LIONFX_C2");
    let java_bin = platform.join("jre").join("bin");
    fs::create_dir_all(&java_bin).unwrap();
    let launcher = platform.join("runrich.exe");
    let javaw = java_bin.join("javaw.exe");
    let branded = std::env::current_exe().unwrap();
    let explorer = std::env::var_os("SystemRoot").unwrap();
    let explorer = Path::new(&explorer).join("explorer.exe");
    fs::copy(&branded, &launcher).unwrap();
    fs::copy(&explorer, &javaw).unwrap();

    let mut binding = AppConfig::default().bindings.remove(0);
    binding.match_rule.exe_path = javaw.to_str().unwrap().to_owned();
    binding.match_rule.window_class = "SunAwtFrame".into();
    binding.match_rule.title_rule = TitleRule::contains("クイック注文");
    let source = AppIconSource::from_binding(&binding).unwrap();
    let mut cache = AppIconCache::default();
    let branded_icon = icon_png(&mut cache, &executable(&branded));
    let bundled_icon = icon_png(&mut cache, &source);
    fs::remove_file(&launcher).unwrap();
    let mut cache = AppIconCache::default();
    let runtime_icon = icon_png(&mut cache, &executable(&explorer));
    let fallback_icon = icon_png(&mut cache, &source);

    fs::remove_file(javaw).unwrap();
    fs::remove_dir(java_bin).unwrap();
    fs::remove_dir(platform.join("jre")).unwrap();
    fs::remove_dir(platform).unwrap();
    fs::remove_dir(fixture).unwrap();

    assert_ne!(branded_icon, runtime_icon);
    assert_eq!(bundled_icon, branded_icon);
    assert_eq!(fallback_icon, runtime_icon);
}

#[test]
fn representative_window_icon_takes_priority_and_stale_identity_uses_executable() {
    use crate::launcher::paint::KIRI_APP_ICON_RESOURCE_ID;
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    use windows::Win32::UI::Shell::SHDefExtractIconW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, LoadIconW, RegisterClassW,
        SendMessageW, UnregisterClassW, HICON, ICON_BIG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETICON,
        WNDCLASSW,
    };

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    let _gdiplus = GdiplusContext::init();
    let mut cache = AppIconCache::default();
    let system_root = std::env::var_os("SystemRoot").unwrap();
    let explorer = Path::new(&system_root).join("explorer.exe");
    let current_exe = std::env::current_exe().unwrap();
    let window_icon = icon_png(&mut cache, &executable(&explorer));
    let executable_icon = icon_png(&mut cache, &executable(&current_exe));
    assert_ne!(window_icon, executable_icon);
    unsafe {
        let instance = GetModuleHandleW(None).unwrap().into();
        let class_name = w!("KiriAppIconRegressionWindow");
        let class_icon = LoadIconW(
            Some(instance),
            PCWSTR(KIRI_APP_ICON_RESOURCE_ID as usize as *const u16),
        )
        .unwrap();
        assert_ne!(
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hIcon: class_icon,
                lpszClassName: class_name,
                ..Default::default()
            }),
            0
        );
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap();
        let mut icon = HICON::default();
        let _ = SHDefExtractIconW(
            &HSTRING::from(explorer.as_os_str()),
            0,
            0,
            Some(&mut icon),
            None,
            64,
        );
        assert!(!icon.is_invalid());
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(icon.0 as isize)),
        );
        let mut created = FILETIME::default();
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
        .unwrap();
        let start_time =
            (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        let source = |process_start_time| AppIconSource::Window {
            hwnd: hwnd.0 as u64,
            pid: std::process::id(),
            process_start_time,
            exe: current_exe.to_str().unwrap().to_owned(),
        };
        let live = icon_png(&mut cache, &source(start_time));
        let wrong_start_time = icon_png(&mut cache, &source(start_time + 1));
        DestroyWindow(hwnd).unwrap();
        DestroyIcon(icon).unwrap();
        UnregisterClassW(class_name, Some(instance)).unwrap();
        let closed = icon_png(&mut cache, &source(start_time));
        let mut fresh_cache = AppIconCache::default();
        let fresh_cache_fallback = icon_png(&mut fresh_cache, &source(start_time));

        assert_eq!(live, window_icon);
        assert_eq!(wrong_start_time, executable_icon);
        assert_eq!(closed, executable_icon);
        assert_eq!(fresh_cache_fallback, executable_icon);
    }
}
