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
