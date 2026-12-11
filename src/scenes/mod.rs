//! Scene management, differential scene switching, window binding resolution, and layout snapshots.

pub mod bindings;
pub mod layouts;
pub mod manager;
pub mod switch;

#[cfg(test)]
mod tests {
    use super::bindings::{matches_window_rule, BindingResolution, BindingResolver};
    use super::manager::{SceneState, SceneStateManager};
    use super::switch::{
        execute_scene_switch, execute_scene_switch_from, preview_scene_switch,
        verify_switch_results, SwitchSource, SwitchWarning,
    };
    use crate::app::AppController;
    use crate::config::{
        AppConfig, ConfigManager, InstanceHint, MonitorPolicy, RectData, Scene, SceneVariant,
        TargetConfig, TitleRule, WindowBinding, WindowMatch,
    };
    use crate::platform::fake::FakeWindowSystem;
    use crate::platform::hooks::{MinimizeEvent, MinimizeEventKind};
    use crate::platform::{ShowCmd, WindowInstance, WindowRaise, WindowSystem};
    use crate::recovery::RecoveryManager;
    use std::path::PathBuf;

    fn test_journal_path(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "kiri_journal_{}_{}_{}.json",
            std::process::id(),
            crate::diagnostics::current_unix_ms(),
            name
        ));
        p
    }

    fn make_win(
        hwnd: u64,
        pid: u32,
        exe: &str,
        class: &str,
        title: &str,
        monitor_id: &str,
    ) -> WindowInstance {
        WindowInstance {
            hwnd,
            pid,
            process_start_time: 1000 + pid as u64,
            exe_path: exe.to_string(),
            window_class: class.to_string(),
            title: title.to_string(),
            aumid: None,
            monitor_id: monitor_id.to_string(),
            is_visible: true,
            is_iconic: false,
            is_topmost: false,
            is_enabled: true,
            is_hung: false,
            is_maximized: false,
            has_taskbar_button: true,
            is_elevated: false,
            normal_rect: RectData {
                left: 2000,
                top: 100,
                right: 3000,
                bottom: 800,
            },
            window_rect: RectData {
                left: 2000,
                top: 100,
                right: 3000,
                bottom: 800,
            },
            z_order: 0,
        }
    }

    fn setup_standard_config() -> AppConfig {
        let mut cfg = AppConfig::default_initial();
        cfg.target.monitor_policy = MonitorPolicy::Fixed;
        cfg.target.monitor_id = Some("MON-2-TARGET".to_string());
        cfg.bindings = vec![
            WindowBinding {
                id: "mt5".to_string(),
                match_rule: WindowMatch {
                    exe_path: r"C:\Apps\MT5\terminal64.exe".to_string(),
                    window_class: "MetaQuotes::MetaTrader::5.00".to_string(),
                    title_rule: TitleRule::any(),
                    aumid: None,
                    monitor_id: None,
                },
                instance_hint: None,
                scene_ids: vec!["trade".to_string()],
                scene_variants: Default::default(),
                always_visible: false,
                enabled: true,
            },
            WindowBinding {
                id: "vscode".to_string(),
                match_rule: WindowMatch {
                    exe_path: r"C:\Apps\VSCode\Code.exe".to_string(),
                    window_class: "Chrome_WidgetWin_1".to_string(),
                    title_rule: TitleRule::contains("Visual Studio Code"),
                    aumid: None,
                    monitor_id: None,
                },
                instance_hint: None,
                scene_ids: vec!["code".to_string()],
                scene_variants: Default::default(),
                always_visible: false,
                enabled: true,
            },
            WindowBinding {
                id: "shared-calc".to_string(),
                match_rule: WindowMatch {
                    exe_path: r"C:\Apps\Shared\shared.exe".to_string(),
                    window_class: "SharedClass".to_string(),
                    title_rule: TitleRule::any(),
                    aumid: None,
                    monitor_id: None,
                },
                instance_hint: None,
                scene_ids: vec!["trade".to_string(), "code".to_string()],
                scene_variants: Default::default(),
                always_visible: false,
                enabled: true,
            },
        ];
        cfg
    }

    fn layout_test_windows() -> FakeWindowSystem {
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\Shared\shared.exe",
            "SharedClass",
            "Shared",
            "MON-1-PRIMARY",
        ));
        sys
    }

    fn layout_test_app(name: &str) -> (AppController, PathBuf) {
        let folder = test_journal_path(name).with_extension("");
        let config_mgr = ConfigManager::new(folder.join("config.json"));
        let mut config = setup_standard_config();
        config.target.monitor_policy = MonitorPolicy::AllMonitors;
        config.target.monitor_id = None;
        config_mgr.save(&config).unwrap();

        let mut app = AppController::new(
            config_mgr,
            RecoveryManager::new(folder.join("journal.json")),
            Box::new(layout_test_windows()),
        );
        app.state_mgr.set_active("trade", None);
        (app, folder)
    }

    #[test]
    fn layout_save_counts_captured_windows_and_preserves_empty_monitor_snapshots() {
        let (mut app, folder) = layout_test_app("layout_save_empty_monitor");
        assert_eq!(app.save_active_scene_layout().unwrap(), 2);

        let left_layout = app
            .config
            .layouts
            .iter()
            .find(|layout| layout.monitor_id == "MON-1-PRIMARY")
            .unwrap()
            .clone();
        let mut sys = layout_test_windows();
        sys.windows.retain(|win| win.monitor_id == "MON-2-TARGET");
        app.sys = Box::new(sys);
        assert_eq!(app.save_active_scene_layout().unwrap(), 1);
        assert!(app.config.layouts.contains(&left_layout));

        let layouts = app.config.layouts.clone();
        app.sys = Box::new(FakeWindowSystem::new_dual_monitor());
        assert_eq!(app.save_active_scene_layout().unwrap(), 0);
        assert_eq!(app.config.layouts, layouts);
        assert_eq!(app.config_mgr.load().layouts, layouts);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn layout_save_failure_preserves_the_saved_layout_and_can_be_retried() {
        let (mut app, folder) = layout_test_app("layout_save_write_failure");
        assert_eq!(app.save_active_scene_layout().unwrap(), 2);
        let layouts = app.config.layouts.clone();
        let bytes = std::fs::read(app.config_mgr.config_path()).unwrap();

        let mut sys = layout_test_windows();
        let window = sys.windows.iter_mut().find(|win| win.hwnd == 20).unwrap();
        window.normal_rect.left += 100;
        app.sys = Box::new(sys);
        let blocked_tmp = app.config_mgr.config_path().with_extension("json.tmp");
        std::fs::create_dir(&blocked_tmp).unwrap();

        assert!(app.save_active_scene_layout().is_err());
        assert_eq!(app.config.layouts, layouts);
        assert_eq!(std::fs::read(app.config_mgr.config_path()).unwrap(), bytes);

        std::fs::remove_dir(blocked_tmp).unwrap();
        assert_eq!(app.save_active_scene_layout().unwrap(), 2);
        assert_ne!(app.config.layouts, layouts);
        assert_eq!(app.config_mgr.load().layouts, app.config.layouts);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn switch_stops_before_window_changes_if_the_pending_journal_cannot_be_written() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));
        let mut state = SceneStateManager::default();
        let mut resolver = BindingResolver::new();
        let path = test_journal_path("pending_retry");
        let mut recovery = RecoveryManager::new(path.clone());
        let initial = execute_scene_switch(
            "code",
            &cfg,
            &mut state,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert_eq!(initial.minimized_hwnds, [20]);
        let saved = std::fs::read(&path).unwrap();
        let actions = recovery.actions().clone();
        let command_count = sys.issued_commands.len();

        // A directory at the temporary file path makes the atomic write fail even as administrator.
        let blocked = path.with_extension("json.tmp");
        std::fs::create_dir(&blocked).unwrap();
        let failed = execute_scene_switch(
            "trade",
            &cfg,
            &mut state,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(!failed.switched);
        assert_eq!(failed.warnings, [SwitchWarning::RecoveryJournalWriteFailed]);
        assert!(state.is_already_active("code", None));
        assert_eq!(sys.issued_commands.len(), command_count);
        assert_eq!(sys.get_foreground_window(), Some(30));
        assert_eq!(recovery.actions(), &actions);
        assert_eq!(std::fs::read(&path).unwrap(), saved);

        std::fs::remove_dir(blocked).unwrap();
        let retried = execute_scene_switch(
            "trade",
            &cfg,
            &mut state,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert_eq!(retried.minimized_hwnds, [30]);
        assert_eq!(retried.restored_hwnds, [20]);
        let recovered = RecoveryManager::new(path.clone()).check_previous_crash_journal(&sys);
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].hwnd, 30);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn switching_shared_windows_leaves_the_journal_untouched() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            40,
            400,
            r"C:\Apps\Shared\shared.exe",
            "SharedClass",
            "Shared Tool",
            "MON-2-TARGET",
        ));
        let mut state = SceneStateManager::default();
        let mut resolver = BindingResolver::new();
        let path = test_journal_path("unchanged");
        let mut recovery = RecoveryManager::new(path.clone());
        for scene in ["trade", "code", "trade"] {
            let outcome = execute_scene_switch(
                scene,
                &cfg,
                &mut state,
                &mut resolver,
                &mut recovery,
                &mut sys,
                None,
            );
            assert!(outcome.switched);
            let warnings =
                verify_switch_results(&outcome.verification.unwrap(), &mut recovery, &mut sys);
            assert!(warnings.is_empty());
            assert!(!path.exists());
        }
    }

    #[test]
    fn switching_variants_uses_the_destination_scene_monitor_and_remembers_the_choice() {
        let folder = test_journal_path("variants").with_extension("");
        let mut config = AppConfig::default_initial();
        let dev = config
            .scenes
            .iter_mut()
            .find(|scene| scene.id == "code")
            .unwrap();
        dev.target = Some(TargetConfig {
            monitor_policy: MonitorPolicy::Fixed,
            monitor_id: Some("MON-1-PRIMARY".into()),
        });
        dev.variants = vec![
            SceneVariant {
                id: "antigravity".into(),
                name: "Antigravity".into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            },
            SceneVariant {
                id: "codex".into(),
                name: "Codex".into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            },
        ];
        let mut sys = FakeWindowSystem::new_dual_monitor();
        let mut vm = crate::settings::SettingsViewModel::build(&config, &sys, None);
        let left = "MON-1-PRIMARY";
        let right = "MON-2-TARGET";
        vm.config_draft
            .scenes
            .iter_mut()
            .find(|scene| scene.id == "web")
            .unwrap()
            .desktop_monitor_ids
            .push(left.into());
        for (hwnd, exe, monitor, scene, variant) in [
            (
                1,
                r"C:\Apps\Antigravity.exe",
                left,
                "code",
                Some("antigravity"),
            ),
            (2, r"C:\Apps\Codex.exe", left, "code", Some("codex")),
            (3, r"C:\Apps\Terminal.exe", left, "code", None),
            (4, r"C:\Apps\Docs.exe", right, "web", None),
        ] {
            let window = make_win(hwnd, hwnd as u32, exe, "Test", exe, monitor);
            sys.add_window(window.clone());
            vm.refresh_candidates(&sys);
            vm.add_window_to_scene(&window, scene, variant);
        }
        vm.config_draft.bindings.last_mut().unwrap().instance_hint = None;
        let config_mgr = ConfigManager::new(folder.join("config.json"));
        config_mgr.save(&vm.config_draft).unwrap();
        let mut app = AppController::new(
            config_mgr,
            RecoveryManager::new(folder.join("journal.json")),
            Box::new(sys),
        );

        let web = app.switch_to_scene("web", None, SwitchSource::Unspecified);
        assert!(web.switched);
        assert_eq!(web.minimized_hwnds.len(), 3);
        let preview = preview_scene_switch(
            "code",
            Some("codex"),
            &app.config,
            BindingResolver::new(),
            &app.recovery,
            &*app.sys,
            Some(right),
        );
        let mut restored: Vec<_> = preview.restore.iter().map(|win| win.hwnd).collect();
        restored.sort_unstable();
        assert_eq!(restored, [2, 3]);
        assert!(preview
            .unchanged
            .iter()
            .any(|(win, reason)| win.hwnd == 4 && *reason == "操作する画面の外"));
        assert!(preview.minimize.is_empty());

        let codex = app.switch_to_scene("code", Some("codex"), SwitchSource::Unspecified);
        assert_eq!(codex.restored_hwnds.len(), 2);
        assert!(!app.sys.query_window(4).unwrap().is_iconic);
        assert!(app.state_mgr.is_already_active("code", Some("codex")));
        assert_eq!(app.save_active_scene_layout().unwrap(), 2);
        let antigravity =
            app.switch_to_scene("code", Some("antigravity"), SwitchSource::Unspecified);
        assert_eq!(antigravity.minimized_hwnds, [2]);
        assert_eq!(antigravity.restored_hwnds, [1]);
        assert!(!app.sys.query_window(3).unwrap().is_iconic);
        assert!(!app.sys.query_window(4).unwrap().is_iconic);
        assert_eq!(app.save_active_scene_layout().unwrap(), 2);
        assert_eq!(app.config.layouts.len(), 1);
        assert_eq!(app.config.layouts[0].monitor_id, left);
        assert_eq!(app.config.layouts[0].entries.len(), 3);
        assert_eq!(app.restore_active_scene_layout(), 2);

        assert!(
            app.switch_to_scene("web", None, SwitchSource::Unspecified)
                .switched
        );
        let back = app.switch_to_scene("code", None, SwitchSource::Unspecified);
        assert!(back.restored_hwnds.contains(&1));
        assert!(!back.restored_hwnds.contains(&2));
        assert!(
            app.switch_to_scene("code", None, SwitchSource::Unspecified)
                .was_noop_same_scene
        );
        let loaded = app.config_mgr.load();
        assert_eq!(
            loaded
                .scene("code")
                .unwrap()
                .preferred_variant()
                .unwrap()
                .id,
            "antigravity"
        );

        let disconnected = app
            .config
            .scenes
            .iter_mut()
            .find(|scene| scene.id == "code")
            .unwrap();
        disconnected.target.as_mut().unwrap().monitor_id = Some("missing".into());
        let unavailable = app.switch_to_scene("code", Some("codex"), SwitchSource::Unspecified);
        assert!(!unavailable.switched);
        assert!(matches!(
            &unavailable.warnings[..],
            [SwitchWarning::TargetMonitorDisconnected { .. }]
        ));
        assert!(app.state_mgr.is_already_active("code", Some("antigravity")));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn test_at21_unknown_initial_state_aligns_target_monitor_and_preserves_other_monitor() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        // Monitor 1: Edge (unregistered, on MON-1-PRIMARY)
        sys.add_window(make_win(
            10,
            100,
            r"C:\Program Files\Microsoft\Edge\msedge.exe",
            "Chrome_WidgetWin_1",
            "Market News - Edge",
            "MON-1-PRIMARY",
        ));
        // Monitor 2: MT5 (trade), VSCode (code), Shared (trade+code), Notepad (unregistered)
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "12345678: USDJPY,M1",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "main.rs - Visual Studio Code",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            40,
            400,
            r"C:\Apps\Shared\shared.exe",
            "SharedClass",
            "Shared Tool",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            50,
            500,
            r"C:\Windows\notepad.exe",
            "Notepad",
            "notes.txt",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(Some("trade".to_string()));
        assert_eq!(*state_mgr.state(), SceneState::Unknown);

        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at21");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Click "code" while in Unknown state -> MT5 (20) minimized; VSCode (30), Shared (40), Notepad (50), Edge (10) untouched
        let out = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            Some("MON-1-PRIMARY"), // Even if launcher is on Monitor 1 (AT-22)!
        );
        assert!(out.switched);
        assert_eq!(out.minimized_hwnds, vec![20]);
        assert!(out.restored_hwnds.is_empty());
        assert!(state_mgr.is_already_active("code", None));

        // Verify Monitor 1 Edge and Monitor 2 unregistered Notepad are not iconic
        assert!(!sys.query_window(10).unwrap().is_iconic);
        assert!(sys.query_window(20).unwrap().is_iconic);
        assert!(!sys.query_window(30).unwrap().is_iconic);
        assert!(!sys.query_window(40).unwrap().is_iconic);
        assert!(!sys.query_window(50).unwrap().is_iconic);

        // AT-03: Clicking "code" again with its windows still in front is a no-op.
        let out2 = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            Some("MON-1-PRIMARY"),
        );
        assert!(out2.was_noop_same_scene);
        assert!(!out2.switched);

        // Switch back to "trade" -> VSCode (30) minimized, MT5 (20) restored, Shared (40) untouched
        let out3 = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            Some("MON-1-PRIMARY"),
        );
        assert!(out3.switched);
        assert_eq!(out3.minimized_hwnds, vec![30]);
        assert_eq!(out3.restored_hwnds, vec![20]);
        assert!(!sys.query_window(20).unwrap().is_iconic);
        assert!(sys.query_window(30).unwrap().is_iconic);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_at09_and_at23_user_manual_minimize_and_manual_restore_reminimize_never_auto_restored() {
        let mut cfg = setup_standard_config();
        cfg.launcher.restore_all_on_switch = false; // Test strict mode
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at23");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // AT-09: User manually minimizes MT5 (20) BEFORE switching to "code"
        sys.simulate_user_minimize(20);
        let _ = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        // Switch to "trade" -> MT5 was minimized by user, NOT Kiri, so it must NOT be restored!
        let out = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(out.restored_hwnds.is_empty());
        assert!(sys.query_window(20).unwrap().is_iconic);

        // Now user restores MT5 (20), then Kiri switches to "code" (so Kiri minimizes 20)
        sys.simulate_user_restore(20);
        let out_code = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert_eq!(out_code.minimized_hwnds, vec![20]);

        // AT-23: User manually restores MT5 (20) from taskbar (fires MINIMIZEEND), then manually re-minimizes it
        sys.simulate_user_restore(20);
        recovery.process_minimize_events(&[MinimizeEvent {
            hwnd: 20,
            kind: MinimizeEventKind::MinimizeEnd,
            timestamp_ms: 5000,
        }]);
        sys.simulate_user_minimize(20);
        recovery.process_minimize_events(&[MinimizeEvent {
            hwnd: 20,
            kind: MinimizeEventKind::MinimizeStart,
            timestamp_ms: 6000,
        }]);

        // Switch back to "trade" -> Because user manually restored & re-minimized 20, ManagedAction was invalidated!
        let out_trade = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(out_trade.restored_hwnds.is_empty());
        assert!(sys.query_window(20).unwrap().is_iconic);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_restore_all_on_switch_restores_manually_iconic_window() {
        let mut cfg = setup_standard_config();
        // Add App B (70) registered only to "trade"
        cfg.bindings.push(WindowBinding {
            id: "trade-app-b".to_string(),
            match_rule: WindowMatch {
                exe_path: r"C:\Apps\AppB\app_b.exe".to_string(),
                window_class: "AppBClass".to_string(),
                title_rule: TitleRule::any(),
                aumid: None,
                monitor_id: None,
            },
            instance_hint: None,
            scene_ids: vec!["trade".to_string()],
            scene_variants: Default::default(),
            always_visible: false,
            enabled: true,
        });

        // Default is true: when switching to a scene, restore ALL registered windows regardless of prior state!
        assert!(cfg.launcher.restore_all_on_switch);

        let mut sys = FakeWindowSystem::new_dual_monitor();
        // App A (MT5, 20) and App B (AppB, 70) are both registered to "trade"
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            70,
            700,
            r"C:\Apps\AppB\app_b.exe",
            "AppBClass",
            "App B",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("restore_all_iconic");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // User leaves App A (20) minimized and App B (70) visible
        sys.simulate_user_minimize(20);
        assert!(sys.query_window(20).unwrap().is_iconic);
        assert!(!sys.query_window(70).unwrap().is_iconic);

        // Switch to "code" -> App B (70) is minimized, VSCode (30) is restored
        let out_code = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(out_code.switched);
        assert!(sys.query_window(70).unwrap().is_iconic);

        let actions_before = recovery.actions().clone();
        let preview =
            preview_scene_switch("trade", None, &cfg, resolver.clone(), &recovery, &sys, None);
        let mut planned_restore: Vec<_> = preview.restore.iter().map(|win| win.hwnd).collect();
        planned_restore.sort_unstable();
        assert_eq!(planned_restore, [20, 70]);
        assert_eq!(preview.minimize.iter().map(|win| win.hwnd).collect::<Vec<_>>(), [30]);
        assert!(sys.query_window(20).unwrap().is_iconic);
        assert!(sys.query_window(70).unwrap().is_iconic);
        assert!(!sys.query_window(30).unwrap().is_iconic);
        assert_eq!(*recovery.actions(), actions_before);

        cfg.launcher.restore_all_on_switch = false;
        let preview =
            preview_scene_switch("trade", None, &cfg, resolver.clone(), &recovery, &sys, None);
        assert_eq!(
            preview
                .restore
                .iter()
                .map(|win| win.hwnd)
                .collect::<Vec<_>>(),
            [70]
        );
        assert!(preview.unchanged.iter().any(|(win, _)| win.hwnd == 20));
        cfg.launcher.restore_all_on_switch = true;

        // Now switch BACK to "trade" -> BOTH App A (20) and App B (70) must be restored and visible!
        let out_trade = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(out_trade.switched);
        assert_eq!(out_trade.restored_hwnds.len(), 2);
        assert!(out_trade.restored_hwnds.contains(&20));
        assert!(out_trade.restored_hwnds.contains(&70));

        // Both App A and App B are now restored!
        assert!(!sys.query_window(20).unwrap().is_iconic);
        assert!(!sys.query_window(70).unwrap().is_iconic);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_at25_foreground_window_minimized_last_with_sw_minimize_and_at26_modal_skipped() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        let mut mt5 = make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        );
        // AT-26: Suppose MT5 has a modal order dialog open -> `is_enabled = false`
        mt5.is_enabled = false;
        sys.add_window(mt5);
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at25_26");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switching to "code" while MT5 is disabled (modal open) -> skips MT5 and warns!
        let out = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(out.minimized_hwnds.is_empty());
        assert!(out.warnings.contains(&SwitchWarning::SkippedModalDisabledWindow {
            binding_id: "mt5".to_string(),
            hwnd: 20,
        }));
        assert!(!sys.query_window(20).unwrap().is_iconic);

        // Now close modal dialog (`is_enabled = true`) and make VSCode (30) the foreground window
        sys.windows.iter_mut().find(|w| w.hwnd == 20).unwrap().is_enabled = true;
        // Minimize MT5 via switch to "code" first
        state_mgr.reset_to_unknown();
        let _ = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(sys.query_window(20).unwrap().is_iconic);

        // User is typing in VSCode (foreground_hwnd = Some(30)), then clicks "trade"
        sys.foreground_hwnd = Some(30);
        sys.issued_commands.clear();

        let out_trade = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert_eq!(out_trade.restored_hwnds, vec![20]);
        assert_eq!(out_trade.minimized_hwnds, vec![30]);

        // Verify order of OS commands (Section 5.4, FR-18, AT-25):
        // 1. Restore MT5 (20) with RestoreNoActivate FIRST
        // 2. Minimize foreground VSCode (30) with MinimizeActivateNext (SW_MINIMIZE) SECOND
        assert_eq!(sys.issued_commands.len(), 2);
        assert_eq!(sys.issued_commands[0].hwnd, 20);
        assert_eq!(sys.issued_commands[0].cmd, ShowCmd::RestoreNoActivate);
        assert_eq!(sys.issued_commands[1].hwnd, 30);
        assert_eq!(sys.issued_commands[1].cmd, ShowCmd::MinimizeActivateNext);
        // And foreground focus moved off the minimized VSCode (30) onto MT5 (20)!
        assert_eq!(sys.get_foreground_window(), Some(20));

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn switch_warnings_follow_the_requested_scene_through_verification_and_retry() {
        let mut cfg = setup_standard_config();
        cfg.scenes
            .iter_mut()
            .find(|scene| scene.id == "code")
            .unwrap()
            .desktop_monitor_ids
            .push("MON-2-TARGET".into());
        cfg.scenes
            .iter_mut()
            .find(|scene| scene.id == "web")
            .unwrap()
            .target = Some(TargetConfig {
                monitor_policy: MonitorPolicy::Fixed,
                monitor_id: Some("disconnected".into()),
            });

        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        sys.tray_hiding_hwnds.insert(20);
        let config_path = test_journal_path("scene_warnings_config");
        let journal_path = test_journal_path("scene_warnings");
        let mut app = AppController::new(
            ConfigManager::new(config_path.clone()),
            RecoveryManager::new(journal_path.clone()),
            Box::new(sys),
        );
        app.config = cfg;

        let code = app.switch_to_scene("code", None, SwitchSource::BarClick);
        assert!(code.switched && code.warnings.is_empty());
        assert_eq!(app.warning_count(), 0);

        let web = app.switch_to_scene("web", None, SwitchSource::BarClick);
        assert!(!web.switched);
        assert_eq!(app.scene_warnings["web"], web.warnings);
        let verification_warning = SwitchWarning::HiddenToTrayOnMinimize {
            binding_id: "mt5".into(),
            hwnd: 20,
        };
        assert_eq!(app.run_post_switch_verification(), [verification_warning.clone()]);
        assert_eq!(app.scene_warnings["code"], [verification_warning]);
        assert_eq!(app.scene_warnings["web"], web.warnings);

        let trade = app.switch_to_scene("trade", None, SwitchSource::BarClick);
        assert!(trade.switched && trade.warnings.is_empty());
        assert_eq!(app.warning_count(), 2);
        let retry = app.switch_to_scene("code", None, SwitchSource::BarClick);
        assert!(retry.switched && retry.warnings.is_empty());
        assert!(!app.scene_warnings.contains_key("code"));
        assert_eq!(app.scene_warnings["web"], web.warnings);

        let _ = std::fs::remove_file(config_path);
        let _ = std::fs::remove_file(journal_path);
    }

    #[test]
    fn test_tray_hiding_app_detected_during_verification() {
        let mut cfg = setup_standard_config();
        cfg.scenes
            .iter_mut()
            .find(|scene| scene.id == "code")
            .unwrap()
            .desktop_monitor_ids
            .push("MON-2-TARGET".into());
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        // Configure HWND 20 to hide itself to tray (`!is_visible && !is_iconic`) on minimize
        sys.tray_hiding_hwnds.insert(20);

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("tray_hide");
        let mut recovery = RecoveryManager::new(jpath.clone());

        let out = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        let verif = out.verification.expect("should schedule verification");
        let v_warnings = verify_switch_results(&verif, &mut recovery, &mut sys);
        assert!(v_warnings.contains(&SwitchWarning::HiddenToTrayOnMinimize {
            binding_id: "mt5".to_string(),
            hwnd: 20,
        }));

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_at10_ambiguous_same_monitor_and_cross_monitor_confirmation_rules() {
        let mut cfg = setup_standard_config();
        // Add an Edge binding without instance_hint
        cfg.bindings.push(WindowBinding {
            id: "web-edge".to_string(),
            match_rule: WindowMatch {
                exe_path: r"C:\Program Files\Microsoft\Edge\msedge.exe".to_string(),
                window_class: "Chrome_WidgetWin_1".to_string(),
                title_rule: TitleRule::any(),
                aumid: None,
                monitor_id: None,
            },
            instance_hint: None,
            scene_ids: vec!["web".to_string()],
            scene_variants: Default::default(),
            always_visible: false,
            enabled: true,
        });

        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));
        // Two identical MT5 windows on MON-2-TARGET -> AmbiguousSameMonitor (AT-10)
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5 Account A",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            21,
            201,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5 Account B",
            "MON-2-TARGET",
        ));

        // One Edge window on MON-1-PRIMARY and one Edge window on MON-2-TARGET -> AmbiguousCrossMonitor (4.2 #8)
        sys.add_window(make_win(
            60,
            600,
            r"C:\Program Files\Microsoft\Edge\msedge.exe",
            "Chrome_WidgetWin_1",
            "Edge Mon 1",
            "MON-1-PRIMARY",
        ));
        sys.add_window(make_win(
            61,
            601,
            r"C:\Program Files\Microsoft\Edge\msedge.exe",
            "Chrome_WidgetWin_1",
            "Edge Mon 2",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at10");
        let mut recovery = RecoveryManager::new(jpath.clone());

        let out = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        // Neither ambiguous MT5 window nor unconfirmed cross-monitor Edge window is touched!
        assert!(out.minimized_hwnds.is_empty());
        assert!(out
            .warnings
            .contains(&SwitchWarning::AmbiguousBindingSameMonitor {
                binding_id: "mt5".to_string(),
                candidate_hwnds: vec![20, 21],
            }));
        assert!(out
            .warnings
            .contains(&SwitchWarning::AmbiguousBindingCrossMonitor {
                binding_id: "web-edge".to_string(),
                target_hwnd: 61,
            }));

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_at15_restore_all_and_at17_process_restart_and_at27_crash_recovery() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at15_17_27");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switch to "code" -> minimizes MT5 (20) and writes runtime-state.json
        let _ = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(sys.query_window(20).unwrap().is_iconic);

        // AT-27: Simulate crash and new process startup reading the surviving `runtime-state.json`
        let mut new_recovery = RecoveryManager::new(jpath.clone());
        let candidates = new_recovery.check_previous_crash_journal(&sys);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].hwnd, 20);

        // AT-15: "Restore All" restores only windows minimized by Kiri
        let restored = new_recovery.restore_all_minimized_by_us(&mut sys);
        assert_eq!(restored, 1);
        assert!(!sys.query_window(20).unwrap().is_iconic);

        // AT-17: Registered app (MT5) exits and a completely different app reuses HWND 20
        sys.windows.retain(|w| w.hwnd != 20);
        sys.add_window(make_win(
            20,
            999, // Different PID!
            r"C:\Windows\notepad.exe",
            "Notepad",
            "Reused HWND 20",
            "MON-2-TARGET",
        ));
        state_mgr.reset_to_unknown();
        let out = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut new_recovery,
            &mut sys,
            None,
        );
        // Must NOT minimize reused HWND 20 because its PID/start_time & EXE do not match MT5!
        assert!(out.minimized_hwnds.is_empty());
        assert!(!sys.query_window(20).unwrap().is_iconic);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn packaged_app_stays_in_the_scene_after_an_update_replaces_its_window() {
        let (binding, original, mut updated) = codex_package_update();
        updated.is_iconic = true;

        for policy in [MonitorPolicy::Fixed, MonitorPolicy::AllMonitors] {
            let mut cfg = setup_standard_config();
            cfg.target.monitor_policy = policy;
            cfg.launcher.restore_all_on_switch = true;
            cfg.bindings = vec![binding.clone()];
            let mut sys = FakeWindowSystem::new_dual_monitor();
            sys.add_window(updated.clone());
            let mut resolver = BindingResolver::new();
            resolver.bind_explicit(&binding.id, &original);
            let mut recovery = RecoveryManager::new(test_journal_path("package-update"));

            let outcome = execute_scene_switch(
                "code",
                &cfg,
                &mut SceneStateManager::new(None),
                &mut resolver,
                &mut recovery,
                &mut sys,
                None,
            );

            assert_eq!(outcome.restored_hwnds, vec![updated.hwnd], "{policy:?}");
            assert!(!sys.query_window(updated.hwnd).unwrap().is_iconic);
            let identity = resolver.cached_identity(&binding.id).unwrap();
            assert!(updated.matches_runtime_identity(
                identity.hwnd,
                identity.pid,
                identity.process_start_time
            ));
        }
    }

    #[test]
    fn package_version_matching_keeps_executable_and_window_constraints() {
        let (binding, _, updated) = codex_package_update();
        let rule = binding.match_rule;
        assert!(matches_window_rule(&rule, &updated));
        let mut alternate_path_spelling = updated.clone();
        alternate_path_spelling.exe_path = updated.exe_path.to_ascii_lowercase().replace('\\', "/");
        assert!(matches_window_rule(&rule, &alternate_path_spelling));

        for (component, different) in [
            ("OpenAI.Codex", "Other.Codex"),
            ("2p2nqsd0c76g0", "2p2nqsd0c76g1"),
            ("_x64_", "_arm64_"),
            ("_x64__", "_x64_resource_"),
            ("Program Files", "OtherVolume"),
            (r"app\ChatGPT.exe", r"tools\ChatGPT.exe"),
            ("ChatGPT.exe", "Other.exe"),
            ("26.1201.5006.0", "26.1201.5006"),
            ("26.1201.5006.0", "26.1201.5006.latest"),
        ] {
            let mut candidate = updated.clone();
            candidate.exe_path = updated.exe_path.replace(component, different);
            assert!(!matches_window_rule(&rule, &candidate), "{different}");
        }

        for (component, different) in [
            ("WindowsApps", "Apps"),
            ("WindowsApps", "WindowsAppsBackup"),
            ("app", r"app\..\app"),
        ] {
            let mut rule = rule.clone();
            rule.exe_path = rule.exe_path.replace(component, different);
            let mut candidate = updated.clone();
            candidate.exe_path = updated.exe_path.replace(component, different);
            assert!(!matches_window_rule(&rule, &candidate), "{different}");
        }

        let wrong_class = WindowMatch {
            window_class: "OtherWindow".into(),
            ..rule.clone()
        };
        let wrong_title = WindowMatch {
            title_rule: TitleRule::exact("Other conversation"),
            ..rule.clone()
        };
        let missing_aumid = WindowMatch {
            aumid: Some("OpenAI.Codex!App".into()),
            ..rule
        };
        for mismatching_rule in [wrong_class, wrong_title, missing_aumid] {
            assert!(!matches_window_rule(&mismatching_rule, &updated));
        }
    }

    #[test]
    fn updated_package_windows_still_require_an_unambiguous_match_on_the_pinned_monitor() {
        let (binding, _, updated) = codex_package_update();
        let target = &updated.monitor_id;
        let other_monitor = "MON-1-PRIMARY".to_string();
        let connected = [target.clone(), other_monitor.clone()];
        let mut other = updated.clone();
        other.hwnd += 1;
        other.monitor_id = other_monitor;
        let other_monitor_only = std::slice::from_ref(&other);
        let mut resolver = BindingResolver::new();

        assert_eq!(
            resolver.resolve_binding(&binding, other_monitor_only, target),
            BindingResolution::NotFound
        );
        assert_eq!(
            resolver.resolve_binding_multi_monitor(
                &binding,
                other_monitor_only,
                &connected,
                &Default::default(),
            ),
            BindingResolution::NotFound
        );

        other.monitor_id.clone_from(target);
        let candidates = [updated.clone(), other];
        assert_eq!(
            resolver.resolve_binding(&binding, &candidates, target),
            BindingResolution::AmbiguousSameMonitor(candidates.to_vec())
        );
        assert_eq!(
            resolver.resolve_binding_multi_monitor(
                &binding,
                &candidates,
                &connected,
                &Default::default(),
            ),
            BindingResolution::AmbiguousSameMonitor(candidates.to_vec())
        );
    }

    fn codex_package_update() -> (WindowBinding, WindowInstance, WindowInstance) {
        let original = make_win(
            70,
            700,
            r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1123.13983.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe",
            "Chrome_WidgetWin_1",
            "First conversation",
            "MON-2-TARGET",
        );
        let updated = make_win(
            71,
            701,
            r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe",
            &original.window_class,
            "New conversation",
            &original.monitor_id,
        );
        let binding = WindowBinding {
            id: "codex".into(),
            match_rule: WindowMatch {
                exe_path: original.exe_path.clone(),
                window_class: original.window_class.clone(),
                title_rule: TitleRule::any(),
                aumid: None,
                monitor_id: Some(original.monitor_id.clone()),
            },
            instance_hint: Some(InstanceHint {
                last_hwnd: Some(original.hwnd),
                last_pid: Some(original.pid),
                last_start_time: Some(original.process_start_time),
                last_monitor_id: Some(original.monitor_id.clone()),
                disambiguator: Some("confirmed_target_monitor".into()),
            }),
            scene_ids: vec!["code".into()],
            scene_variants: Default::default(),
            always_visible: false,
            enabled: true,
        };
        (binding, original, updated)
    }

    #[test]
    fn test_at11_overflow_scenes_split() {
        let mut cfg = setup_standard_config();
        cfg.launcher.visible_slots = 3;
        cfg.scenes = vec![
            Scene {
                id: "s1".to_string(),
                name: "S1".to_string(),
                icon: "chart".to_string(),
                order: 1,
                pinned: true,
                ..Scene::default()
            },
            Scene {
                id: "s2".to_string(),
                name: "S2".to_string(),
                icon: "code".to_string(),
                order: 2,
                pinned: true,
                ..Scene::default()
            },
            Scene {
                id: "s3".to_string(),
                name: "S3".to_string(),
                icon: "globe".to_string(),
                order: 3,
                pinned: true,
                ..Scene::default()
            },
            Scene {
                id: "s4".to_string(),
                name: "S4".to_string(),
                icon: "chart".to_string(),
                order: 4,
                pinned: true,
                ..Scene::default()
            },
            Scene {
                id: "s5".to_string(),
                name: "S5".to_string(),
                icon: "chart".to_string(),
                order: 5,
                pinned: false,
                ..Scene::default()
            },
        ];
        let (visible, overflow) = cfg.split_visible_and_overflow();
        assert_eq!(visible.len(), 3);
        assert_eq!(visible[0].id, "s1");
        assert_eq!(visible[1].id, "s2");
        assert_eq!(visible[2].id, "s3");
        assert_eq!(overflow.len(), 2);
        assert_eq!(overflow[0].id, "s4");
        assert_eq!(overflow[1].id, "s5");
    }

    #[test]
    fn test_at14_hung_window_does_not_block_and_emits_warning() {
        let mut cfg = setup_standard_config();
        cfg.scenes
            .iter_mut()
            .find(|scene| scene.id == "code")
            .unwrap()
            .desktop_monitor_ids
            .push("MON-2-TARGET".into());
        let mut sys = FakeWindowSystem::new_dual_monitor();
        let mut mt5 = make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        );
        mt5.is_hung = true; // Hung window
        sys.add_window(mt5);

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at14");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switch to "code" -> MT5 is hung, but Kiri does not block, issues async minimize, emits warning
        let out = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(out.warnings.contains(&SwitchWarning::HungWindowDetected {
            binding_id: "mt5".to_string(),
            hwnd: 20,
        }));
        assert_eq!(out.minimized_hwnds, vec![20]);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_at24_maximized_window_retains_maximized_state_across_scene_switches() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        let mut mt5 = make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        );
        mt5.is_maximized = true; // Started maximized
        sys.add_window(mt5);
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("at24");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switch to "code" -> MT5 (20) is minimized
        let _ = execute_scene_switch(
            "code",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert!(sys.query_window(20).unwrap().is_iconic);

        // Switch back to "trade" -> MT5 (20) is restored with RestoreNoActivate
        let out = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert_eq!(out.restored_hwnds, vec![20]);
        let restored_win = sys.query_window(20).unwrap();
        assert!(!restored_win.is_iconic);
        // Maximized status must be preserved (AT-24)
        assert!(restored_win.is_maximized);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn empty_and_unresolved_scenes_preserve_registered_windows() {
        let mut cfg = setup_standard_config();
        let right = "MON-2-TARGET";
        cfg.bindings[1].match_rule.monitor_id = Some(right.into());
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            right,
        ));
        let mut state = SceneStateManager::default();
        let mut resolver = BindingResolver::new();
        let path = test_journal_path("inactive_monitor");
        let mut recovery = RecoveryManager::new(path.clone());

        for policy in [MonitorPolicy::Fixed, MonitorPolicy::AllMonitors] {
            cfg.target.monitor_policy = policy;
            for scene in ["web", "code"] {
                let outcome = execute_scene_switch(
                    scene,
                    &cfg,
                    &mut state,
                    &mut resolver,
                    &mut recovery,
                    &mut sys,
                    None,
                );
                assert!(outcome.switched);
                assert!(outcome.minimized_hwnds.is_empty());
            }
        }
        assert!(sys.issued_commands.is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn desktop_variant_minimizes_selected_apps_on_its_monitor_only() {
        let mut cfg = setup_standard_config();
        cfg.target = TargetConfig::default();
        cfg.launcher.restore_all_on_switch = false;
        cfg.bindings[0].add_to_scene("code", None);
        cfg.bindings[2].always_visible = true;
        let left = "MON-1-PRIMARY";
        let right = "MON-2-TARGET";
        cfg.scenes
            .iter_mut()
            .find(|scene| scene.id == "code")
            .unwrap()
            .variants = vec![
            SceneVariant {
                id: "desktop".into(),
                name: "Desktop".into(),
                representative_binding_id: None,
                desktop_monitor_ids: vec![left.into()],
            },
            SceneVariant {
                id: "apps".into(),
                name: "Apps".into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            },
        ];
        let mut sys = FakeWindowSystem::new_dual_monitor();
        for (hwnd, exe, class, title, monitor) in [
            (
                20,
                r"C:\Apps\MT5\terminal64.exe",
                "MetaQuotes::MetaTrader::5.00",
                "MT5",
                left,
            ),
            (
                30,
                r"C:\Apps\VSCode\Code.exe",
                "Chrome_WidgetWin_1",
                "Visual Studio Code",
                right,
            ),
            (
                40,
                r"C:\Apps\Shared\shared.exe",
                "SharedClass",
                "Shared Tool",
                left,
            ),
            (
                50,
                r"C:\Windows\notepad.exe",
                "Notepad",
                "Unregistered",
                left,
            ),
        ] {
            sys.add_window(make_win(hwnd, hwnd as u32, exe, class, title, monitor));
        }
        let mut state = SceneStateManager::default();
        let mut resolver = BindingResolver::new();
        let path = test_journal_path("desktop_variant");
        let mut recovery = RecoveryManager::new(path.clone());

        let desktop = execute_scene_switch_from(
            "code",
            Some("desktop"),
            &cfg,
            &mut state,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
            SwitchSource::Unspecified,
        );
        assert_eq!(desktop.minimized_hwnds, [20]);
        assert!(desktop.restored_hwnds.is_empty());
        assert!(sys.query_window(20).unwrap().is_iconic);
        for hwnd in [30, 40, 50] {
            assert!(!sys.query_window(hwnd).unwrap().is_iconic);
        }

        // A later selection can restore the window through its recorded runtime identity.
        let apps = execute_scene_switch_from(
            "code",
            Some("apps"),
            &cfg,
            &mut state,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
            SwitchSource::Unspecified,
        );
        assert_eq!(apps.restored_hwnds, [20]);
        assert!(!sys.query_window(20).unwrap().is_iconic);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn test_dual_monitor_workspaces_abc_and_app_restart_reidentification() {
        let mut cfg = AppConfig::default_initial();
        // Default policy is now AllMonitors (dual-monitor coordinated switching)
        assert_eq!(cfg.target.monitor_policy, MonitorPolicy::AllMonitors);

        cfg.scenes = vec![
            Scene {
                id: "workspaceA".to_string(),
                name: "Workspace A".to_string(),
                icon: "chart".to_string(),
                order: 1,
                pinned: true,
                ..Scene::default()
            },
            Scene {
                id: "workspaceB".to_string(),
                name: "Workspace B".to_string(),
                icon: "code".to_string(),
                order: 2,
                pinned: true,
                ..Scene::default()
            },
            Scene {
                id: "workspaceC".to_string(),
                name: "Workspace C".to_string(),
                icon: "globe".to_string(),
                order: 3,
                pinned: true,
                ..Scene::default()
            },
        ];

        // Dual monitor setup: MON-1-PRIMARY (Left) and MON-2-TARGET (Right)
        let mut sys = FakeWindowSystem::new_dual_monitor();
        // Left monitor: Chart (101), TradeApp (102), DevEditor (103), Edge Left for C (104)
        sys.add_window(make_win(101, 1001, r"C:\Apps\Chart\chart.exe", "ChartWnd", "FX Chart", "MON-1-PRIMARY"));
        sys.add_window(make_win(102, 1002, r"C:\Apps\Trade\trade.exe", "TradeWnd", "Order Terminal", "MON-1-PRIMARY"));
        sys.add_window(make_win(103, 1003, r"C:\Apps\VSCode\Code.exe", "Chrome_WidgetWin_1", "Kiri - Visual Studio Code", "MON-1-PRIMARY"));
        // Note: all Edge windows share the same browser PID (2000) in real life!
        sys.add_window(make_win(104, 2000, r"C:\Program Files\Microsoft\Edge\msedge.exe", "Chrome_WidgetWin_1", "Portal - Microsoft Edge", "MON-1-PRIMARY"));
        // Right monitor: Edge for A (201), Edge for C (202)
        sys.add_window(make_win(201, 2000, r"C:\Program Files\Microsoft\Edge\msedge.exe", "Chrome_WidgetWin_1", "MarketDocs - Microsoft Edge", "MON-2-TARGET"));
        sys.add_window(make_win(202, 2000, r"C:\Program Files\Microsoft\Edge\msedge.exe", "Chrome_WidgetWin_1", "YouTube - Microsoft Edge", "MON-2-TARGET"));

        // Register via SettingsViewModel just like user does in the UI
        let mut vm = crate::settings::SettingsViewModel::build(&cfg, &sys, Some("MON-1-PRIMARY"));
        // Workspace A: Left = Chart(101) + Trade(102), Right = Edge(201)
        let w101 = sys.query_window(101).unwrap();
        let w102 = sys.query_window(102).unwrap();
        let w103 = sys.query_window(103).unwrap();
        let w104 = sys.query_window(104).unwrap();
        let w201 = sys.query_window(201).unwrap();
        let w202 = sys.query_window(202).unwrap();

        vm.add_window_to_scene(&w101, "workspaceA", None);
        vm.add_window_to_scene(&w102, "workspaceA", None);
        vm.add_window_to_scene(&w201, "workspaceA", None);

        // Workspace B: Left = DevEditor(103), right has no entry.
        vm.add_window_to_scene(&w103, "workspaceB", None);

        // Workspace C: Left = Edge(104), Right = Edge(202) -> both monitors change!
        vm.add_window_to_scene(&w104, "workspaceC", None);
        vm.add_window_to_scene(&w202, "workspaceC", None);

        cfg = vm.config_draft;

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("dual_abc");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // 1. Activate workspaceA: minimizes 103, 104 (left) and 202 (right); keeps 101, 102 (left) and 201 (right)
        let out_a = execute_scene_switch("workspaceA", &cfg, &mut state_mgr, &mut resolver, &mut recovery, &mut sys, None);
        assert!(out_a.switched);
        assert!(!sys.query_window(101).unwrap().is_iconic);
        assert!(!sys.query_window(102).unwrap().is_iconic);
        assert!(!sys.query_window(201).unwrap().is_iconic);
        assert!(sys.query_window(103).unwrap().is_iconic);
        assert!(sys.query_window(104).unwrap().is_iconic);
        assert!(sys.query_window(202).unwrap().is_iconic);

        // 2. Switch workspaceA -> workspaceB: ONLY left monitor switches (101,102 minimized; 103 restored); right monitor 201 stays untouched!
        let preview = preview_scene_switch(
            "workspaceB",
            None,
            &cfg,
            resolver.clone(),
            &recovery,
            &sys,
            None,
        );
        assert_eq!(
            preview.minimize.iter().map(|win| win.hwnd).collect::<Vec<_>>(),
            [101, 102],
        );
        assert!(preview
            .unchanged
            .iter()
            .any(|(win, reason)| win.hwnd == 201 && *reason == "操作する画面の外"));
        let out_b = execute_scene_switch("workspaceB", &cfg, &mut state_mgr, &mut resolver, &mut recovery, &mut sys, None);
        assert!(out_b.switched);
        assert!(sys.query_window(101).unwrap().is_iconic);
        assert!(sys.query_window(102).unwrap().is_iconic);
        assert!(!sys.query_window(103).unwrap().is_iconic);
        assert!(!sys.query_window(201).unwrap().is_iconic); // Right monitor untouched!

        // 3. Switch workspaceB -> workspaceC: BOTH monitors switch (103 and 201 minimized; 104 and 202 restored)!
        let out_c = execute_scene_switch("workspaceC", &cfg, &mut state_mgr, &mut resolver, &mut recovery, &mut sys, None);
        assert!(out_c.switched);
        assert!(sys.query_window(103).unwrap().is_iconic);
        assert!(sys.query_window(201).unwrap().is_iconic);
        assert!(!sys.query_window(104).unwrap().is_iconic);
        assert!(!sys.query_window(202).unwrap().is_iconic);

        // 4. Now simulate closing apps and reopening them with brand new HWNDs and PIDs!
        sys.windows.clear();
        // Reopened with new HWNDs (501..506) and new PIDs (5001..)
        sys.add_window(make_win(501, 5001, r"C:\Apps\Chart\chart.exe", "ChartWnd", "FX Chart New Session", "MON-1-PRIMARY"));
        sys.add_window(make_win(502, 5002, r"C:\Apps\Trade\trade.exe", "TradeWnd", "Order Terminal v2", "MON-1-PRIMARY"));
        sys.add_window(make_win(503, 5003, r"C:\Apps\VSCode\Code.exe", "Chrome_WidgetWin_1", "other_file.rs - Visual Studio Code", "MON-1-PRIMARY"));
        // Reopened Edge on Left Monitor (even with a different tab title, since it's the only Edge on Left Monitor!)
        sys.add_window(make_win(504, 6000, r"C:\Program Files\Microsoft\Edge\msedge.exe", "Chrome_WidgetWin_1", "Different Tab - Microsoft Edge", "MON-1-PRIMARY"));
        // Reopened Edges on Right Monitor (distinguished by their title keywords "MarketDocs" and "YouTube")
        sys.add_window(make_win(601, 6000, r"C:\Program Files\Microsoft\Edge\msedge.exe", "Chrome_WidgetWin_1", "MarketDocs - Live - Microsoft Edge", "MON-2-TARGET"));
        sys.add_window(make_win(602, 6000, r"C:\Program Files\Microsoft\Edge\msedge.exe", "Chrome_WidgetWin_1", "YouTube - Music - Microsoft Edge", "MON-2-TARGET"));

        // Switch to workspaceA -> automatically recognizes all reopened windows across both monitors!
        let out_reopen_a = execute_scene_switch("workspaceA", &cfg, &mut state_mgr, &mut resolver, &mut recovery, &mut sys, None);
        assert!(out_reopen_a.switched);
        assert!(!sys.query_window(501).unwrap().is_iconic);
        assert!(!sys.query_window(502).unwrap().is_iconic);
        assert!(!sys.query_window(601).unwrap().is_iconic);
        assert!(sys.query_window(503).unwrap().is_iconic);
        assert!(sys.query_window(504).unwrap().is_iconic);
        assert!(sys.query_window(602).unwrap().is_iconic);

        // Switch to workspaceC -> restores 504 (Left Edge) and 602 (Right Edge), minimizes 501, 502, 601!
        let out_reopen_c = execute_scene_switch("workspaceC", &cfg, &mut state_mgr, &mut resolver, &mut recovery, &mut sys, None);
        assert!(out_reopen_c.switched);
        assert!(!sys.query_window(504).unwrap().is_iconic);
        assert!(!sys.query_window(602).unwrap().is_iconic);
        assert!(sys.query_window(501).unwrap().is_iconic);
        assert!(sys.query_window(502).unwrap().is_iconic);
        assert!(sys.query_window(601).unwrap().is_iconic);

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_switch_brings_target_apps_to_front_above_active_and_unregistered_windows() {
        let cfg = setup_standard_config();
        // Bindings:
        // MT5 (20) -> "trade"
        // VSCode (30) -> "code"
        // Shared (40) -> "trade", "code"
        let mut sys = FakeWindowSystem::new_dual_monitor();

        // Window 99: An unregistered browser window (e.g. Chrome) that is currently active and in foreground!
        sys.add_window(make_win(
            99,
            999,
            r"C:\Program Files\Google\Chrome\chrome.exe",
            "Chrome_WidgetWin_1",
            "Google Chrome",
            "MON-2-TARGET",
        ));
        // Window 20: MT5 (trade) - currently iconic
        let mut mt5 = make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        );
        mt5.is_iconic = true;
        sys.add_window(mt5);

        // Window 40: Shared window - currently open, but behind Chrome (z_order = 2)
        sys.add_window(make_win(
            40,
            400,
            r"C:\Apps\Shared\shared.exe",
            "SharedClass",
            "Shared App",
            "MON-2-TARGET",
        ));

        // Chrome (99) is the foreground window!
        sys.foreground_hwnd = Some(99);

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("bring_to_front_test");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switch to "trade"
        let out = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );

        assert!(out.switched);
        // MT5 was restored
        assert!(!sys.query_window(20).unwrap().is_iconic);
        // Unregistered Chrome (99) was NOT minimized
        assert!(!sys.query_window(99).unwrap().is_iconic);

        // Both target windows (20, 40) must be brought to front above Chrome (99)!
        let z_mt5 = sys.windows.iter().position(|w| w.hwnd == 20).unwrap();
        let z_shared = sys.windows.iter().position(|w| w.hwnd == 40).unwrap();
        let z_chrome = sys.windows.iter().position(|w| w.hwnd == 99).unwrap();

        assert!(
            z_mt5 < z_chrome,
            "MT5 (z={}) should be in front of Chrome (z={})",
            z_mt5,
            z_chrome
        );
        assert!(
            z_shared < z_chrome,
            "Shared app (z={}) should be in front of Chrome (z={})",
            z_shared,
            z_chrome
        );

        // Topmost target window must have received foreground focus!
        assert_eq!(sys.get_foreground_window(), Some(20));

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_switch_brings_already_non_iconic_target_app_to_front() {
        let mut cfg = setup_standard_config();
        cfg.launcher.restore_all_on_switch = false;
        let mut sys = FakeWindowSystem::new_dual_monitor();

        // Scene "code" app: VSCode (30), currently open and active in foreground
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));

        // Scene "trade" app: MT5 (20) - NOT iconic, but sitting in background behind VSCode!
        sys.add_window(make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        ));

        sys.foreground_hwnd = Some(30);

        let mut state_mgr = SceneStateManager::new(Some("code".to_string()));
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("non_iconic_front_test");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switch to "trade"
        let out = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );

        assert!(out.switched);
        // VSCode (30) was minimized because it's not in "trade"
        assert!(sys.query_window(30).unwrap().is_iconic);

        // MT5 (20) was already non-iconic, so not restored, but brought to front & focused!
        assert!(!sys.query_window(20).unwrap().is_iconic);
        assert_eq!(sys.windows[0].hwnd, 20); // Front of Z-order
        assert_eq!(sys.get_foreground_window(), Some(20));

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_switch_corrects_z_order_even_when_focus_is_correct() {
        for (focus_on_switch, foreground_locked) in [(true, false), (false, false), (true, true)] {
            let mut cfg = setup_standard_config();
            cfg.launcher.focus_on_switch = focus_on_switch;
            let mut sys = FakeWindowSystem::new_dual_monitor();
            sys.add_window(make_win(
                99,
                999,
                r"C:\Windows\notepad.exe",
                "Notepad",
                "Notes",
                "MON-2-TARGET",
            ));
            sys.add_window(make_win(
                20,
                200,
                r"C:\Apps\MT5\terminal64.exe",
                "MetaQuotes::MetaTrader::5.00",
                "MT5",
                "MON-2-TARGET",
            ));
            sys.foreground_hwnd = Some(99);
            sys.foreground_locked = foreground_locked;

            let mut state_mgr = SceneStateManager::new(None);
            let mut resolver = BindingResolver::new();
            let jpath = test_journal_path("verify_z_order");
            let mut recovery = RecoveryManager::new(jpath.clone());
            let out = execute_scene_switch(
                "trade",
                &cfg,
                &mut state_mgr,
                &mut resolver,
                &mut recovery,
                &mut sys,
                None,
            );
            assert!(out.restored_hwnds.is_empty() && out.minimized_hwnds.is_empty());
            let foreground = Some(if focus_on_switch && !foreground_locked {
                20
            } else {
                99
            });
            assert_eq!(sys.windows[0].hwnd, 20);
            assert_eq!(sys.get_foreground_window(), foreground);

            // An unrelated app can change the Z-order without taking keyboard focus.
            assert!(sys
                .bring_to_top(99, WindowRaise::ReorderWithinGroup)
                .accepted());
            let warnings =
                verify_switch_results(&out.verification.unwrap(), &mut recovery, &mut sys);
            if foreground_locked {
                assert_eq!(
                    warnings,
                    vec![SwitchWarning::ScenePresentationFailed {
                        scene_id: "trade".to_string(),
                    }]
                );
            } else {
                assert!(warnings.is_empty());
            }
            assert_eq!(sys.windows[0].hwnd, 20);
            assert_eq!(sys.get_foreground_window(), foreground);

            // Selecting the active scene again should raise it after another app covers it.
            sys.simulate_user_restore(99);
            sys.last_input_tick += 1;
            assert_eq!(sys.windows[0].hwnd, 99);
            let reselected = execute_scene_switch(
                "trade",
                &cfg,
                &mut state_mgr,
                &mut resolver,
                &mut recovery,
                &mut sys,
                None,
            );
            assert!(!reselected.was_noop_same_scene);
            assert!(reselected.switched);
            assert!(reselected.verification.is_some());
            assert_eq!(sys.windows[0].hwnd, 20);
            assert_eq!(sys.get_foreground_window(), foreground);
            assert!(sys.issued_commands.is_empty());

            let _ = std::fs::remove_file(jpath);
        }
    }

    #[test]
    fn test_switch_reasserts_scene_after_delayed_foreground_minimize() {
        let cfg = setup_standard_config();
        let mut sys = FakeWindowSystem::new_dual_monitor();
        sys.add_window(make_win(
            30,
            300,
            r"C:\Apps\VSCode\Code.exe",
            "Chrome_WidgetWin_1",
            "Visual Studio Code",
            "MON-2-TARGET",
        ));
        sys.add_window(make_win(
            99,
            999,
            r"C:\Windows\notepad.exe",
            "Notepad",
            "Notes",
            "MON-2-TARGET",
        ));
        let mut mt5 = make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5",
            "MON-2-TARGET",
        );
        mt5.is_iconic = true;
        mt5.is_maximized = true;
        sys.add_window(mt5);
        sys.add_window(make_win(
            40,
            400,
            r"C:\Apps\Shared\shared.exe",
            "SharedClass",
            "Shared App",
            "MON-2-TARGET",
        ));
        sys.foreground_hwnd = Some(30);
        sys.ignore_commands_hwnds.insert(30);

        let mut state_mgr = SceneStateManager::new(None);
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("delayed_foreground_minimize");
        let mut recovery = RecoveryManager::new(jpath.clone());
        let out = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );
        assert_eq!(out.restored_hwnds, vec![20]);
        assert_eq!(out.minimized_hwnds, vec![30]);
        assert_eq!(sys.get_foreground_window(), Some(20));

        // Complete the minimize after Kiri's initial foreground request and simulate the OS
        // activating an unrelated window as part of the delayed foreground handoff.
        sys.simulate_user_minimize(30);
        sys.simulate_user_restore(99);
        let verification = out.verification.unwrap();
        let warnings = verify_switch_results(&verification, &mut recovery, &mut sys);
        assert!(warnings.is_empty());
        assert_eq!(sys.get_foreground_window(), Some(20));
        assert!(sys.query_window(20).unwrap().is_maximized);
        assert!(sys.query_window(20).unwrap().z_order < sys.query_window(40).unwrap().z_order);
        assert!(sys.query_window(40).unwrap().z_order < sys.query_window(99).unwrap().z_order);

        // In the same state, a later user click takes precedence over the pending correction.
        sys.simulate_user_restore(99);
        sys.last_input_tick += 1;
        let warnings = verify_switch_results(&verification, &mut recovery, &mut sys);
        assert!(warnings.is_empty());
        assert_eq!(sys.get_foreground_window(), Some(99));

        let _ = std::fs::remove_file(jpath);
    }

    #[test]
    fn test_switch_trading_environment_maximized_main_window_with_overlay_tools() {
        let mut cfg = setup_standard_config();
        // Add QuickOrder (70) and TickScope (80) to "trade"
        cfg.bindings.push(WindowBinding {
            id: "quick_order".to_string(),
            match_rule: WindowMatch {
                exe_path: r"C:\Program Files\QuickOrder\quick.exe".to_string(),
                window_class: "SunAwtFrame".to_string(),
                title_rule: TitleRule::any(),
                aumid: None,
                monitor_id: None,
            },
            instance_hint: None,
            scene_ids: vec!["trade".to_string()],
            scene_variants: Default::default(),
            always_visible: false,
            enabled: true,
        });
        cfg.bindings.push(WindowBinding {
            id: "tick_scope".to_string(),
            match_rule: WindowMatch {
                exe_path: r"C:\Apps\TickScope\tick.exe".to_string(),
                window_class: "Window Class".to_string(),
                title_rule: TitleRule::any(),
                aumid: None,
                monitor_id: None,
            },
            instance_hint: None,
            scene_ids: vec!["trade".to_string()],
            scene_variants: Default::default(),
            always_visible: false,
            enabled: true,
        });

        let mut sys = FakeWindowSystem::new_dual_monitor();

        // Pre-switch state on MON-2-TARGET:
        // In real Win32 Z-order, topmost is index 0.
        // In trade scene, TickScope (80) is topmost tool, QuickOrder (70) is under it,
        // MT5 (20) is maximized under tools, and Chrome (99) was opened while in another scene.
        let mut ts = make_win(
            80,
            800,
            r"C:\Apps\TickScope\tick.exe",
            "Window Class",
            "TickScope Live",
            "MON-2-TARGET",
        );
        ts.is_iconic = true;
        sys.add_window(ts); // z=0

        let mut qo = make_win(
            70,
            700,
            r"C:\Program Files\QuickOrder\quick.exe",
            "SunAwtFrame",
            "Quick Order Panel",
            "MON-2-TARGET",
        );
        qo.is_iconic = true;
        sys.add_window(qo); // z=1

        let mut mt5 = make_win(
            20,
            200,
            r"C:\Apps\MT5\terminal64.exe",
            "MetaQuotes::MetaTrader::5.00",
            "MT5 - Maximized Chart",
            "MON-2-TARGET",
        );
        mt5.is_iconic = true;
        mt5.is_maximized = true;
        sys.add_window(mt5); // z=2

        let chrome = make_win(
            99,
            999,
            r"C:\Program Files\Google\Chrome\chrome.exe",
            "Chrome_WidgetWin_1",
            "Google Chrome",
            "MON-2-TARGET",
        );
        sys.add_window(chrome); // z=3

        // Chrome (99) is foreground
        sys.foreground_hwnd = Some(99);

        let mut state_mgr = SceneStateManager::new(Some("code".to_string()));
        let mut resolver = BindingResolver::new();
        let jpath = test_journal_path("trade_env_test");
        let mut recovery = RecoveryManager::new(jpath.clone());

        // Switch to "trade"
        let out = execute_scene_switch(
            "trade",
            &cfg,
            &mut state_mgr,
            &mut resolver,
            &mut recovery,
            &mut sys,
            None,
        );

        assert!(out.switched);
        assert_eq!(out.restored_hwnds.len(), 3);
        assert!(!sys.query_window(20).unwrap().is_iconic);
        assert!(!sys.query_window(70).unwrap().is_iconic);
        assert!(!sys.query_window(80).unwrap().is_iconic);

        // All 3 trading windows (20, 70, 80) must be brought in front of Chrome (99)!
        let z_mt5 = sys.windows.iter().position(|w| w.hwnd == 20).unwrap();
        let z_qo = sys.windows.iter().position(|w| w.hwnd == 70).unwrap();
        let z_ts = sys.windows.iter().position(|w| w.hwnd == 80).unwrap();
        let z_chrome = sys.windows.iter().position(|w| w.hwnd == 99).unwrap();

        assert!(z_mt5 < z_chrome, "MT5 (z={}) must be in front of Chrome (z={})", z_mt5, z_chrome);
        assert!(z_qo < z_chrome, "QuickOrder (z={}) must be in front of Chrome (z={})", z_qo, z_chrome);
        assert!(z_ts < z_chrome, "TickScope (z={}) must be in front of Chrome (z={})", z_ts, z_chrome);

        // MT5 is the background maximized window; tools (QO, TS) are in front of MT5!
        assert!(z_ts < z_mt5, "TickScope (z={}) must be in front of MT5 (z={})", z_ts, z_mt5);
        assert!(z_qo < z_mt5, "QuickOrder (z={}) must be in front of MT5 (z={})", z_qo, z_mt5);

        // Topmost tool received foreground focus
        assert_eq!(sys.get_foreground_window(), Some(80));

        let _ = std::fs::remove_file(jpath);
    }
}
