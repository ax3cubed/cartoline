//! Read connections this process holds open, so replacing an index can ask them to let go.
//!
//! Windows can't delete or rename over a file that is open, and SQLite opens its files without
//! FILE_SHARE_DELETE, so even an idle pooled connection stops [`crate::migrate::install`]. Each
//! reader pool registers here: an install closes this process's idle connections to its index
//! first, and a background thread closes any connection idle for [`IDLE`], so a long-lived reader
//! in another process (an MCP server) lets go of the file soon after its last read.

use std::path::Path;
use std::sync::{Mutex, Once, Weak};
use std::time::Duration;

/// A pooled connection unused this long is closed.
pub const IDLE: Duration = Duration::from_secs(5);

/// A pool of read connections to one index file.
pub trait Readers: Send + Sync {
    /// The index file the connections read.
    fn index(&self) -> &Path;
    /// Closes every connection not in use now; one in use closes when it is given back. The pool
    /// opens new ones on its next read.
    fn close_idle(&self);
    /// Closes the connections unused for at least `idle`.
    fn close_idle_for(&self, idle: Duration);
}

static OPEN: Mutex<Vec<Weak<dyn Readers>>> = Mutex::new(Vec::new());
static REAPER: Once = Once::new();

fn open() -> Vec<std::sync::Arc<dyn Readers>> {
    let mut all = OPEN.lock().unwrap_or_else(|p| p.into_inner());
    all.retain(|w| w.strong_count() > 0);
    all.iter().filter_map(Weak::upgrade).collect()
}

/// Registers a pool for the life of its last strong reference.
pub fn register(r: Weak<dyn Readers>) {
    OPEN.lock().unwrap_or_else(|p| p.into_inner()).push(r);
    REAPER.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("cartoline-idle-readers".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(IDLE / 2);
                    for r in open() {
                        r.close_idle_for(IDLE);
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "idle read connections stay open");
        }
    });
}

/// Closes this process's idle connections to `index`.
pub fn release(index: &Path) {
    let canon = std::fs::canonicalize(index).ok();
    for r in open() {
        let same =
            r.index() == index || canon.is_some() && std::fs::canonicalize(r.index()).ok() == canon;
        if same {
            r.close_idle();
        }
    }
}
