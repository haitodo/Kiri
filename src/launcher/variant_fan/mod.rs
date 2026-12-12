//! Interactive directional fan menu for switching scene variants without stealing focus.

#[cfg(windows)]
mod bitmap;
pub mod geometry;
pub mod gesture;
#[cfg(windows)]
mod loader;
#[cfg(windows)]
pub(super) use loader::{FanLoader, WM_APP_FAN_READY};
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod window;

pub use geometry::{FanAxis, FanLayout};
pub use gesture::{GestureEvent, GesturePhase, VariantGesture, HOLD_OPEN_DELAY_MS};

#[cfg(windows)]
use self::window::VariantFanWindow;
#[cfg(windows)]
use crate::config::RectData;
use crate::config::{Scene, WindowBinding};
use crate::launcher::app_icons::representative_binding;
#[cfg(windows)]
use crate::launcher::app_icons::LauncherIcons;
#[cfg(windows)]
use crate::launcher::paint::GdiplusContext;
#[cfg(windows)]
use crate::platform::monitors::dip_to_px;
use crate::platform::{WindowInstance, WindowSystem};
use crate::scenes::bindings::BindingResolver;
#[cfg(windows)]
use std::rc::Rc;
#[cfg(windows)]
use std::sync::Arc;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowStatus {
    Open,
    Missing,
    Unknown,
}

pub(super) type WindowSnapshot = OnceLock<Option<Vec<WindowInstance>>>;

impl WindowStatus {
    pub(super) fn for_binding(
        binding: Option<&WindowBinding>,
        resolver: &BindingResolver,
        enumerate: impl FnOnce() -> Option<Vec<WindowInstance>>,
        snapshot: &WindowSnapshot,
    ) -> Self {
        let Some(binding) = binding else {
            return Self::Unknown;
        };
        let Some(windows) = snapshot.get_or_init(enumerate) else {
            return Self::Unknown;
        };
        if resolver.has_matching_window(binding, windows) {
            Self::Open
        } else {
            Self::Missing
        }
    }
}

fn window_statuses(
    scene: &Scene,
    bindings: &[WindowBinding],
    resolver: &BindingResolver,
    enumerate: impl Fn() -> Option<Vec<WindowInstance>>,
    snapshot: &WindowSnapshot,
) -> Vec<WindowStatus> {
    scene
        .variants
        .iter()
        .map(|variant| {
            WindowStatus::for_binding(
                representative_binding(scene, Some(&variant.id), bindings),
                resolver,
                &enumerate,
                snapshot,
            )
        })
        .collect()
}

#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FanOutcome {
    None,
    Opened,
    Updated,
    EnteredSticky,
    ClickDefault {
        scene_id: String,
    },
    CommitVariant {
        scene_id: String,
        variant_id: String,
    },
    Cancelled,
}

#[cfg(windows)]
struct ActiveFanSession {
    scene: Arc<Scene>,
    app_icons: Rc<LauncherIcons>,
    preferred_index: Option<usize>,
    details: Option<Arc<OnceLock<loader::FanDetails>>>,
    anchor_screen: RectData,
    work_area: RectData,
    axis: FanAxis,
    layout: Option<FanLayout>,
    dpi: u32,
}

#[cfg(windows)]
pub struct VariantFanHost {
    gdiplus: GdiplusContext,
    window: Option<VariantFanWindow>,
    gesture: VariantGesture,
    session: Option<ActiveFanSession>,
}

#[cfg(windows)]
impl VariantFanHost {
    pub fn new(gdiplus: GdiplusContext) -> Self {
        Self {
            gdiplus,
            window: None,
            gesture: VariantGesture::default(),
            session: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.gesture.phase() != GesturePhase::Idle
    }

    pub fn is_visible(&self) -> bool {
        self.gesture.is_fan_visible()
    }

    pub fn is_sticky(&self) -> bool {
        self.gesture.phase() == GesturePhase::Sticky
    }

    pub fn active_scene_id(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.scene.id.as_str())
    }

    fn ensure_window(&mut self) -> Option<&mut VariantFanWindow> {
        if self.window.is_none() {
            self.window = VariantFanWindow::create(self.gdiplus.clone()).ok();
        }
        self.window.as_mut()
    }

