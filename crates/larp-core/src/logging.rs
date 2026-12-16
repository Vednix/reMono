//! One tracing setup for every binary.
//!
//! Filter with `LARP_LOG` (falls back to `RUST_LOG`), e.g.
//! `LARP_LOG=larp_loader=trace,info`. A plain release build logs info
//! and above whatever the filter asks for; a build with the `diagnostics`
//! feature can log every level and by default logs the layer's own debug
//! lines too.
//!
//! # Levels
//!
//! - `error`: something failed and has consequences the layer cannot
//!   cover (the device is removed, a call with no fallback fails).
//! - `warn`: something went wrong or is not supported and the layer fell
//!   back in a way that may show (a feature refused, a file missing, a view
//!   left null). Once per kind, with a count if it repeats; never for an
//!   expected event.
//! - `info`, what a release build shows: what is running (build, console,
//!   title, device, the settings and switches in effect, the upscaler),
//!   milestones (the world is running, the title exited), and the periodic
//!   frame line with the presents' timing. A few dozen lines at the start,
//!   then a few lines each report.
//! - `debug`, what a diagnostics build shows: the periodic reports of
//!   counters, once-per-kind notes, the debugging switches' states, and
//!   events that come at most a few hundred times a run.
//! - `trace`: one line per object, call or frame beyond that; shown only
//!   when `LARP_LOG` asks for it.
//!
//! # Form
//!
//! - A message starts with its subject and a colon (`copy queue: ...`,
//!   `pipelines: ...`): the thing it is about, in plain words, not the
//!   module, which the target already names.
//! - Then what happened, in plain words. A report says what it counts and
//!   over what (`per frame`, `since the last line`).
//! - Every number has a label and a unit (`sent 12.3 MB/frame`,
//!   `waited 0.4 ms`); identifiers are fields (`hash=...`).
//! - No history and no commentary: no "as before", run names, or why the
//!   code is as it is. That is for comments.
//! - A count that shows a wrong premise when it is not 0 says `expected 0`.
//! - A long report continues on lines indented two spaces; no line much
//!   past 200 characters.

use std::io::Write;
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The most verbose level this build can log.
const CAP: LevelFilter = if cfg!(feature = "diagnostics") {
    LevelFilter::TRACE
} else {
    LevelFilter::INFO
};

/// The filter without `LARP_LOG`: info, and in a diagnostics build the
/// debug lines of the layer's own crates (every target starting `larp`).
const DEFAULT: &str = if cfg!(feature = "diagnostics") {
    "info,larp=debug"
} else {
    "info"
};

/// Non-blocking stderr writer: formats each log line into a small stack/heap
/// buffer and hands it over a bounded channel to a dedicated background thread
/// (`larp-log`) so render/Present/recording threads never block on console or
/// redirected-file `WriteFile` syscalls.
#[derive(Clone, Copy)]
struct AsyncStderr;

struct AsyncLineWriter {
    buf: Vec<u8>,
}

fn log_sender() -> Option<&'static SyncSender<Vec<u8>>> {
    static TX: OnceLock<Option<SyncSender<Vec<u8>>>> = OnceLock::new();
    TX.get_or_init(|| {
        if std::env::var("LARP_SYNC_LOG").is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true")) {
            return None;
        }
        let (tx, rx) = sync_channel::<Vec<u8>>(2048);
        let spawned = std::thread::Builder::new()
            .name("larp-log".into())
            .spawn(move || {
                while let Ok(chunk) = rx.recv() {
                    let mut err = std::io::stderr().lock();
                    let _ = err.write_all(&chunk);
                    // Drain any immediately ready bursts before flushing once.
                    while let Ok(more) = rx.try_recv() {
                        let _ = err.write_all(&more);
                    }
                    let _ = err.flush();
                }
            });
        spawned.ok().map(|_| tx)
    })
    .as_ref()
}

impl Write for AsyncLineWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for AsyncLineWriter {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let chunk = std::mem::take(&mut self.buf);
        if let Some(tx) = log_sender() {
            match tx.try_send(chunk) {
                Ok(()) => return,
                Err(TrySendError::Full(_)) => return,
                Err(TrySendError::Disconnected(chunk)) => {
                    let _ = std::io::stderr().write_all(&chunk);
                }
            }
        } else {
            let _ = std::io::stderr().write_all(&chunk);
        }
    }
}

impl<'a> MakeWriter<'a> for AsyncStderr {
    type Writer = AsyncLineWriter;

    fn make_writer(&'a self) -> Self::Writer {
        AsyncLineWriter {
            buf: Vec::with_capacity(256),
        }
    }
}

pub fn init() {
    let filter = std::env::var("LARP_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok()
        .and_then(|v| EnvFilter::try_new(v).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT));
    let _ = log_sender();
    let _ = tracing_subscriber::registry()
        .with(CAP)
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_writer(AsyncStderr),
        )
        .try_init();
}
