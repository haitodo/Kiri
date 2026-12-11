//! Fixed-size native host for the on-demand, local settings page.

use super::{
    editor::{app_label, candidate_key, Command, Editor, FileKind, SettingsPage},
    files::{open_file_dialog, save_file_dialog},
};
use crate::app::AppController;
use crate::diagnostics::{log_error, log_info, log_warn};
use crate::launcher::app_icons::AppIconCache;
use crate::launcher::paint::GdiplusContext;
use crate::platform::monitors::dip_to_px;
use crate::platform::windows::apps_use_dark_theme;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::OnceLock,
    time::Instant,
};
use webview2_com::{
    CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, ProcessFailedEventHandler,
    WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use windows::{
    core::{w, Error as WinError, Interface as _, Result as WinResult, HSTRING, PCWSTR, PWSTR},
    Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Win32::Graphics::{
        Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE},
        Gdi::*,
    },
    Win32::System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        LibraryLoader::GetModuleHandleW,
        SystemServices::{SS_CENTER, SS_NOPREFIX},
    },
    Win32::UI::Shell::SHCreateMemStream,
    Win32::UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::ShellExecuteW,
        WindowsAndMessaging::*,
    },
};

pub(crate) const WM_SETTINGS_REQUEST: u32 = WM_APP + 5;
const WM_SETTINGS_START: u32 = WM_APP + 10;
const WM_SETTINGS_FAILED: u32 = WM_APP + 11;
const WM_SETTINGS_CLOSE: u32 = WM_APP + 12;
const TIMER_STARTUP: usize = 1;
const ID_RETRY: usize = 1;
const SETTINGS_STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);
const PAGE: &str = concat!(
    include_str!("ui/head.html"),
    "<style>",
    include_str!("ui/settings.css"),
    "</style></head><body>",
    include_str!("ui/body.html"),
    "<script>",
    include_str!("ui/settings.js"),
    "</script></body></html>",
);
const LOCAL_DOCUMENT: &str = "https://settings.kiri.invalid/";
const LOCAL_BRAND_ICON: &str = "https://settings.kiri.invalid/icon.png";
const LOCAL_APP_ICON: &str = "https://settings.kiri.invalid/app-icon/";

thread_local! {
    // The message carries only the sender HWND; only our WebView callbacks enqueue requests.
    static REQUESTS: RefCell<std::collections::VecDeque<(HWND, Request)>> = const { RefCell::new(std::collections::VecDeque::new()) };
    static ACTIVE: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static NEXT_ATTEMPT: Cell<u32> = const { Cell::new(0) };
}

#[derive(Deserialize)]
struct Request {
    #[serde(rename = "request_id")]
    id: u32,
    #[serde(flatten)]
    command: Command,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_request_keeps_the_binding_and_request_ids_separate() {
        let request: Request = serde_json::from_value(json!({
            "request_id": 7, "action": "share_in_scene", "scene": "code", "id": "terminal",
        }))
        .unwrap();
        assert_eq!(request.id, 7);
        assert!(
            matches!(request.command, Command::ShareInScene { scene, id }
            if scene == "code" && id == "terminal")
        );
    }
}

enum FileAction {
    Import,
    Export,
    OpenFolder,
    Browse(FileKind),
}

struct FileRequest {
    hwnd: HWND,
    id: u32,
    action: FileAction,
}

thread_local! {
    static FILE_REQUEST: RefCell<Option<FileRequest>> = const { RefCell::new(None) };
}

/// Called by the main loop after dispatching the launcher message. Shell dialogs run their
/// own modal loop, so no mutable borrow of the launcher may be held here.
pub(crate) fn run_file_request() {
    let Some(FileRequest { hwnd, id, action }) = FILE_REQUEST.with_borrow_mut(Option::take) else {
        return;
    };
    unsafe {
        let settings_path = crate::config::ConfigManager::default_config_path();
        let json_files = [("設定ファイル (*.json)", "*.json")];
        let path = match action {
            FileAction::Import => open_file_dialog(hwnd, false, &json_files).map_err(file_error),
            FileAction::Export => save_file_dialog(hwnd, "kiri-settings.json", "json", &json_files)
                .map_err(file_error),
            FileAction::Browse(kind) => {
                let images = [("画像ファイル (*.ico;*.png;*.bmp)", "*.ico;*.png;*.bmp")];
                open_file_dialog(
                    hwnd,
                    matches!(kind, FileKind::Folder),
                    if matches!(kind, FileKind::Image) {
                        &images
                    } else {
                        &[]
                    },
                )
                .map_err(file_error)
            }
            FileAction::OpenFolder => {
                let folder = HSTRING::from(
                    settings_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .as_os_str(),
                );
                let result = ShellExecuteW(Some(hwnd), w!("open"), &folder, None, None, SW_SHOWNORMAL);
                if result.0 as isize <= 32 {
                    Err("設定の保存先を開けませんでした。".into())
                } else {
                    Ok(None)
                }
            }
        };
        let Some(window) = SettingsWindow::get(hwnd) else {
            return;
        };
        window.file_pending.set(false);
        let command = match (action, path) {
            (_, Err(error)) => {
                window.post(json!({ "kind": "reply", "id": id, "error": error, "ok": false }));
                return;
            }
            (FileAction::Import, Ok(Some(path))) => Command::ImportPath(path),
            (FileAction::Export, Ok(Some(path))) => Command::ExportPath(path),
            (FileAction::Browse(_), Ok(path)) => {
                window.post(
                    json!({ "kind": "reply", "id": id, "extra": { "path": path }, "ok": true }),
                );
                return;
            }
            (_, Ok(None)) => {
                window.post(json!({ "kind": "reply", "id": id, "ok": true }));
                return;
            }
            (FileAction::OpenFolder, Ok(Some(_))) => unreachable!(),
        };
        enqueue(hwnd, Request { id, command });
    }
}