    fn build_session(
        &mut self,
        scene: &Scene,
        anchor_screen: RectData,
        work_area: RectData,
        axis: FanAxis,
        dpi: u32,
        app_icons: Rc<LauncherIcons>,
    ) -> Option<ActiveFanSession> {
        if scene.variants.len() < 2 {
            return None;
        }
        self.hide_window();
        let preferred_index = scene
            .preferred_variant()
            .and_then(|pref| scene.variants.iter().position(|v| v.id == pref.id));
        Some(ActiveFanSession {
            scene: Arc::new(scene.clone()),
            app_icons,
            preferred_index,
            details: None,
            anchor_screen,
            work_area,
            axis,
            layout: None,
            dpi: dpi.max(96),
        })
    }

    // Capture the mouse first. Normal clicks never create an overlay, measure
    // text, allocate the backing surface or start the details worker.
    fn prepare_layout(&mut self) {
        if self.session.as_ref().is_none_or(|s| s.layout.is_some()) {
            return;
        }
        let _ = self.ensure_window();
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let widths = self
            .window
            .as_mut()
            .map(|w| w.measure_label_widths(&s.scene, s.dpi))
            .unwrap_or_else(|| vec![dip_to_px(72, s.dpi); s.scene.variants.len()]);
        s.layout = Some(FanLayout::compute(
            s.anchor_screen,
            &widths,
            s.work_area,
            s.axis,
            s.dpi,
        ));
    }

