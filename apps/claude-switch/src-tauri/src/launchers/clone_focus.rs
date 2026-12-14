//! Bringing a signed clone back to the front after a click on one of its
//! notifications.
//!
//! A clone posts its notifications under the vendor's bundle identifier, which
//! it shares with the stock app. A click on one can reach the clone: macOS may
//! hand the response to the process that posted it, and the clone comes to the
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
//!
//! Often the click doesn't reach the clone at all. usernoted hands it to one
//! process per bundle identifier, and which one is its own business: on the same
//! day it gave one click to the clone that posted the notification, then the
//! next five, for the same clone's sessions, to the stock app. The clone never
//! comes forward, so there is no takeover to undo. For those the watch follows
//! usernoted's log for the click ([`parse_click`]), and when the notification is
//! about a local Claude Code session ([`local_session`]) that a watched profile
//! has, it brings that profile's clone forward. The clone never hears of the
//! click, so it comes forward without opening the session.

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

/// How usernoted's log message about handing a click to an app begins.
const CLICK_PREFIX: &str = "Notifying UserNotifications client ";

/// A click on a notification, as usernoted logs it when it hands the click to
/// an app.
#[derive(Debug, PartialEq, Eq)]
pub struct Click {
    /// The bundle identifier the notification was posted under.
    pub bundle_id: String,
    /// The process usernoted handed the click to.
    pub pid: i32,
    /// The notification's request identifier, chosen by the app that posted it.
    pub request: String,
}

/// Pure: the click a usernoted log message records, if it records one. Measured
/// on macOS 27, the message reads `Notifying UserNotifications client
/// <bundle>:<pid> about response <NotificationRecord app:"<bundle>" …
/// req:"<request>" …>`.
pub fn parse_click(message: &str) -> Option<Click> {
    let (client, record) = message
        .strip_prefix(CLICK_PREFIX)?
        .split_once(" about response ")?;
    let (bundle_id, pid) = client.rsplit_once(':')?;
    let request = record.split_once("req:\"")?.1.split_once('"')?.0;
    Some(Click {
        bundle_id: bundle_id.into(),
        pid: pid.parse().ok()?,
        request: request.into(),
    })
}

/// Pure: the local Claude Code session a Claude notification is about, as the
/// name its record is saved under (`local_<id>`), for the kinds of notification
/// that name one: `idle-local_<id>` (a session finished its turn) and
/// `scheduled-local_<id>`. Other kinds (`idle-session_…`, `permission-…`,
/// `ask-question-…`) name nothing a profile keeps on disk.
pub fn local_session(request: &str) -> Option<&str> {
    ["idle-", "scheduled-"]
        .iter()
        .find_map(|kind| request.strip_prefix(kind))
        .filter(|session| {
            session.len() > "local_".len()
                && session.starts_with("local_")
                && session
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// Whether the Claude data directory `gui_data` keeps the local session
/// `session`: Claude saves each as
/// `claude-code-sessions/<account>/<organization>/<session>.json`.
pub fn has_local_session(gui_data: &Path, session: &str) -> bool {
    let file = format!("{session}.json");
    let dirs = |dir: &Path| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
    };
    dirs(&gui_data.join("claude-code-sessions"))
        .any(|account| dirs(&account).any(|organization| organization.join(&file).is_file()))
}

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

/// Bring the app running as `pid` to the front, unless it has quit. Returns
/// whether it was asked to.
#[cfg(target_os = "macos")]
fn activate(pid: i32) -> bool {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};

    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return false;
    };
    if app.isTerminated() {
        return false;
    }
    // Measured to work from this LaunchAgent, which is never the active app.
    #[allow(deprecated)]
    app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
    true
}

/// Bring the clone running as `pid` back to the front, unless it has quit.
#[cfg(target_os = "macos")]
fn bring_back(pid: i32, taken_from: &Activation) {
    if !activate(pid) {
        return;
    }
    eprintln!(
        "claude-switch: brought the clone back to the front (pid {pid}) after {} (pid {}) took it",
        taken_from.bundle_path.as_deref().map_or_else(
            || "another instance".into(),
            |path| path.display().to_string()
        ),
        taken_from.pid,
    );
}