unsafe fn enqueue(hwnd: HWND, request: Request) {
    if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
        REQUESTS.with_borrow_mut(|requests| {
            requests.push_back((hwnd, request));
            if PostMessageW(
                Some(owner),
                WM_SETTINGS_REQUEST,
                WPARAM(hwnd.0 as usize),
                LPARAM(0),
            )
            .is_err()
            {
                requests.pop_back();
            }
        });
    }
}

pub struct SettingsWindow {
    hwnd: HWND,
    loading_label: HWND,
    retry: HWND,
    icon_small: Cell<HICON>,
    icon_big: Cell<HICON>,
    editor: RefCell<Option<Editor>>,
    app_icons: RefCell<AppIconCache>,
    _gdiplus: GdiplusContext,
    page: Cell<SettingsPage>,
    palette: Cell<SettingsPalette>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    initializing: Cell<bool>,
    attempt: Cell<u32>,
    opened_at: Cell<Instant>,
    file_pending: Cell<bool>,
    _apartment: Apartment,
}

unsafe fn create_and_apply_window_icons(hwnd: HWND, dpi: u32) -> (HICON, HICON) {
    let small_px = GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(dip_to_px(16, dpi));
    let big_px = GetSystemMetricsForDpi(SM_CXICON, dpi).max(dip_to_px(32, dpi));
    let icon_small = crate::launcher::paint::create_kiri_hicon(small_px).unwrap_or_default();
    let icon_big = crate::launcher::paint::create_kiri_hicon(big_px).unwrap_or_default();
    let _ = SendMessageW(
        hwnd,
        WM_SETICON,
        Some(WPARAM(ICON_SMALL as usize)),
        Some(LPARAM(icon_small.0 as isize)),
    );
    let _ = SendMessageW(
        hwnd,
        WM_SETICON,
        Some(WPARAM(ICON_BIG as usize)),
        Some(LPARAM(icon_big.0 as isize)),
    );
    (icon_small, icon_big)
}

pub(crate) enum LauncherChange {
    None,
    SceneState,
    SavedSettings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SettingsPalette {
    background: COLORREF,
    text: COLORREF,
    dark_title_bar: bool,
    high_contrast: bool,
}

impl SettingsPalette {
    unsafe fn system(dark: bool) -> Self {
        let size = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        let mut contrast = HIGHCONTRASTW {
            cbSize: size,
            ..Default::default()
        };
        let high_contrast = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size,
            Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        if high_contrast {
            Self {
                background: COLORREF(GetSysColor(COLOR_WINDOW)),
                text: COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
                dark_title_bar: false,
                high_contrast: true,
            }
        } else if dark {
            // Match --bg-chrome (#151517) and --text (#f3f3f6) in settings.css. COLORREF is BGR.
            Self {
                background: COLORREF(0x17_15_15),
                text: COLORREF(0xf6_f3_f3),
                dark_title_bar: true,
                high_contrast: false,
            }
        } else {
            // Match --bg-chrome (#f2f2f5) and --text (#18181b) in settings.css. COLORREF is BGR.
            Self {
                background: COLORREF(0xf5_f2_f2),
                text: COLORREF(0x1b_18_18),
                dark_title_bar: false,
                high_contrast: false,
            }
        }
    }

    fn web_background(self) -> COREWEBVIEW2_COLOR {
        let [r, g, b, _] = self.background.0.to_le_bytes();
        COREWEBVIEW2_COLOR {
            A: 255,
            R: r,
            G: g,
            B: b,
        }
    }

