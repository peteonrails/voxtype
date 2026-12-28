//! Wakes the daemon when a file trigger lands in its runtime directory.
//!
//! The CLI reaches the daemon by dropping files (`meeting_start`,
//! `meeting_stop`, a sound check request, ...) into
//! [`Config::runtime_dir`](crate::config::Config::runtime_dir). The daemon
//! used to look for them on a 100 ms timer, which woke it ten times a
//! second for as long as it ran, idle or not. Watching the directory wakes
//! it only when something there changes.
//!
//! The watcher only reports writes, creations and renames: nobody reading
//! the state file (a bar widget, `voxtype status`) wakes the daemon, and
//! removals are ignored because the daemon itself removes every trigger it
//! takes. A burst of changes is one wake-up, and it never wakes more often
//! than the old poll did: something writing in the directory nonstop (a
//! playback log) costs no more than before, and cannot starve the event
//! loop's other timers.
//!
//! Where the directory cannot be watched (inotify limits reached, a
//! filesystem without change notification), it falls back to the old
//! 100 ms poll.
//!
//! The tray uses it too, on the config file's directory, to know when to
//! re-read `[history]`; its fallback is the 1 s poll it had before.

use std::path::Path;
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

/// How often to look for triggers when the directory cannot be watched,
/// and the shortest gap between two looks when it can.
pub const FALLBACK_POLL: Duration = Duration::from_millis(100);

/// Tells the daemon's event loop when to look for file triggers.
pub struct TriggerWatch {
    inner: Inner,
}

enum Inner {
    Watch {
        rx: mpsc::Receiver<()>,
        _watcher: RecommendedWatcher,
        last: Option<Instant>,
    },
    Poll(tokio::time::Interval),
}

impl TriggerWatch {
    /// Watch `dir`, or poll it if it cannot be watched. The first
    /// [`Self::changed`] returns at once either way, so a trigger written
    /// before the watch began is not missed.
    pub fn new(dir: &Path) -> Self {
        Self::watch_or_poll(dir, FALLBACK_POLL)
    }

    /// Watch `dir`, or look every `fallback` if it cannot be watched. As
    /// with [`Self::new`], the first [`Self::changed`] returns at once.
    pub fn watch_or_poll(dir: &Path, fallback: Duration) -> Self {
        match watch(dir) {
            Ok(inner) => Self { inner },
            Err(e) => {
                tracing::warn!(
                    "Cannot watch {:?} for changes ({}); checking it every {} ms instead",
                    dir,
                    e,
                    fallback.as_millis()
                );
                Self::polling(fallback)
            }
        }
    }

    /// Look for triggers every `period`, without watching.
    pub fn polling(period: Duration) -> Self {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Self {
            inner: Inner::Poll(interval),
        }
    }

    /// Whether this fell back to polling.
    pub fn is_polling(&self) -> bool {
        matches!(self.inner, Inner::Poll(_))
    }

    /// Wait until the directory may hold a new trigger. Cancel safe.
    pub async fn changed(&mut self) {
        match &mut self.inner {
            Inner::Watch { rx, last, .. } => {
                // Wait out the gap before taking the change, so a caller
                // that gives up here loses nothing.
                if let Some(at) = *last {
                    tokio::time::sleep_until((at + FALLBACK_POLL).into()).await;
                }
                if rx.recv().await.is_none() {
                    // The watcher is owned here and never dropped first.
                    std::future::pending::<()>().await;
                }
                while rx.try_recv().is_ok() {}
                *last = Some(Instant::now());
            }
            Inner::Poll(interval) => {
                interval.tick().await;
            }
        }
    }
}

fn watch(dir: &Path) -> notify::Result<Inner> {
    // One slot: a change that lands while the daemon handles the last one
    // queues exactly one more look.
    let (tx, rx) = mpsc::channel(1);
    let _ = tx.try_send(());
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let wake = match res {
            Ok(event) => may_be_a_trigger(&event.kind),
            // Events may have been lost: look anyway.
            Err(_) => true,
        };
        if wake {
            let _ = tx.try_send(());
        }
    })?;
    watcher.watch(dir, RecursiveMode::NonRecursive)?;
    Ok(Inner::Watch {
        rx,
        _watcher: watcher,
        last: None,
    })
}