/// Follow usernoted's log for clicks on notifications posted under `bundle_id`,
/// and pass each to `clicked` on the main thread. `log stream` runs on a thread
/// of its own; if it ends (it needs an administrator account), that is said once
/// and it is started again a minute later.
#[cfg(target_os = "macos")]
pub fn follow_clicks(bundle_id: &'static str, clicked: fn(&Click)) {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    use block2::RcBlock;
    use objc2_foundation::NSOperationQueue;

    let predicate = format!(
        "process == \"usernoted\" AND eventMessage BEGINSWITH \"{CLICK_PREFIX}{bundle_id}:\""
    );
    std::thread::spawn(move || {
        let mut reported = false;
        loop {
            let ended = match Command::new("/usr/bin/log")
                .args(["stream", "--style", "ndjson", "--predicate", &predicate])
                .stdout(Stdio::piped())
                .spawn()
            {
                Ok(mut child) => {
                    let lines = child.stdout.take().map(|out| BufReader::new(out).lines());
                    for line in lines.into_iter().flatten().map_while(Result::ok) {
                        let Some(click) = serde_json::from_str::<serde_json::Value>(&line)
                            .ok()
                            .and_then(|event| {
                                event.get("eventMessage")?.as_str().and_then(parse_click)
                            })
                        else {
                            continue;
                        };
                        let block = RcBlock::new(move || clicked(&click));
                        // SAFETY: the main queue runs the block on the main
                        // thread, where the watch's run loop is.
                        unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
                    }
                    match child.wait() {
                        Ok(status) => status.to_string(),
                        Err(err) => err.to_string(),
                    }
                }
                Err(err) => err.to_string(),
            };
            if !reported {
                eprintln!(
                    "claude-switch: stopped following clicks on notifications ({ended}); trying again every minute"
                );
                reported = true;
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// Bring the clone running from `clone_dir` forward for `click`, unless it isn't
/// running or the click went to it (the takeover check looks after that one).
#[cfg(target_os = "macos")]
pub fn bring_forward(clone_dir: &Path, click: &Click) {
    use objc2_app_kit::NSWorkspace;

    let Some(clone) = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .find(|app| {
            !app.isTerminated()
                && app
                    .bundleURL()
                    .and_then(|url| url.path())
                    .is_some_and(|path| Path::new(&path.to_string()).parent() == Some(clone_dir))
        })
    else {
        return;
    };
    let pid = clone.processIdentifier();
    if pid == click.pid || !activate(pid) {
        return;
    }
    eprintln!(
        "claude-switch: brought the clone forward (pid {pid}) for a click on its notification, which macOS gave to pid {}",
        click.pid
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_handed_to_an_app_is_read_from_usernoted_s_message() {
        let message = "Notifying UserNotifications client com.anthropic.claudefordesktop:31305 about response <NotificationRecord app:\"com.anthropic.claudefordesktop\" ident:\"82DC-3794\" req:\"idle-local_576af6fb-5b3b-4f5c-92d7-09115b8d4b9e\" uuid:\"DE6EABD4\" source:\"DA09A3C1\" alertStyle:\"banner\" dismissAfterDefaultAction:true <response action: contents actIdent:  foreground: true text: nil> >";
        assert_eq!(
            parse_click(message),
            Some(Click {
                bundle_id: "com.anthropic.claudefordesktop".into(),
                pid: 31305,
                request: "idle-local_576af6fb-5b3b-4f5c-92d7-09115b8d4b9e".into(),
            })
        );
        assert_eq!(
            parse_click("Received UserNotifications client com.anthropic.claudefordesktop:31305 reply for response"),
            None
        );
        assert_eq!(
            parse_click("Notifying UserNotifications client com.anthropic.claudefordesktop:x about response <NotificationRecord req:\"a\">"),
            None
        );
    }

    #[test]
    fn only_notifications_about_a_local_session_name_one() {
        assert_eq!(
            local_session("idle-local_576af6fb-5b3b-4f5c-92d7-09115b8d4b9e"),
            Some("local_576af6fb-5b3b-4f5c-92d7-09115b8d4b9e")
        );
        assert_eq!(
            local_session("scheduled-local_b74055a7-b61e-47ca-a87a-182d5b4d8f48"),
            Some("local_b74055a7-b61e-47ca-a87a-182d5b4d8f48")
        );
        assert_eq!(local_session("idle-session_01MsDmg1BdJmkEEufaTwNtSU"), None);
        assert_eq!(
            local_session("permission-78f9a3b8-0e04-4f74-8793-e689b8ba7608"),
            None
        );
        assert_eq!(
            local_session("ask-question-282325f2-9cf5-466e-8902-a9470bc05f70"),
            None
        );
        assert_eq!(local_session("idle-local_"), None);
        assert_eq!(local_session("idle-local_../../x"), None);
    }

    #[test]
    fn a_local_session_is_found_under_any_account_and_organization() {
        let gui_data = tempfile::tempdir().unwrap();
        let organization = gui_data
            .path()
            .join("claude-code-sessions/account/organization");
        std::fs::create_dir_all(&organization).unwrap();
        std::fs::write(organization.join("local_a.json"), "{}").unwrap();
        assert!(has_local_session(gui_data.path(), "local_a"));
        assert!(!has_local_session(gui_data.path(), "local_b"));
        assert!(!has_local_session(
            &gui_data.path().join("missing"),
            "local_a"
        ));
    }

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
