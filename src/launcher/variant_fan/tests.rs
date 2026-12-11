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
        WindowStatus::for_binding(Some(&bindings[0]), &resolver, &sys, &snapshot),
        WindowStatus::Open,
    );
    assert_eq!(
        window_statuses(&scene, &bindings, &resolver, &sys, &snapshot),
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
            &sys,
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
            &sys,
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
        window_statuses(&scene, &bindings, &resolver, &sys, &WindowSnapshot::default()),
        [
            WindowStatus::Open,
            WindowStatus::Open,
            WindowStatus::Missing
        ]
    );
    sys.windows = Some(vec![reused_handle]);
    assert_eq!(
        window_statuses(&scene, &bindings, &resolver, &sys, &WindowSnapshot::default()),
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
    use super::{ActiveFanSession, FanAxis, FanLayout, FanOutcome, GestureEvent, VariantFanHost};
    use crate::launcher::{app_icons::LauncherIcons, paint::GdiplusContext};
    use std::rc::Rc;

    let scene = scene(&[("mail", None), ("calendar", None)]);
    let bindings = [
        browser_binding("mail", "mail", "Mail"),
        browser_binding("calendar", "calendar", "Calendar"),
    ];
    let resolver = BindingResolver::new();
    let mut sys = MatchingWindowSystem {
        windows: Some(vec![browser_window("Mail")]),
        ..MatchingWindowSystem::default()
    };
    let mut host = VariantFanHost::new(GdiplusContext::init());
    let make_session = || ActiveFanSession {
        scene: scene.clone(),
        app_icons: Rc::new(LauncherIcons::default()),
        preferred_index: Some(0),
        window_statuses: None,
        layout: FanLayout::compute(
            RectData {
                left: 900,
                top: 900,
                right: 932,
                bottom: 932,
            },
            &[70, 70],
            RectData {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            FanAxis::Vertical,
            96,
        ),
        dpi: 96,
    };

    assert!(!host.snapshot_window_status(&bindings, &resolver, &sys, &WindowSnapshot::default()));
    host.session = Some(make_session());
    let layout = &host.session.as_ref().unwrap().layout;
    host.gesture
        .begin_press(layout.origin_x, layout.origin_y, 4, 4, 4);
    assert!(!host.snapshot_window_status(&bindings, &resolver, &sys, &WindowSnapshot::default()));
    assert_eq!(sys.scans.get(), 0);

    let layout = &host.session.as_ref().unwrap().layout;
    let mail = &layout.items[0];
    assert_eq!(
        host.gesture
            .on_move(mail.center_x, mail.center_y, Some(layout)),
        GestureEvent::OpenFan { selected: Some(0) },
    );
    assert!(host.snapshot_window_status(&bindings, &resolver, &sys, &WindowSnapshot::default()));
    assert_eq!(
        host.session.as_ref().unwrap().window_statuses.as_deref(),
        Some([WindowStatus::Open, WindowStatus::Missing].as_slice()),
    );

    sys.windows = Some(vec![browser_window("Calendar")]);
    let layout = &host.session.as_ref().unwrap().layout;
    let calendar = &layout.items[1];
    assert_eq!(
        host.gesture
            .on_move(calendar.center_x, calendar.center_y, Some(layout)),
        GestureEvent::SelectionChanged { selected: Some(1) },
    );
    assert!(!host.snapshot_window_status(&bindings, &resolver, &sys, &WindowSnapshot::default()));
    assert_eq!(host.gesture.selected_index(), Some(1));
    assert_eq!(
        host.session.as_ref().unwrap().window_statuses.as_deref(),
        Some([WindowStatus::Open, WindowStatus::Missing].as_slice()),
    );
    assert_eq!(sys.scans.get(), 1);

    assert_eq!(host.cancel(), FanOutcome::Cancelled);
    host.session = Some(make_session());
    host.gesture.open_sticky(Some(1), 4);
    assert!(host.snapshot_window_status(&bindings, &resolver, &sys, &WindowSnapshot::default()));
    assert_eq!(
        host.session.as_ref().unwrap().window_statuses.as_deref(),
        Some([WindowStatus::Missing, WindowStatus::Open].as_slice()),
    );
    assert_eq!(host.gesture.selected_index(), Some(1));
    assert_eq!(sys.scans.get(), 2);
}
