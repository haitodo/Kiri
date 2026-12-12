//! One lazy, event-driven worker shared by all launcher surfaces. A slow shell
//! extension or desktop query must never stall the thread running the input hooks.

use super::{bitmap::Bitmap, geometry::PILL_ICON_SIZE_DIP, WindowStatus};
use crate::launcher::app_icons::AppIconSource;
use crate::launcher::paint::{draw_scene_image, is_builtin_icon, GdiThemeCache};
use crate::platform::monitors::dip_to_px;
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::GdiPlus::RectF;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub(in crate::launcher) const WM_APP_FAN_READY: u32 = 0x8000 + 18;

#[derive(Default)]
pub(super) struct FanDetails {
    pub statuses: Vec<WindowStatus>,
    pub icons: Vec<Option<Vec<u8>>>,
}

type Task = Box<dyn FnOnce(&mut GdiThemeCache) + Send>;

#[derive(Default)]
pub(in crate::launcher) struct FanLoader {
    pending: Arc<Mutex<Option<Task>>>,
    wake: Option<mpsc::SyncSender<()>>,
}

impl FanLoader {
    fn submit(&mut self, task: Task) {
        // Only the most recent drag can own capture. Never queue a backlog of
        // scans, and never hold the slot lock during any Windows API call.
        *self.pending.lock().unwrap() = Some(task);
        if let Some(wake) = &self.wake {
            match wake.try_send(()) {
                Ok(()) | Err(mpsc::TrySendError::Full(())) => return,
                Err(mpsc::TrySendError::Disconnected(())) => {}
            }
        }
        let (wake, rx) = mpsc::sync_channel(1);
        let pending = self.pending.clone();
        let worker = std::thread::Builder::new()
            .name("Kiri fan".into())
            .spawn(move || {
                let mut cache = GdiThemeCache::new(96);
                loop {
                    let task = pending.lock().unwrap().take();
                    if let Some(task) = task {
                        task(&mut cache);
                    }
                    if rx.recv().is_err() {
                        break;
                    }
                }
            });
        if worker.is_ok() {
            self.wake = Some(wake);
        } else {
            self.pending.lock().unwrap().take();
        }
    }

    pub(super) fn load(
        &mut self,
        owner: HWND,
        result: &Arc<OnceLock<FanDetails>>,
        dpi: u32,
        fallback: String,
        sources: Vec<Option<AppIconSource>>,
        statuses: impl FnOnce() -> Vec<WindowStatus> + Send + 'static,
    ) {
        let result = Arc::downgrade(result);
        let owner = owner.0 as usize;
        self.submit(Box::new(move |cache| {
            if result.strong_count() == 0 {
                return;
            }
            let statuses = statuses();
            let mut icons = Vec::with_capacity(sources.len());
            let size = dip_to_px(PILL_ICON_SIZE_DIP, dpi);
            cache.ensure_dpi(dpi);
            for source in sources {
                if result.strong_count() == 0 {
                    return;
                }
                let icon = load_icon(cache, size, &fallback, source.as_ref());
                icons.push(icon);
            }
            // The message is only a wake-up. No pointer or data from a closed
            // session can be applied to a new fan (even on a recycled HWND).
            if let Some(result) = result.upgrade() {
                let _ = result.set(FanDetails { statuses, icons });
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(owner as *mut _)),
                        WM_APP_FAN_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }));
    }
}

fn load_icon(
    cache: &mut GdiThemeCache,
    size: i32,
    fallback: &str,
    source: Option<&AppIconSource>,
) -> Option<Vec<u8>> {
    if source.is_none() && (fallback.is_empty() || is_builtin_icon(fallback)) {
        return None;
    }
    let mut icon = Bitmap::new(size, size)?;
    let square = RectF {
        X: 0.0,
        Y: 0.0,
        Width: size as f32,
        Height: size as f32,
    };
    let ok = unsafe { icon.paint(|g| draw_scene_image(g, cache, square, fallback, source)) };
    ok.then(|| icon.into_pixels())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn blocked_lookup_does_not_queue_obsolete_drags() {
        let mut loader = FanLoader::default();
        let timeout = Duration::from_secs(5);
        let (started, started_rx) = mpsc::channel();
        let (resume, resume_rx) = mpsc::channel();
        let (scans, scans_rx) = mpsc::channel();
        let first = Arc::default();
        loader.load(
            HWND::default(),
            &first,
            96,
            String::new(),
            vec![],
            move || {
                started.send(std::thread::current().id()).unwrap();
                resume_rx.recv_timeout(timeout).unwrap();
                vec![WindowStatus::Open]
            },
        );
        let worker = started_rx.recv_timeout(timeout).unwrap();
        assert_ne!(worker, std::thread::current().id());
        drop(first);

        // Simulate many opens before the shell responds to the first lookup.
        // Keep all result slots alive to also verify the queue itself is bounded.
        let results: Vec<_> = (0..100)
            .map(|i| {
                let result = Arc::default();
                let scans = scans.clone();
                loader.load(
                    HWND::default(),
                    &result,
                    96,
                    String::new(),
                    vec![],
                    move || {
                        scans.send((i, std::thread::current().id())).unwrap();
                        vec![WindowStatus::Missing]
                    },
                );
                result
            })
            .collect();
        assert!(results.iter().all(|r| r.get().is_none()));
        resume.send(()).unwrap();
        assert_eq!(scans_rx.recv_timeout(timeout).unwrap(), (99, worker));
    }

    #[test]
    fn extracted_icon_is_a_small_premultiplied_image() {
        let mut cache = GdiThemeCache::new(144);
        let source = AppIconSource::Executable(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("logo/icon.ico")
                .to_str()
                .unwrap()
                .into(),
        );
        let icon = load_icon(&mut cache, 23, "code", Some(&source)).unwrap();
        assert_eq!(icon.len(), 23 * 23 * 4);
        let (pixels, _) = icon.as_chunks::<4>();
        assert!(pixels.iter().any(|p| p[3] != 0));
        assert!(pixels.iter().all(|p| p[..3].iter().all(|&c| c <= p[3])));
        assert!(load_icon(&mut cache, 23, "code", None).is_none());
    }
}
