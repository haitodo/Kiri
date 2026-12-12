use super::{window_statuses, WindowSnapshot, WindowStatus};
use crate::config::{
    InstanceHint, RectData, Scene, SceneVariant, TitleRule, WindowBinding, WindowMatch,
};
use crate::platform::{
    FocusRequest, ForegroundState, MonitorInfoData, PlatformError, RaiseWindowResult, ShowCmd,
    ShowWindowRequest, WindowInstance, WindowRaise, WindowStackEntry, WindowSystem,
};
use crate::scenes::bindings::BindingResolver;
use std::cell::Cell;

#[derive(Default)]
struct MatchingWindowSystem {
    scans: Cell<usize>,
    windows: Option<Vec<WindowInstance>>,
}

impl WindowSystem for MatchingWindowSystem {
    fn enumerate_windows_for_matching(&self) -> Option<Vec<WindowInstance>> {
        self.scans.set(self.scans.get() + 1);
        self.windows.clone()
    }

    fn enumerate_windows_with_monitors(&self, _: &[MonitorInfoData]) -> Vec<WindowInstance> {
        unreachable!("a fan snapshot does not require monitor placement")
    }

    fn query_window(&self, _: u64) -> Option<WindowInstance> {
        unreachable!("use the shared fan snapshot")
    }

    fn show_window_async(
        &mut self,
        _: u64,
        _: ShowCmd,
    ) -> Result<ShowWindowRequest, PlatformError> {
        unreachable!()
    }

    fn bring_to_top(&mut self, _: u64, _: WindowRaise) -> RaiseWindowResult {
        unreachable!()
    }

    fn get_foreground_window(&self) -> Option<u64> {
        unreachable!()
    }

    fn set_foreground_window(&mut self, _: u64) -> FocusRequest {
        unreachable!()
    }

    fn window_stack(&self) -> Vec<WindowStackEntry> {
        unreachable!()
    }

    fn foreground_state(&self) -> ForegroundState {
        unreachable!()
    }

    fn last_input_tick(&self) -> Option<u32> {
        unreachable!()
    }

    fn set_window_placement(&mut self, _: u64, _: RectData, _: bool) -> Result<(), PlatformError> {
        unreachable!()
    }

    fn monitors(&self) -> Vec<MonitorInfoData> {
        unreachable!("presence does not depend on monitor placement")
    }
}

fn scene(variants: &[(&str, Option<&str>)]) -> Scene {
    Scene {
        id: "work".into(),
        variants: variants
            .iter()
            .map(|&(id, representative)| SceneVariant {
                id: id.into(),
                name: id.into(),
                representative_binding_id: representative.map(str::to_owned),
                desktop_monitor_ids: Vec::new(),
            })
            .collect(),
        ..Scene::default()
    }
}

#[cfg(windows)]
#[test]
#[ignore = "offscreen Win32 drag benchmark, run with --ignored --nocapture"]
fn benchmark_fan_selection() {
    use super::{FanAxis, FanOutcome, VariantFanHost};
    use crate::diagnostics::sample_resource_metrics;
    use crate::launcher::{app_icons::LauncherIcons, paint::GdiplusContext};
    use std::rc::Rc;
    use std::time::Instant;

    let mut host = VariantFanHost::new(GdiplusContext::init());
    let anchor = RectData {
        left: -19000,
        top: -19000,
        right: -18940,
        bottom: -18940,
    };
    let work = RectData {
        left: -20000,
        top: -20000,
        right: -17000,
        bottom: -18000,
    };
    for count in [5, 12] {
        let scene = scene(&vec![("Workspace", None); count]);
        assert!(host.begin_press(
            &scene,
            anchor,
            work,
            FanAxis::Vertical,
            144,
            -18970,
            -18970,
            Rc::new(LauncherIcons::default()),
        ));
        assert_eq!(host.on_hold_timer(-18970, -18970), FanOutcome::Opened);
        let items = host
            .session
            .as_ref()
            .unwrap()
            .layout
            .as_ref()
            .unwrap()
            .items
            .clone();
        let mut samples = Vec::new();
        for item in items.iter().cycle().take(240) {
            let start = Instant::now();
            assert_eq!(
                host.on_move(item.center_x, item.center_y),
                FanOutcome::Updated
            );
            samples.push(start.elapsed());
        }
        samples.sort_unstable();
        eprintln!(
            "{count} items at 144 dpi, 240 changes: median {:?}, p95 {:?}, max {:?}",
            samples[120], samples[228], samples[239]
        );
        host.cancel();
    }
    let scene = scene(&[("Code", None), ("Mail", None), ("Browser", None)]);
    let icons = Rc::new(LauncherIcons::default());
    let before = sample_resource_metrics();
    let mut opens = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        host.begin_press(
            &scene,
            anchor,
            work,
            FanAxis::Vertical,
            144,
            -18970,
            -18970,
            icons.clone(),
        );
        assert_eq!(host.on_move(-18970, -18990), FanOutcome::Opened);
        opens.push(start.elapsed());
        host.cancel();
    }
    let after = sample_resource_metrics();
    opens.sort_unstable();
    eprintln!(
        "100 open/cancel cycles: median {:?}, p95 {:?}, before {before:?}, after {after:?}",
        opens[50], opens[95]
    );
}

