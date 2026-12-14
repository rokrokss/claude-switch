//! Bringing a signed clone back to the front after a click on one of its
//! notifications.
//!
//! A clone posts its notifications under the vendor's bundle identifier, which
//! it shares with the stock app. A click on one does reach the clone: macOS
//! hands the response to the process that posted it, and the clone comes to the
//! front. But macOS then also opens the app it has registered for that
//! identifier, `/Applications/Claude.app`, and the stock instance takes the
//! front from the clone. Measured on macOS 27 with Claude 19.9903.1, usernoted
//! logged "Bringing app com.anthropic.claudefordesktop front for response with
//! URL: file:///Applications/Claude.app/", and the stock app came forward 21 ms
//! after the clone.
//!
//! Nothing in the clone can be changed to prevent that without breaking its
//! signature, so the clone watch puts it right from outside: when an instance
//! of an app is activated within [`TAKEOVER`] of a signed clone of the same
//! app, the clone is brought back. Nobody switches between two apps that fast
//! by hand.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How soon after a clone was activated another instance of the same app taking
/// the front counts as taking it over. The takeover measured took 21 ms; the
/// rest is room for a busy machine.
pub const TAKEOVER: Duration = Duration::from_millis(500);

/// How long after bringing a clone back no other is brought back. The clone's
/// own activation that follows must not read as a clone being taken over by
/// another, or two clones could take turns forever.
const COOLDOWN: Duration = Duration::from_secs(1);

/// An app taking the front.
#[derive(Debug, Clone)]
pub struct Activation {
    pub pid: i32,
    pub bundle_id: Option<String>,
    pub bundle_path: Option<PathBuf>,
    pub at: Instant,
}

/// What the watch remembers between activations.
#[derive(Debug, Default)]
pub struct Refocus {
    last: Option<Activation>,
    brought_back_at: Option<Instant>,
}

impl Refocus {
    /// Takes `current`, the app that just took the front, and says which clone
    /// to bring back, if one was taken over. `is_clone` says whether a bundle is
    /// a signed clone the watch looks after.
    pub fn activated(
        &mut self,
        current: Activation,
        is_clone: impl Fn(&Path) -> bool,
    ) -> Option<i32> {
        let previous = self.last.replace(current.clone())?;
        if self
            .brought_back_at
            .is_some_and(|at| current.at.duration_since(at) < COOLDOWN)
        {
            return None;
        }
        let taken_over = previous.pid != current.pid
            && previous.bundle_id.is_some()
            && previous.bundle_id == current.bundle_id
            && current.at.duration_since(previous.at) <= TAKEOVER
            && previous.bundle_path.as_deref().is_some_and(is_clone);
        if !taken_over {
            return None;
        }
        self.brought_back_at = Some(current.at);
        Some(previous.pid)
    }
}

/// Watch which app takes the front, and bring a clone back whenever
/// [`Refocus`] says it was taken over. Delivered on the main run loop, which
/// the caller must run. Keep the returned observer for as long as this should
/// go on.
#[cfg(target_os = "macos")]
pub fn observe(
    is_clone: impl Fn(&Path) -> bool + 'static,
) -> objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>> {
    use std::cell::RefCell;
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceDidActivateApplicationNotification};
    use objc2_foundation::{NSNotification, NSOperationQueue};

    let refocus = RefCell::new(Refocus::default());
    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
        // SAFETY: the center passes the notification it is posting.
        let Some(current) = activation(unsafe { notification.as_ref() }) else {
            return;
        };
        let taken_from = current.clone();
        if let Some(pid) = refocus.borrow_mut().activated(current, &is_clone) {
            bring_back(pid, &taken_from);
        }
    });
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: AppKit's own constant name; the block runs on the main queue, the
    // thread it was made on.
    unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidActivateApplicationNotification),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    }
}

/// The app a `NSWorkspaceDidActivateApplicationNotification` is about.
#[cfg(target_os = "macos")]
fn activation(notification: &objc2_foundation::NSNotification) -> Option<Activation> {
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSRunningApplication, NSWorkspaceApplicationKey};

    // SAFETY: AppKit's own constant key.
    let key: &AnyObject = unsafe { NSWorkspaceApplicationKey };
    let app = notification
        .userInfo()?
        .objectForKey(key)?
        .downcast::<NSRunningApplication>()
        .ok()?;
    Some(Activation {
        pid: app.processIdentifier(),
        bundle_id: app.bundleIdentifier().map(|id| id.to_string()),
        bundle_path: app
            .bundleURL()
            .and_then(|url| url.path())
            .map(|path| PathBuf::from(path.to_string())),
        at: Instant::now(),
    })
}