    unsafe fn brush(self, dc: HDC) -> HBRUSH {
        let _ = SetDCBrushColor(dc, self.background);
        HBRUSH(GetStockObject(DC_BRUSH).0)
    }

    unsafe fn apply_title_bar(self, hwnd: HWND) {
        let dark = i32::from(self.dark_title_bar);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of_val(&dark) as u32,
        );
        // Blend Windows 11 caption bar seamlessly with the chrome sidebar background.
        let caption = if self.high_contrast {
            0xFFFF_FFFFu32 // DWMWA_COLOR_DEFAULT
        } else {
            self.background.0
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption as *const u32).cast(),
            std::mem::size_of_val(&caption) as u32,
        );
    }

    unsafe fn apply_web_background(self, controller: &ICoreWebView2Controller) {
        if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
            let _ = controller.SetDefaultBackgroundColor(self.web_background());
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

impl SettingsWindow {
    pub(crate) unsafe fn show_hotkey_conflicts(hwnd: HWND, names: &[String]) {
        if !names.is_empty() {
            if let Some(window) = Self::get(hwnd) {
                window.post(json!({ "kind": "warning", "message": format!(
                    "設定は保存しましたが、次のシーンのキーを Windows に登録できませんでした：{}", names.join("、")
                ) }));
            }
        }
    }

    pub fn show(owner: HWND, page: SettingsPage) -> Result<(), String> {
        unsafe {
            let existing = ACTIVE.with(Cell::get);
            if !existing.0.is_null() {
                let hwnd = existing;
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                if let Some(window) = Self::get(hwnd) {
                    window.page.set(page);
                    window.post(json!({ "kind": "page", "page": page.id() }));
                }
                return Ok(());
            }

            let opened_at = Instant::now();
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(|e| e.to_string())?;
            let apartment = Apartment;
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = w!("KiriSettingsWindowClass");
            static REGISTERED: OnceLock<bool> = OnceLock::new();
            if !*REGISTERED.get_or_init(|| {
                let class_icon = LoadIconW(
                    Some(instance.into()),
                    PCWSTR(crate::launcher::paint::KIRI_APP_ICON_RESOURCE_ID as usize as *const u16),
                )
                .unwrap_or_default();
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: instance.into(),
                    hIcon: class_icon,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: class,
                    ..Default::default()
                }) != 0
            }) {
                return Err("設定ウィンドウを登録できませんでした。".into());
            }
            let last_monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
            let area = work_area(last_monitor).unwrap_or(RECT {
                left: 0,
                top: 0,
                right: 1024,
                bottom: 768,
            });
            let dpi = GetDpiForWindow(owner).max(96);
            let (width, height) = window_size(dpi, area);
            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                class,
                w!("Kiri 設定"),
                SETTINGS_STYLE,
                area.left + (area.right - area.left - width) / 2,
                area.top + (area.bottom - area.top - height) / 2,
                width,
                height,
                Some(owner),
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            let loading_label = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("設定を読み込んでいます…"),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_CENTER.0 | SS_NOPREFIX.0),
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                Some(instance.into()),
                None,
            )
            .unwrap_or_default();
            let retry = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                w!("再試行"),
                WS_CHILD | WS_TABSTOP,
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(ID_RETRY as *mut _)),
                Some(instance.into()),
                None,
            )
            .unwrap_or_default();
            for child in [loading_label, retry] {
                let _ = SendMessageW(
                    child,
                    WM_SETFONT,
                    Some(WPARAM(GetStockObject(DEFAULT_GUI_FONT).0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            let window_dpi = GetDpiForWindow(hwnd).max(dpi);
            let (icon_small, icon_big) = create_and_apply_window_icons(hwnd, window_dpi);
            let rounding = 2u32; // DWMWCP_ROUND
            let _ = DwmSetWindowAttribute(
                hwnd,
                windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE,
                (&rounding as *const u32).cast(),
                4,
            );
            let palette = SettingsPalette::system(apps_use_dark_theme());
            palette.apply_title_bar(hwnd);
            let window = Box::new(Self {
                hwnd,
                loading_label,
                retry,
                icon_small: Cell::new(icon_small),
                icon_big: Cell::new(icon_big),
                editor: RefCell::new(None),
                app_icons: RefCell::new(AppIconCache::default()),
                _gdiplus: GdiplusContext::init(),
                page: Cell::new(page),
                palette: Cell::new(palette),
                controller: RefCell::new(None),
                initializing: Cell::new(false),
                attempt: Cell::new(0),
                opened_at: Cell::new(opened_at),
                file_pending: Cell::new(false),
                _apartment: apartment,
            });
            window.layout();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(window) as isize);
            ACTIVE.with(|active| active.set(hwnd));
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            // Paint the native placeholder before starting the browser or enumerating windows.
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
            );
            if PostMessageW(Some(hwnd), WM_SETTINGS_START, WPARAM(0), LPARAM(0)).is_err() {
                let _ = DestroyWindow(hwnd);
                return Err("設定画面を読み込めませんでした。".into());
            }
        }
        Ok(())
    }

    unsafe fn get<'a>(hwnd: HWND) -> Option<&'a Self> {
        (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Self).as_ref()
    }

    unsafe fn begin_webview(&self) {
        if self.initializing.get() || self.controller.borrow().is_some() {
            return;
        }
        self.initializing.set(true);
        let attempt = NEXT_ATTEMPT.with(|counter| {
            let next = counter.get().wrapping_add(1);
            counter.set(next);
            next
        });
        self.attempt.set(attempt);
        let hwnd = self.hwnd;
        if IsWindowVisible(self.retry).as_bool() {
            let _ = SetWindowTextW(self.loading_label, w!("設定を読み込んでいます…"));
            let _ = ShowWindow(self.retry, SW_HIDE);
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
            );
        }
        let _ = SetTimer(Some(hwnd), TIMER_STARTUP, 15_000, None);
        let profile = CoTaskMemPWSTR::from(
            crate::diagnostics::default_app_data_dir()
                .join("SettingsWebView")
                .to_string_lossy()
                .as_ref(),
        );
        let options: ICoreWebView2EnvironmentOptions =
            CoreWebView2EnvironmentOptions::default().into();
        // The page is entirely bundled; it never needs browser background services.
        let flags = CoTaskMemPWSTR::from(
            "--disable-background-networking --disable-sync --disable-component-update",
        );
        let _ = options.SetAdditionalBrowserArguments(*flags.as_ref().as_pcwstr());
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, environment| {
                if !Self::get(hwnd)
                    .is_some_and(|w| w.initializing.get() && w.attempt.get() == attempt)
                {
                    return Ok(());
                }
                guarded(hwnd, attempt, || {
                    result?;
                    log_info("settings", "Settings browser environment initialized");
                    if let Some((window, environment)) = Self::get(hwnd).zip(environment) {
                        if !window.initializing.get() {
                            return Ok(());
                        }
                        let env = environment.cast::<ICoreWebView2Environment10>()?;
                        let opts = env.CreateCoreWebView2ControllerOptions()?;
                        opts.SetIsInPrivateModeEnabled(true)?;
                        // Set the color at creation when supported, before the controller can paint.
                        if let Ok(options) = opts.cast::<ICoreWebView2ControllerOptions3>() {
                            let _ = options
                                .SetDefaultBackgroundColor(window.palette.get().web_background());
                        }
                        env.CreateCoreWebView2ControllerWithOptions(
                            hwnd,
                            &opts,
                            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                                move |result, controller| {
                                    if !Self::get(hwnd).is_some_and(|w| {
                                        w.initializing.get() && w.attempt.get() == attempt
                                    }) {
                                        if let Some(controller) = controller {
                                            let _ = controller.Close();
                                        }
                                        return Ok(());
                                    }
                                    guarded(hwnd, attempt, || {
                                        result?;
                                        if let Some((window, controller)) =
                                            Self::get(hwnd).zip(controller)
                                        {
                                            log_info(
                                                "settings",
                                                "Settings browser controller initialized",
                                            );
                                            window
                                                .attach(controller.clone(), &environment)
                                                .inspect_err(|_| {
                                                    if window.controller.borrow().is_none() {
                                                        let _ = controller.Close();
                                                    }
                                                })?;
                                        }
                                        Ok(())
                                    });
                                    Ok(())
                                },
                            )),
                        )?;
                    }
                    Ok(())
                });
                Ok(())
            },
        ));
        if let Err(error) = CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            *profile.as_ref().as_pcwstr(),
            &options,
            &handler,
        ) {
            log_warn(
                "settings",
                &format!("WebView2 initialization failed: {error}"),
            );
            self.failed();
        } else if self.editor.borrow().is_none() {
            // The browser starts asynchronously. Prepare the data on the launcher thread while it starts.
            enqueue(
                hwnd,
                Request {
                    id: 0,
                    command: Command::Prepare,
                },
            );
        }
    }

    unsafe fn attach(
        &self,
        controller: ICoreWebView2Controller,
        environment: &ICoreWebView2Environment,
    ) -> WinResult<()> {
        controller.SetIsVisible(false)?;
        self.palette.get().apply_web_background(&controller);
        let view = controller.CoreWebView2()?;
        let settings = view.Settings()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        controller
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;

        let mut token = 0;
        // Serve the bundled page directly from memory. No loopback server or network requests.
        let environment = environment.clone();
        let icon_owner = self.hwnd;
        view.AddWebResourceRequestedFilter(
            w!("*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                let uri = CoTaskMemPWSTR::from(uri).to_string();
                let app_icon = uri.strip_prefix(LOCAL_APP_ICON).and_then(|path| {
                    let index = path.split('?').next()?.parse().ok()?;
                    let window = Self::get(icon_owner)?;
                    let icon = window.editor.try_borrow().ok()?.as_ref()?.representative_icon(index)?;
                    // Match the 17 CSS-pixel artwork at this window's DPI.
                    let size = (17 * GetDpiForWindow(window.hwnd).max(96)).div_ceil(96);
                    window.app_icons.try_borrow_mut().ok()?.png_stream(&icon, size as i32)
                });
                let response = if let Some(stream) = app_icon {
                    environment.CreateWebResourceResponse(
                        &stream,
                        200,
                        w!("OK"),
                        w!("Content-Type: image/png\r\nCache-Control: no-store"),
                    )?
                } else if uri == LOCAL_DOCUMENT {
                    let stream = SHCreateMemStream(Some(PAGE.as_bytes()))
                        .ok_or_else(WinError::from_thread)?;
                    environment.CreateWebResourceResponse(
                        &stream,
                        200,
                        w!("OK"),
                        w!(
                            "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store"
                        ),
                    )?
                } else if uri == LOCAL_BRAND_ICON {
                    let stream = SHCreateMemStream(Some(crate::launcher::paint::kiri_brand_png_bytes()))
                        .ok_or_else(WinError::from_thread)?;
                    environment.CreateWebResourceResponse(
                        &stream,
                        200,
                        w!("OK"),
                        w!("Content-Type: image/png\r\nCache-Control: no-store"),
                    )?
                } else {
                    environment.CreateWebResourceResponse(
                        None,
                        404,
                        w!("Not found"),
                        PCWSTR::null(),
                    )?
                };
                args.SetResponse(&response)
            })),
            &mut token,
        )?;
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    if CoTaskMemPWSTR::from(uri).to_string() != LOCAL_DOCUMENT {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        let hwnd = self.hwnd;
        let self_attempt = self.attempt.get();
        view.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                        || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    {
                        let _ = PostMessageW(
                            Some(hwnd),
                            WM_SETTINGS_FAILED,
                            WPARAM(self_attempt as usize),
                            LPARAM(0),
                        );
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                guarded(hwnd, self_attempt, || {
                    if !Self::get(hwnd).is_some_and(|w| {
                        w.attempt.get() == self_attempt && w.controller.borrow().is_some()
                    }) {
                        return Ok(());
                    }
                    let Some(args) = args else { return Ok(()) };
                    let mut source = PWSTR::null();
                    args.Source(&mut source)?;
                    let source = CoTaskMemPWSTR::from(source).to_string();
                    if source != LOCAL_DOCUMENT {
                        log_warn(
                            "settings",
                            "Ignored a message from outside the settings document",
                        );
                        return Ok(());
                    }
                    let mut message = PWSTR::null();
                    args.WebMessageAsJson(&mut message)?;
                    let message = CoTaskMemPWSTR::from(message).to_string();
                    if message.len() > 256 * 1024 {
                        return Ok(());
                    }
                    if let Ok(request) = serde_json::from_str::<Request>(&message) {
                        enqueue(hwnd, request);
                    } else {
                        log_warn("settings", "Ignored an invalid settings request");
                    }
                    Ok(())
                });
                Ok(())
            })),
            &mut token,
        )?;

        *self.controller.borrow_mut() = Some(controller);
        self.layout();
        let url = CoTaskMemPWSTR::from(LOCAL_DOCUMENT);
        view.Navigate(*url.as_ref().as_pcwstr())?;
        Ok(())
    }

    unsafe fn apply_appearance(&self, dark: bool) {
        let palette = SettingsPalette::system(dark);
        if self.palette.replace(palette) != palette {
            palette.apply_title_bar(self.hwnd);
            if let Some(controller) = &*self.controller.borrow() {
                palette.apply_web_background(controller);
            }
            let _ = RedrawWindow(Some(self.hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }

    unsafe fn reveal(&self, dark: bool) {
        if !self.initializing.get() || self.editor.borrow().is_none() {
            return;
        }
        let Some(controller) = self.controller.borrow().clone() else {
            return;
        };
        self.apply_appearance(dark);
        if let Err(error) = controller.SetIsVisible(true) {
            log_warn(
                "settings",
                &format!("Could not show the settings page: {error}"),
            );
            self.failed();
            return;
        }
        self.initializing.set(false);
        let _ = KillTimer(Some(self.hwnd), TIMER_STARTUP);
        let _ = ShowWindow(self.loading_label, SW_HIDE);
        if GetForegroundWindow() == self.hwnd {
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
        log_info(
            "settings",
            &format!(
                "Settings page ready ({} ms from open)",
                self.opened_at.get().elapsed().as_millis(),
            ),
        );
    }

    unsafe fn layout(&self) {
        let mut area = RECT::default();
        let _ = GetClientRect(self.hwnd, &mut area);
        if let Some(controller) = &*self.controller.borrow() {
            let _ = controller.SetBounds(RECT {
                left: 0,
                top: 0,
                right: area.right,
                bottom: area.bottom,
            });
        }
        let dpi = GetDpiForWindow(self.hwnd).max(96);
        let pad = dip_to_px(24, dpi);
        let retry_width = dip_to_px(120, dpi);
        let center = area.bottom / 2;
        let _ = MoveWindow(
            self.loading_label,
            pad,
            center - dip_to_px(48, dpi),
            (area.right - 2 * pad).max(0),
            dip_to_px(75, dpi),
            true,
        );
        let _ = MoveWindow(
            self.retry,
            ((area.right - retry_width) / 2).max(0),
            center + dip_to_px(35, dpi),
            retry_width,
            dip_to_px(34, dpi),
            true,
        );
    }

    unsafe fn failed(&self) {
        let _ = KillTimer(Some(self.hwnd), TIMER_STARTUP);
        self.initializing.set(false);
        REQUESTS.with_borrow_mut(|requests| requests.retain(|(sender, _)| *sender != self.hwnd));
        let controller = self.controller.borrow_mut().take();
        if let Some(controller) = controller {
            let _ = controller.Close();
        }
        let _ = SetWindowTextW(self.loading_label, w!("設定画面を読み込めませんでした。\nMicrosoft Edge WebView2 ランタイムが利用できることを確認し、再試行してください。"));
        let _ = ShowWindow(self.loading_label, SW_SHOW);
        let _ = ShowWindow(self.retry, SW_SHOW);
        if GetForegroundWindow() == self.hwnd {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.retry));
        }
        self.layout();
        let _ = RedrawWindow(Some(self.hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
    }

    fn post(&self, message: Value) {
        if let Some(controller) = &*self.controller.borrow() {
            let message = CoTaskMemPWSTR::from(message.to_string().as_str());
            unsafe {
                if let Ok(view) = controller.CoreWebView2() {
                    let _ = view.PostWebMessageAsJson(*message.as_ref().as_pcwstr());
                }
            }
        }
    }

    /// Report only changes to the running launcher. Editing a settings draft is local to the editor.
    pub(crate) unsafe fn dispatch(
        hwnd: HWND,
        owner: HWND,
        app: &mut AppController,
    ) -> LauncherChange {
        let Some(request) = REQUESTS.with_borrow_mut(|requests| {
            let index = requests.iter().position(|(sender, _)| *sender == hwnd)?;
            requests.remove(index).map(|(_, request)| request)
        }) else {
            return LauncherChange::None;
        };
        if !GetWindow(hwnd, GW_OWNER).is_ok_and(|window| window == owner) {
            return LauncherChange::None;
        }
        let Some(window) = Self::get(hwnd) else {
            return LauncherChange::None;
        };
        let Request { id, command } = request;
        match command {
            Command::Prepare => {
                if window.initializing.get() {
                    window
                        .editor
                        .borrow_mut()
                        .get_or_insert_with(|| Editor::new(app));
                }
                return LauncherChange::None;
            }
            Command::Rendered { dark } => {
                window.reveal(dark);
                return LauncherChange::None;
            }
            Command::StartupFailed => {
                if window.initializing.get() {
                    log_warn("settings", "Could not render the settings page");
                    window.failed();
                }
                return LauncherChange::None;
            }
            Command::Appearance { dark } => {
                window.apply_appearance(dark);
                return LauncherChange::None;
            }
            _ => {}
        }
        if window.controller.borrow().is_none()
            || (window.initializing.get() && !matches!(command, Command::Initialize))
        {
            return LauncherChange::None;
        }
        let read_only = window
            .editor
            .borrow()
            .as_ref()
            .is_some_and(|editor| editor.read_only);
        let file_action = match command {
            Command::Import if !read_only => Some(FileAction::Import),
            Command::Export => Some(FileAction::Export),
            Command::OpenFolder => Some(FileAction::OpenFolder),
            Command::Browse { kind } => Some(FileAction::Browse(kind)),
            _ => None,
        };
        if let Some(action) = file_action {
            if !window.file_pending.replace(true) {
                FILE_REQUEST
                    .with_borrow_mut(|pending| *pending = Some(FileRequest { hwnd, id, action }));
            } else {
                window.post(json!({ "kind": "reply", "id": id, "error": "前のファイル選択が終わるまでお待ちください。", "ok": false }));
            }
            return LauncherChange::None;
        }
        let include_state = !matches!(
            command,
            Command::Inspect { .. }
                | Command::RecoveryPreview
                | Command::ExportPath(_)
                | Command::Close { .. }
        );
        let mut changed = LauncherChange::None;
        let result = window.request(command, app, &mut changed);
        let reply = match result {
            Ok(extra) => {
                let mut reply = json!({ "kind": "reply", "id": id, "ok": true });
                reply["extra"] = extra;
                if include_state {
                    if let Some(editor) = window.editor.borrow().as_ref() {
                        reply["state"] = editor.state();
                    }
                }
                reply
            }
            Err(error) => json!({ "kind": "reply", "id": id, "error": error, "ok": false }),
        };
        window.post(reply);
        changed
    }

    unsafe fn request(
        &self,
        command: Command,
        app: &mut AppController,
        changed: &mut LauncherChange,
    ) -> Result<Value, String> {
        use Command::*;
        let mut slot = self.editor.borrow_mut();
        if matches!(command, Initialize) {
            // Usually prepared while WebView2 starts. Build it here if the page arrived first.
            slot.get_or_insert_with(|| Editor::new(app));
            return Ok(json!({
                "page": self.page.get().id(),
                "first_run": !app.config.bindings.iter().any(|b| b.enabled),
            }));
        }
        let editor = slot.as_mut().ok_or("設定を読み込んでいます…")?;
        match command {
            Refresh => {
                editor.refresh(app);
                Ok(Value::Null)
            }
            Discard => {
                editor.reset(app);
                Ok(Value::Null)
            }
            Inspect { scene, variant } => Ok(editor.inspect(&scene, variant.as_deref(), app)),
            Save {
                tray_only_confirmed,
            } => {
                let (config_changed, warning) = editor.save(app, tray_only_confirmed)?;
                if config_changed {
                    *changed = LauncherChange::SavedSettings;
                }
                Ok(json!({ "warning": warning }))
            }
            ImportPath(path) => {
                if editor.read_only {
                    return Err("この設定は読み取り専用です。".into());
                }
                let (config, warnings) = app
                    .config_mgr
                    .import_config_from_path(Path::new(&path))
                    .map_err(|e| format!("設定を読み込めませんでした。{e}"))?;
                editor.import(config, app);
                Ok(json!({ "imported": true, "warnings": warnings }))
            }
            ExportPath(path) => {
                let path = Path::new(&path);
                let config_file = app.config_mgr.config_path();
                if same_path(path, config_file) || same_path(path, &app.config_mgr.backup_path()) {
                    return Err("元の設定や自動バックアップと異なる場所を選んでください。".into());
                }
                app.config_mgr
                    .export_config_to_path(&app.config, path)
                    .map_err(|e| format!("設定を書き出せませんでした。{e}"))?;
                Ok(json!({ "exported": true }))
            }
            RecoveryPreview => {
                app.process_queued_win_events();
                Ok(json!(app
                    .recovery
                    .restorable_windows(&*app.sys)
                    .iter()
                    .map(|win| json!({
                        "app": app_label(win), "title": win.title, "key": candidate_key(win),
                    }))
                    .collect::<Vec<_>>()))
            }
            Restore { candidates } => {
                app.process_queued_win_events();
                let current = app.recovery.restorable_windows(&*app.sys);
                if current
                    .iter()
                    .any(|win| !candidates.contains(&candidate_key(win)))
                {
                    return Err(
                        "復元できるウィンドウが変わりました。対象を確認し直してください。".into(),
                    );
                }
                let count = app.restore_settings_windows(&current);
                *changed = LauncherChange::SceneState;
                editor.refresh(app);
                Ok(json!({ "restored": count }))
            }
            Close { discard } => {
                if editor.dirty() && !discard {
                    return Err("保存していない変更があります。".into());
                }
                let _ = PostMessageW(Some(self.hwnd), WM_SETTINGS_CLOSE, WPARAM(0), LPARAM(0));
                Ok(Value::Null)
            }
            edit => editor.edit(edit, app),
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let a = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
    let b = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    crate::scenes::bindings::exe_paths_equal(&a.to_string_lossy(), &b.to_string_lossy())
}

fn file_error(error: windows::core::Error) -> String {
    format!("ファイル選択を開けませんでした。{error}")
}

fn guarded(hwnd: HWND, attempt: u32, f: impl FnOnce() -> WinResult<()>) {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => return,
        Ok(Err(error)) => log_warn("settings", &format!("WebView2 callback failed: {error}")),
        Err(_) => log_error("settings", "Caught panic in settings WebView2 callback"),
    }
    unsafe {
        let _ = PostMessageW(
            Some(hwnd),
            WM_SETTINGS_FAILED,
            WPARAM(attempt as usize),
            LPARAM(0),
        );
    }
}

unsafe fn work_area(monitor: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(monitor, &mut info)
        .as_bool()
        .then_some(info.rcWork)
}

unsafe fn window_size(dpi: u32, area: RECT) -> (i32, i32) {
    let mut outer = RECT {
        right: dip_to_px(980, dpi),
        bottom: dip_to_px(640, dpi),
        ..Default::default()
    };
    let _ = AdjustWindowRectExForDpi(&mut outer, SETTINGS_STYLE, false, WS_EX_APPWINDOW, dpi);
    (
        (outer.right - outer.left).min(area.right - area.left),
        (outer.bottom - outer.top).min(area.bottom - area.top),
    )
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(window) = SettingsWindow::get(hwnd) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_SETTINGS_START => window.begin_webview(),
            WM_SETTINGS_FAILED if window.attempt.get() == wp.0 as u32 => window.failed(),
            WM_TIMER if wp.0 == TIMER_STARTUP && window.initializing.get() => {
                log_warn("settings", "Timed out waiting for the settings page");
                window.failed();
            }
            WM_COMMAND if wp.0 & 0xffff == ID_RETRY => {
                window.opened_at.set(Instant::now());
                window.begin_webview();
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let _ = FillRect(dc, &paint.rcPaint, window.palette.get().brush(dc));
                let _ = EndPaint(hwnd, &paint);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLORSTATIC if lp.0 as *mut _ == window.loading_label.0 => {
                let dc = HDC(wp.0 as *mut _);
                let palette = window.palette.get();
                let _ = SetTextColor(dc, palette.text);
                let _ = SetBkColor(dc, palette.background);
                return LRESULT(palette.brush(dc).0 as isize);
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                window.apply_appearance(apps_use_dark_theme());
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_SIZE => window.layout(),
            WM_MOVE => {
                if let Some(controller) = &*window.controller.borrow() {
                    let _ = controller.NotifyParentWindowPositionChanged();
                }
            }
            WM_DPICHANGED => {
                let dpi = ((wp.0 & 0xffff) as u32).max(96);
                let suggested = &*(lp.0 as *const RECT);
                let monitor = MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST);
                if let Some(area) = work_area(monitor) {
                    let (w, h) = window_size(dpi, area);
                    let x = suggested.left.clamp(area.left, area.right - w);
                    let y = suggested.top.clamp(area.top, area.bottom - h);
                    let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
                }
                let (icon_small, icon_big) = create_and_apply_window_icons(hwnd, dpi);
                let old_small = window.icon_small.replace(icon_small);
                let old_big = window.icon_big.replace(icon_big);
                if !old_small.0.is_null() {
                    let _ = DestroyIcon(old_small);
                }
                if !old_big.0.is_null() {
                    let _ = DestroyIcon(old_big);
                }
                window.layout();
            }
            WM_CLOSE => {
                if window.file_pending.get() {
                    return LRESULT(0);
                }
                if window.editor.try_borrow().is_err() {
                    return LRESULT(0);
                }
                if window.controller.borrow().is_some() && !window.initializing.get() {
                    window.post(json!({ "kind": "close" }));
                } else {
                    let _ = DestroyWindow(hwnd);
                }
            }
            WM_SETTINGS_CLOSE => {
                let _ = DestroyWindow(hwnd);
            }
            WM_NCDESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_STARTUP);
                ACTIVE.with(|active| active.set(HWND::default()));
                REQUESTS.with_borrow_mut(|requests| requests.retain(|(sender, _)| *sender != hwnd));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let window = Box::from_raw(window as *const SettingsWindow as *mut SettingsWindow);
                if let Some(controller) = window.controller.borrow_mut().take() {
                    let _ = controller.Close();
                }
                let icon_small = window.icon_small.get();
                if !icon_small.0.is_null() {
                    let _ = DestroyIcon(icon_small);
                }
                let icon_big = window.icon_big.get();
                if !icon_big.0.is_null() {
                    let _ = DestroyIcon(icon_big);
                }
                drop(window);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }))
    .unwrap_or_else(|_| {
        log_error("settings", "Caught panic in settings window");
        DefWindowProcW(hwnd, msg, wp, lp)
    })
}