fn browser_binding(id: &str, variant: &str, title: &str) -> WindowBinding {
    let mut binding = WindowBinding {
        id: id.into(),
        match_rule: WindowMatch {
            exe_path: r"C:\Apps\Browser.exe".into(),
            window_class: "BrowserWindow".into(),
            title_rule: TitleRule::exact(title),
            aumid: Some("Browser.Family!App".into()),
            monitor_id: Some("target".into()),
        },
        instance_hint: None,
        scene_ids: Vec::new(),
        scene_variants: Default::default(),
        always_visible: false,
        enabled: true,
    };
    binding.add_to_scene("work", Some(variant));
    binding
}

fn browser_window(title: &str) -> WindowInstance {
    WindowInstance {
        hwnd: 11,
        pid: 12,
        process_start_time: 13,
        exe_path: "c:/apps/browser.exe".into(),
        window_class: "BrowserWindow".into(),
        title: title.into(),
        aumid: Some("browser.family!APP".into()),
        monitor_id: "other-monitor".into(),
        is_visible: true,
        is_iconic: true,
        is_topmost: false,
        is_enabled: true,
        is_hung: false,
        is_maximized: false,
        has_taskbar_button: true,
        is_elevated: false,
        normal_rect: Default::default(),
        window_rect: Default::default(),
        z_order: 0,
    }
}

#[test]
fn scene_tile_and_variant_menu_share_the_snapshot() {
    let scene = scene(&[
        ("mail", None),
        ("calendar", Some("calendar")),
        ("empty", None),
    ]);
    let bindings = [
        browser_binding("mail", "mail", "Mail"),
        browser_binding("also-open", "calendar", "Mail"),
        browser_binding("calendar", "calendar", "Calendar"),
    ];
    let sys = MatchingWindowSystem {
        windows: Some(vec![
            browser_window("Mail"),
            WindowInstance {
                hwnd: 21,
                window_class: "UnrelatedWindowClass".into(),
                ..browser_window("Calendar")
            },
            WindowInstance {
                hwnd: 22,
                aumid: Some("Different.Family!App".into()),
                ..browser_window("Calendar")
            },
        ]),
        ..MatchingWindowSystem::default()
    };

    let snapshot = WindowSnapshot::default();
    let resolver = BindingResolver::new();
    assert_eq!(
        WindowStatus::for_binding(
            Some(&bindings[0]),
            &resolver,
            || sys.enumerate_windows_for_matching(),
            &snapshot
        ),
        WindowStatus::Open,
    );
    assert_eq!(
        window_statuses(
            &scene,
            &bindings,
            &resolver,
            || sys.enumerate_windows_for_matching(),
            &snapshot
        ),
        [
            WindowStatus::Open,
            WindowStatus::Missing,
            WindowStatus::Unknown,
        ]
    );
    assert_eq!(sys.scans.get(), 1);
}

#[test]
fn status_scan_is_skipped_without_a_representative() {
    let scene = scene(&[("mail", Some("mail"))]);
    let bindings = [WindowBinding {
        enabled: false,
        ..browser_binding("mail", "mail", "Mail")
    }];
    let sys = MatchingWindowSystem::default();

    assert_eq!(
        window_statuses(
            &scene,
            &bindings,
            &BindingResolver::new(),
            || sys.enumerate_windows_for_matching(),
            &WindowSnapshot::default(),
        ),
        [WindowStatus::Unknown]
    );
    assert_eq!(sys.scans.get(), 0);
}

#[test]
fn a_failed_snapshot_leaves_status_unknown() {
    let scene = scene(&[("mail", None)]);
    let bindings = [browser_binding("mail", "mail", "Mail")];
    let sys = MatchingWindowSystem::default();

    assert_eq!(
        window_statuses(
            &scene,
            &bindings,
            &BindingResolver::new(),
            || sys.enumerate_windows_for_matching(),
            &WindowSnapshot::default(),
        ),
        [WindowStatus::Unknown]
    );
    assert_eq!(sys.scans.get(), 1);
}

