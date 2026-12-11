use super::{OverflowPopup, WM_APP_OVERFLOW_FAN_OPENED};
use crate::config::{RectData, Scene, SceneVariant};
use crate::launcher::paint::GdiplusContext;
use crate::launcher::variant_fan::{FanAxis, FanOutcome, VariantFanHost};
use windows::core::w;
use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, PeekMessageW, HWND_MESSAGE, MSG, PM_REMOVE, WINDOW_EX_STYLE,
    WINDOW_STYLE,
};

struct MessageWindow(HWND);

impl MessageWindow {
    fn new() -> Self {
        unsafe {
            Self(
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(GetModuleHandleW(None).unwrap().into()),
                    None,
                )
                .unwrap(),
            )
        }
    }

    fn take_fan_opened(&self) -> Option<WPARAM> {
        let mut message = MSG::default();
        unsafe {
            PeekMessageW(
                &mut message,
                Some(self.0),
                WM_APP_OVERFLOW_FAN_OPENED,
                WM_APP_OVERFLOW_FAN_OPENED,
                PM_REMOVE,
            )
            .as_bool()
            .then_some(message.wParam)
        }
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

#[test]
fn overflow_drag_and_hold_each_request_status_once_from_the_launcher_host() {
    let bar = MessageWindow::new();
    let host = MessageWindow::new();
    let bar_hwnd = bar.0;
    let mut popup = OverflowPopup::create(bar_hwnd, host.0, GdiplusContext::init()).unwrap();
    let scene = Scene {
        variants: ["Mail", "Calendar"]
            .into_iter()
            .map(|name| SceneVariant {
                id: name.into(),
                name: name.into(),
                representative_binding_id: None,
                desktop_monitor_ids: Vec::new(),
            })
            .collect(),
        ..Scene::default()
    };
    let anchor = RectData {
        left: -19500,
        top: -19500,
        right: -19400,
        bottom: -19440,
    };
    let work_area = RectData {
        left: -20000,
        top: -20000,
        right: -18976,
        bottom: -19232,
    };
    let open_gestures: [fn(&mut VariantFanHost, i32, i32) -> FanOutcome; 2] =
        [VariantFanHost::on_move, VariantFanHost::on_hold_timer];

    for update in open_gestures {
        assert!(popup.variant_fan.begin_press(
            &scene,
            anchor,
            work_area,
            FanAxis::Horizontal,
            96,
            anchor.left,
            anchor.top,
            popup.app_icons.clone(),
        ));
        assert!(host.take_fan_opened().is_none());

        let gesture_step = |fan: &mut VariantFanHost| update(fan, anchor.left + 60, anchor.top);
        assert!(popup.apply_fan_update(gesture_step));
        assert!(popup.variant_fan.is_visible());
        assert_eq!(host.take_fan_opened(), Some(WPARAM(bar_hwnd.0 as usize)));
        assert!(bar.take_fan_opened().is_none());

        assert!(!popup.apply_fan_update(gesture_step));
        assert!(host.take_fan_opened().is_none());
        assert_eq!(popup.variant_fan.cancel(), FanOutcome::Cancelled);
    }

    unsafe { DestroyWindow(popup.hwnd) }.unwrap();
}

#[test]
fn oversized_overflow_scrolls_to_the_last_scene_with_wheel_and_scrollbar() {
    use super::WM_APP_OVERFLOW_SELECT;
    use crate::launcher::app_icons::LauncherIcons;
    use std::rc::Rc;
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, SendMessageW, HTVSCROLL, SB_BOTTOM, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_VSCROLL,
    };

    fn point(x: i32, y: i32) -> LPARAM {
        LPARAM(((y as u16 as isize) << 16) | x as u16 as isize)
    }

    let bar = MessageWindow::new();
    let mut popup = OverflowPopup::create(bar.0, bar.0, GdiplusContext::init()).unwrap();
    let work_area = RectData {
        left: -20000,
        top: -20000,
        right: -19850,
        bottom: -19860,
    };
    let anchor = RectData {
        left: -19960,
        top: -19894,
        right: -19926,
        bottom: -19860,
    };
    let scene_count = 12;
    let scenes: Vec<_> = (0..scene_count)
        .map(|index| Scene {
            id: format!("scene-{index}"),
            name: format!("Scene {index}"),
            ..Scene::default()
        })
        .collect();
    let icons = Rc::new(LauncherIcons::default());

    popup.toggle_or_show(scenes.clone(), None, anchor, work_area, 144, icons.clone());
    unsafe {
        let hwnd = popup.hwnd;
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds).unwrap();
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (work_area.left, work_area.top, work_area.right, work_area.bottom),
        );
        assert_ne!(GetForegroundWindow(), hwnd);
        assert!(popup.width < popup.window_width);
        let viewport = popup.viewport();
        let scrollbar_point = point(bounds.left + popup.width + 1, bounds.top + 40);
        assert_eq!(
            SendMessageW(hwnd, WM_NCHITTEST, None, Some(scrollbar_point)).0,
            HTVSCROLL as isize,
        );

        let first_point = point(viewport.left + 10, viewport.top + 10);
        let _ = SendMessageW(hwnd, WM_MOUSEMOVE, None, Some(first_point));
        let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, None, Some(first_point));
        assert_eq!(popup.hovered_idx, Some(0));
        assert_eq!(popup.pressed, Some(0));
        let screen_point = point(bounds.left + viewport.left + 10, bounds.top + viewport.top + 10);
        let wheel_down = WPARAM((-120_i16 as u16 as usize) << 16);
        let _ = SendMessageW(hwnd, WM_MOUSEWHEEL, Some(wheel_down), Some(screen_point));
        assert_eq!(popup.scroll, popup.row_height());
        assert_eq!(popup.hit_test(first_point), Some(1));
        assert_eq!(popup.hovered_idx, None);
        assert_eq!(popup.pressed, None);
        let _ = SendMessageW(hwnd, WM_LBUTTONUP, None, Some(first_point));
        assert!(popup.is_visible());

        let _ = SendMessageW(hwnd, WM_VSCROLL, Some(WPARAM(SB_BOTTOM.0 as usize)), None);
        let _ = SendMessageW(hwnd, WM_PAINT, None, None);
        assert_eq!(popup.scroll, popup.max_scroll());
        assert!(popup.row_screen_rect(0).is_none());
        let clipped_first_row = popup.row_screen_rect(popup.visible_rows().start).unwrap();
        assert_eq!(clipped_first_row.top, bounds.top + viewport.top);
        assert!(clipped_first_row.height() < popup.row_height());

        let last_index = scene_count - 1;
        let last_row = popup.row_view_rect(last_index);
        let last_point = point(last_row.left + 10, last_row.top + 10);
        assert_eq!(popup.hit_test(last_point), Some(last_index));
        assert_eq!(
            popup.row_screen_rect(last_index).unwrap().bottom,
            bounds.top + viewport.bottom,
        );
        let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, None, Some(last_point));
        let _ = SendMessageW(hwnd, WM_LBUTTONUP, None, Some(last_point));
        let mut selection = MSG::default();
        assert!(PeekMessageW(
            &mut selection,
            Some(bar.0),
            WM_APP_OVERFLOW_SELECT,
            WM_APP_OVERFLOW_SELECT,
            PM_REMOVE,
        )
        .as_bool());
        assert_eq!(selection.wParam, WPARAM(last_index));
        assert!(!popup.is_visible());

        popup.toggle_or_show(scenes[..2].to_vec(), None, anchor, work_area, 144, icons);
        assert_eq!(popup.scroll, 0);
        assert_eq!(popup.max_scroll(), 0);
        assert_eq!(popup.width, popup.window_width);
        popup.hide();
        DestroyWindow(hwnd).unwrap();
    }
}