/// Whether a change in the runtime directory can mean a new trigger.
fn may_be_a_trigger(kind: &EventKind) -> bool {
    !matches!(kind, EventKind::Remove(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    const WAKE: Duration = Duration::from_secs(5);
    const QUIET: Duration = Duration::from_millis(300);

    async fn wakes(watch: &mut TriggerWatch, within: Duration) -> bool {
        timeout(within, watch.changed()).await.is_ok()
    }

    #[tokio::test]
    async fn first_look_is_immediate() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = TriggerWatch::new(dir.path());
        assert!(!watch.is_polling());
        assert!(wakes(&mut watch, QUIET).await);
        #[cfg(target_os = "linux")]
        assert!(
            !wakes(&mut watch, QUIET).await,
            "an untouched directory is quiet"
        );
    }

    #[tokio::test]
    async fn a_new_trigger_wakes_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = TriggerWatch::new(dir.path());
        watch.changed().await;

        std::fs::write(dir.path().join("meeting_stop"), "").unwrap();
        assert!(wakes(&mut watch, WAKE).await);
    }

    // inotify reports each change once. FSEvents (macOS) may repeat a file's
    // earlier flags on a later event, so the tests that expect silence hold
    // on Linux only.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_burst_of_changes_is_one_wake_up() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = TriggerWatch::new(dir.path());
        watch.changed().await;

        for i in 0..50 {
            std::fs::write(dir.path().join(format!("trigger{i}")), "x").unwrap();
        }
        tokio::time::sleep(QUIET).await;
        assert!(wakes(&mut watch, WAKE).await);
        assert!(!wakes(&mut watch, QUIET).await);
    }

    #[tokio::test]
    async fn nonstop_writes_wake_it_no_more_than_the_old_poll() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = TriggerWatch::new(dir.path());
        watch.changed().await;

        let log = dir.path().join("meeting_playback.log");
        let writer = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until {
                std::fs::write(&log, "progress").unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let mut looks = 0;
        let until = tokio::time::Instant::now() + Duration::from_secs(1);
        while tokio::time::timeout_at(until, watch.changed())
            .await
            .is_ok()
        {
            looks += 1;
        }
        writer.join().unwrap();
        assert!((1..=11).contains(&looks), "{looks} looks in a second");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn taking_a_trigger_does_not_wake_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let trigger = dir.path().join("meeting_pause");
        std::fs::write(&trigger, "").unwrap();
        let mut watch = TriggerWatch::new(dir.path());
        watch.changed().await;

        std::fs::remove_file(&trigger).unwrap();
        assert!(!wakes(&mut watch, QUIET).await);
    }

    #[tokio::test]
    async fn a_file_replaced_by_rename_wakes_it() {
        // How editors and `config set` save: write aside, rename over.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "a").unwrap();
        let mut watch = TriggerWatch::new(dir.path());
        watch.changed().await;

        let aside = dir.path().join(".config.toml.tmp");
        std::fs::write(&aside, "b").unwrap();
        std::fs::rename(&aside, dir.path().join("config.toml")).unwrap();
        assert!(wakes(&mut watch, WAKE).await);
    }

    #[tokio::test]
    async fn an_unwatchable_directory_is_polled_at_the_given_period() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch =
            TriggerWatch::watch_or_poll(&dir.path().join("missing"), Duration::from_secs(1));
        assert!(watch.is_polling());
        assert!(wakes(&mut watch, QUIET).await);
        assert!(!wakes(&mut watch, QUIET).await);
        assert!(wakes(&mut watch, WAKE).await);
    }

    #[tokio::test]
    async fn an_unwatchable_directory_is_polled() {
        let dir = tempfile::tempdir().unwrap();
        let mut watch = TriggerWatch::new(&dir.path().join("missing"));
        assert!(watch.is_polling());
        assert!(wakes(&mut watch, QUIET).await);
        assert!(wakes(&mut watch, QUIET).await);
    }
}