    pub(super) fn begin_press(
        &mut self,
        scene: &Scene,
        anchor_screen: RectData,
        work_area: RectData,
        axis: FanAxis,
        dpi: u32,
        press_x: i32,
        press_y: i32,
        app_icons: Rc<LauncherIcons>,
    ) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};

        let Some(session) =
            self.build_session(scene, anchor_screen, work_area, axis, dpi, app_icons)
        else {
            return false;
        };
        let (sys_dx, sys_dy) =
            unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        let min_drag = dip_to_px(5, dpi.max(96));
        let sticky_pad = dip_to_px(4, dpi.max(96));
        self.session = Some(session);
        self.gesture.begin_press(
            press_x,
            press_y,
            sys_dx.max(min_drag),
            sys_dy.max(min_drag),
            sticky_pad,
        );
        true
    }

    pub(super) fn open_sticky_keyboard(
        &mut self,
        scene: &Scene,
        anchor_screen: RectData,
        work_area: RectData,
        axis: FanAxis,
        dpi: u32,
        app_icons: Rc<LauncherIcons>,
    ) -> bool {
        let Some(session) =
            self.build_session(scene, anchor_screen, work_area, axis, dpi, app_icons)
        else {
            return false;
        };
        let initial = session.preferred_index.or(Some(0));
        let sticky_pad = dip_to_px(4, dpi.max(96));
        self.session = Some(session);
        self.prepare_layout();
        self.gesture.open_sticky(initial, sticky_pad);
        self.render_current();
        true
    }

    pub fn on_hold_timer(&mut self, cursor_x: i32, cursor_y: i32) -> FanOutcome {
        self.prepare_layout();
        let Some(layout) = self.session.as_ref().and_then(|s| s.layout.as_ref()) else {
            return FanOutcome::None;
        };
        let ev = self.gesture.on_hold_timer(cursor_x, cursor_y, layout);
        self.apply_event(ev)
    }

    pub fn on_move(&mut self, cursor_x: i32, cursor_y: i32) -> FanOutcome {
        if self.gesture.starts_drag(cursor_x, cursor_y) {
            self.prepare_layout();
        }
        let layout = self.session.as_ref().and_then(|s| s.layout.as_ref());
        let ev = self.gesture.on_move(cursor_x, cursor_y, layout);
        self.apply_event(ev)
    }

    pub fn on_down(&mut self, cursor_x: i32, cursor_y: i32) -> FanOutcome {
        let Some(layout) = self.session.as_ref().and_then(|s| s.layout.as_ref()) else {
            return FanOutcome::None;
        };
        let ev = self.gesture.on_down(cursor_x, cursor_y, layout);
        self.apply_event(ev)
    }

    pub fn on_up(&mut self, cursor_x: i32, cursor_y: i32) -> FanOutcome {
        let layout = self.session.as_ref().and_then(|s| s.layout.as_ref());
        let ev = self.gesture.on_up(cursor_x, cursor_y, layout);
        self.apply_event(ev)
    }

    pub fn on_key(&mut self, vk: u16) -> FanOutcome {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
        };
        if !self.is_active() {
            return FanOutcome::None;
        }
        if vk == VK_ESCAPE.0 {
            return self.cancel();
        }
        if !self.is_sticky() {
            return FanOutcome::None;
        }
        let count = self.session.as_ref().map_or(0, |s| s.scene.variants.len());
        let ev = if vk == VK_LEFT.0 || vk == VK_UP.0 {
            self.gesture.step_sticky_selection(-1, count)
        } else if vk == VK_RIGHT.0 || vk == VK_DOWN.0 {
            self.gesture.step_sticky_selection(1, count)
        } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
            self.gesture.confirm_sticky()
        } else if (b'1'..=b'9').contains(&(vk as u8)) {
            let idx = (vk as u8 - b'1') as usize;
            if idx < count {
                let _ = self.gesture.set_sticky_selection(idx, count);
                self.gesture.confirm_sticky()
            } else {
                GestureEvent::None
            }
        } else {
            GestureEvent::None
        };
        self.apply_event(ev)
    }

    pub fn cancel(&mut self) -> FanOutcome {
        let ev = self.gesture.on_cancel();
        self.apply_event(ev)
    }

    /// The first frame and input never wait for desktop enumeration or icon extraction.
    pub(super) fn request_details(
        &mut self,
        loader: &mut FanLoader,
        owner: windows::Win32::Foundation::HWND,
        bindings: &[WindowBinding],
        resolver: &BindingResolver,
        snapshot: Option<&Arc<WindowSnapshot>>,
    ) {
        use crate::launcher::paint::is_builtin_icon;
        use crate::platform::windows::Win32WindowSystem;

        if !self.is_visible() {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if session.details.is_some() {
            return;
        }
        let scene = &session.scene;
        let sources: Vec<_> = scene
            .variants
            .iter()
            .map(|variant| session.app_icons.for_variant(scene, &variant.id).cloned())
            .collect();
        let bindings: Vec<_> = bindings
            .iter()
            .filter(|b| b.enabled && b.belongs_to_scene(&scene.id))
            .cloned()
            .collect();
        if bindings.is_empty()
            && sources.iter().all(Option::is_none)
            && (scene.icon.is_empty() || is_builtin_icon(&scene.icon))
        {
            return;
        }
        let resolver = resolver.clone();
        let scene = scene.clone();
        let snapshot = snapshot.cloned().unwrap_or_default();
        loader.load(
            owner,
            session.details.insert(Arc::default()),
            session.dpi,
            scene.icon.clone(),
            sources,
            move || {
                if bindings.is_empty() {
                    return Vec::new();
                }
                // COM objects stay in the apartment that created them.
                window_statuses(
                    &scene,
                    &bindings,
                    &resolver,
                    || Win32WindowSystem::new().enumerate_windows_for_matching(),
                    &snapshot,
                )
            },
        );
    }

    pub(super) fn render_current(&mut self) {
        if !self.is_visible() {
            return;
        }
        let selected = self.gesture.selected_index();
        let _ = self.ensure_window();
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let details = session.details.as_ref().and_then(|result| result.get());
        if let (Some(window), Some(layout)) = (&mut self.window, &session.layout) {
            let content = window::FanContent {
                scene: &session.scene,
                preferred_index: session.preferred_index,
                dpi: session.dpi,
                details,
            };
            window.render(layout, selected, &content);
        }
    }

    fn hide_window(&mut self) {
        if let Some(ref mut window) = self.window {
            window.hide();
        }
    }

    fn apply_event(&mut self, ev: GestureEvent) -> FanOutcome {
        match ev {
            GestureEvent::None => FanOutcome::None,
            GestureEvent::OpenFan { .. } => {
                self.render_current();
                FanOutcome::Opened
            }
            GestureEvent::SelectionChanged { .. } => {
                if self.gesture.is_fan_visible() {
                    self.render_current();
                }
                FanOutcome::Updated
            }
            GestureEvent::EnterSticky { .. } => {
                self.render_current();
                FanOutcome::EnteredSticky
            }
            GestureEvent::ClickDefault => {
                self.hide_window();
                let scene_id = self
                    .session
                    .take()
                    .map(|s| s.scene.id.clone())
                    .unwrap_or_default();
                if scene_id.is_empty() {
                    FanOutcome::None
                } else {
                    FanOutcome::ClickDefault { scene_id }
                }
            }
            GestureEvent::Commit { variant_index } => {
                self.hide_window();
                let session = self.session.take();
                if let Some(s) = session {
                    if let Some(variant) = s.scene.variants.get(variant_index) {
                        return FanOutcome::CommitVariant {
                            scene_id: s.scene.id.clone(),
                            variant_id: variant.id.clone(),
                        };
                    }
                }
                FanOutcome::Cancelled
            }
            GestureEvent::Cancel => {
                self.hide_window();
                self.session = None;
                FanOutcome::Cancelled
            }
        }
    }
}