#[test]
fn live_cached_and_persisted_identities_survive_title_changes() {
    let scene = scene(&[("cached", None), ("persisted", None), ("stale", None)]);
    let cached = browser_window("Renamed mail");
    let persisted = WindowInstance {
        hwnd: 20,
        ..browser_window("Renamed calendar")
    };
    let reused_handle = WindowInstance {
        process_start_time: 30,
        ..persisted.clone()
    };
    let hint = InstanceHint {
        last_hwnd: Some(persisted.hwnd),
        last_pid: Some(persisted.pid),
        last_start_time: Some(persisted.process_start_time),
        ..InstanceHint::default()
    };
    let bindings = [
        browser_binding("cached", "cached", "Mail"),
        WindowBinding {
            instance_hint: Some(hint.clone()),
            ..browser_binding("persisted", "persisted", "Calendar")
        },
        WindowBinding {
            instance_hint: Some(InstanceHint {
                last_start_time: Some(1),
                ..hint
            }),
            ..browser_binding("stale", "stale", "Notes")
        },
    ];
    let mut resolver = BindingResolver::new();
    resolver.bind_explicit("cached", &cached);
    let mut sys = MatchingWindowSystem {
        windows: Some(vec![cached.clone(), persisted]),
        ..MatchingWindowSystem::default()
    };

    assert_eq!(
        window_statuses(
            &scene,
            &bindings,
            &resolver,
            || sys.enumerate_windows_for_matching(),
            &WindowSnapshot::default()
        ),
        [
            WindowStatus::Open,
            WindowStatus::Open,
            WindowStatus::Missing
        ]
    );
    sys.windows = Some(vec![reused_handle]);
    assert_eq!(
        window_statuses(
            &scene,
            &bindings,
            &resolver,
            || sys.enumerate_windows_for_matching(),
            &WindowSnapshot::default()
        ),
        [WindowStatus::Missing; 3]
    );
    assert_eq!(
        resolver.cached_identity("cached").unwrap().hwnd,
        cached.hwnd
    );
    assert!(resolver.cached_identity("persisted").is_none());
}

#[cfg(windows)]
#[test]
fn drag_selection_reuses_the_snapshot_until_the_fan_reopens() {
    use super::{FanAxis, FanLoader, FanOutcome, VariantFanHost};
    use crate::launcher::{app_icons::LauncherIcons, paint::GdiplusContext};
    use std::{
        rc::Rc,
        sync::Arc,
        time::{Duration, Instant},
    };
    use windows::Win32::Foundation::HWND;

    let scene = scene(&[("mail", None), ("calendar", None)]);
    let bindings = [
        browser_binding("mail", "mail", "Mail"),
        browser_binding("calendar", "calendar", "Calendar"),
    ];
    let resolver = BindingResolver::new();
    let mut host = VariantFanHost::new(GdiplusContext::init());
    let mut loader = FanLoader::default();
    let anchor = RectData {
        left: -19000,
        top: -19000,
        right: -18940,
        bottom: -18940,
    };
    let work = RectData {
        left: -20000,
        top: -20000,
        right: -17000,
        bottom: -18000,
    };
    let request = |host: &mut VariantFanHost, loader: &mut FanLoader, title| {
        let snapshot = Arc::new(WindowSnapshot::from(Some(vec![browser_window(title)])));
        host.request_details(
            loader,
            HWND::default(),
            &bindings,
            &resolver,
            Some(&snapshot),
        );
    };
    let statuses = |host: &VariantFanHost| {
        let result = host.session.as_ref().unwrap().details.as_ref().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while result.get().is_none() {
            assert!(Instant::now() < deadline, "fan details never arrived");
            std::thread::sleep(Duration::from_millis(1));
        }
        result.get().unwrap().statuses.clone()
    };

    assert!(host.begin_press(
        &scene,
        anchor,
        work,
        FanAxis::Vertical,
        96,
        -18970,
        -18970,
        Rc::new(LauncherIcons::default()),
    ));
    request(&mut host, &mut loader, "Mail");
    let session = host.session.as_ref().unwrap();
    assert!(session.details.is_none());
    assert!(session.layout.is_none());
    assert!(host.window.is_none());
    assert_eq!(host.on_move(-18970, -18980), FanOutcome::Opened);
    let items = host
        .session
        .as_ref()
        .unwrap()
        .layout
        .as_ref()
        .unwrap()
        .items
        .clone();
    assert_eq!(
        host.on_move(items[0].center_x, items[0].center_y),
        FanOutcome::Updated
    );
    request(&mut host, &mut loader, "Mail");
    assert_eq!(
        host.on_move(items[1].center_x, items[1].center_y),
        FanOutcome::Updated
    );
    request(&mut host, &mut loader, "Calendar");
    assert_eq!(statuses(&host), [WindowStatus::Open, WindowStatus::Missing]);
    host.render_current();
    assert_eq!(host.gesture.selected_index(), Some(1));
    assert_eq!(host.cancel(), FanOutcome::Cancelled);

    assert!(host.open_sticky_keyboard(
        &scene,
        anchor,
        work,
        FanAxis::Vertical,
        96,
        Rc::new(LauncherIcons::default()),
    ));
    request(&mut host, &mut loader, "Calendar");
    assert_eq!(statuses(&host), [WindowStatus::Missing, WindowStatus::Open]);
    assert_eq!(host.gesture.selected_index(), Some(0));
    assert_eq!(host.cancel(), FanOutcome::Cancelled);
}