/// Bring the clone running as `pid` back to the front, unless it has quit.
#[cfg(target_os = "macos")]
fn bring_back(pid: i32, taken_from: &Activation) {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};

    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return;
    };
    if app.isTerminated() {
        return;
    }
    // Measured to work from this LaunchAgent, which is never the active app.
    #[allow(deprecated)]
    app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
    eprintln!(
        "claude-switch: brought the clone back to the front (pid {pid}) after {} (pid {}) took it",
        taken_from.bundle_path.as_deref().map_or_else(
            || "another instance".into(),
            |path| path.display().to_string()
        ),
        taken_from.pid,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = "com.anthropic.claudefordesktop";
    const STOCK: &str = "/Applications/Claude.app";
    const CLONE_L: &str = "/profiles/l/app.noindex/Claude (l).app";
    const CLONE_K: &str = "/profiles/k/app.noindex/Claude (k).app";

    fn is_clone(path: &Path) -> bool {
        path.to_str()
            .is_some_and(|path| path.contains("app.noindex"))
    }

    fn at(start: Instant, ms: u64, pid: i32, bundle_id: &str, path: &str) -> Activation {
        Activation {
            pid,
            bundle_id: Some(bundle_id.into()),
            bundle_path: Some(PathBuf::from(path)),
            at: start + Duration::from_millis(ms),
        }
    }

    #[test]
    fn the_stock_app_taking_the_front_from_a_clone_brings_the_clone_back() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        assert_eq!(
            refocus.activated(at(start, 0, 35541, CLAUDE, CLONE_L), is_clone),
            None
        );
        assert_eq!(
            refocus.activated(at(start, 21, 31305, CLAUDE, STOCK), is_clone),
            Some(35541)
        );
    }

    #[test]
    fn a_switch_slower_than_a_takeover_is_left_alone() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        refocus.activated(at(start, 0, 35541, CLAUDE, CLONE_L), is_clone);
        assert_eq!(
            refocus.activated(at(start, 501, 31305, CLAUDE, STOCK), is_clone),
            None
        );
    }

    #[test]
    fn only_a_clone_is_brought_back() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        refocus.activated(at(start, 0, 31305, CLAUDE, STOCK), is_clone);
        assert_eq!(
            refocus.activated(at(start, 21, 35541, CLAUDE, CLONE_L), is_clone),
            None,
            "the stock app is never brought back"
        );
    }

    #[test]
    fn another_app_taking_the_front_is_left_alone() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        refocus.activated(at(start, 0, 35541, CLAUDE, CLONE_L), is_clone);
        assert_eq!(
            refocus.activated(
                at(
                    start,
                    21,
                    6161,
                    "com.openai.codex",
                    "/Applications/Codex.app"
                ),
                is_clone
            ),
            None
        );
    }

    #[test]
    fn an_app_without_a_bundle_id_is_never_a_sibling() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        let nameless = |ms, pid, path: &str| Activation {
            bundle_id: None,
            ..at(start, ms, pid, CLAUDE, path)
        };
        refocus.activated(nameless(0, 35541, CLONE_L), is_clone);
        assert_eq!(
            refocus.activated(nameless(21, 31305, STOCK), is_clone),
            None
        );
    }

    #[test]
    fn the_same_process_activating_again_is_no_takeover() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        refocus.activated(at(start, 0, 35541, CLAUDE, CLONE_L), is_clone);
        assert_eq!(
            refocus.activated(at(start, 21, 35541, CLAUDE, CLONE_L), is_clone),
            None
        );
    }

    #[test]
    fn the_clone_coming_back_does_not_start_two_clones_taking_turns() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        refocus.activated(at(start, 0, 35541, CLAUDE, CLONE_L), is_clone);
        assert_eq!(
            refocus.activated(at(start, 21, 40000, CLAUDE, CLONE_K), is_clone),
            Some(35541)
        );
        // L coming back, which would otherwise read as K being taken over.
        assert_eq!(
            refocus.activated(at(start, 30, 35541, CLAUDE, CLONE_L), is_clone),
            None
        );
    }

    #[test]
    fn a_later_takeover_is_put_right_again() {
        let start = Instant::now();
        let mut refocus = Refocus::default();
        refocus.activated(at(start, 0, 35541, CLAUDE, CLONE_L), is_clone);
        refocus.activated(at(start, 21, 31305, CLAUDE, STOCK), is_clone);
        refocus.activated(at(start, 30, 35541, CLAUDE, CLONE_L), is_clone);
        refocus.activated(at(start, 5_000, 35541, CLAUDE, CLONE_L), is_clone);
        assert_eq!(
            refocus.activated(at(start, 5_020, 31305, CLAUDE, STOCK), is_clone),
            Some(35541)
        );
    }
}
