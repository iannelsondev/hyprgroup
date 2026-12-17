//! Keeping the bar in step with the desktop.
//!
//! A bar should not poll. `hyprgroup watch` follows Hyprland's event socket and, on every
//! change (a workspace focus, a window opening or closing, a monitor coming or going),
//! recomputes the group status and republishes it. By default it writes
//! `$XDG_RUNTIME_DIR/hyprgroup/state.json` — which a shell panel can read through a watched file
//! — and it can also stream one JSON object per line on stdout for a Waybar custom module or any
//! other consumer.
//!
//! It is meant to run as the `hyprgroup-watch.service` user unit, one per session.

use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::config::Config;
use crate::engine;

pub struct WatchOptions {
    /// Write `$XDG_RUNTIME_DIR/hyprgroup/state.json` on every change (the bar's source).
    pub write_state: bool,
    /// Print one JSON status object per line on stdout (for Waybar/custom consumers).
    pub stdout: bool,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            write_state: true,
            stdout: false,
        }
    }
}

/// The config state a long-running watcher keeps: the last config that loaded cleanly, the last
/// load error (deduplicated so a persistent bad config is logged once, not every tick), and the
/// workspace labels last published, so the bar labels file is rewritten only when it changes.
#[derive(Default)]
struct ConfigState {
    last_good: Config,
    last_err: Option<String>,
    last_labels: Option<Vec<engine::WorkspaceLabel>>,
}

impl ConfigState {
    /// Reload the config for a tick. On success, remember it (and note recovery). On a parse or
    /// validation error, log it once — and again only when the message changes — and reuse the
    /// last good config, so a bad hand-edit shows a diagnostic instead of silently emptying the
    /// bar. A fresh daemon with no file yet starts from an empty config.
    fn reload(&mut self) -> &Config {
        match Config::load() {
            Ok(config) => {
                if self.last_err.take().is_some() {
                    log::info!("config loads again");
                }
                self.last_good = config;
                self.publish_labels();
            }
            Err(e) => {
                let msg = format!("{e:#}");
                if self.last_err.as_deref() != Some(msg.as_str()) {
                    log::warn!("{msg}; keeping the last good config");
                    self.last_err = Some(msg);
                }
            }
        }
        &self.last_good
    }

    /// Publish the bar labels file, but only when the labels actually changed, so an event storm
    /// that reloads the same config does not rewrite the file on every tick. Best-effort: a
    /// failure to write is logged, never fatal, exactly as the state file is.
    fn publish_labels(&mut self) {
        let labels = engine::workspace_labels(&self.last_good.groups);
        if self.last_labels.as_ref() == Some(&labels) {
            return;
        }
        match engine::write_labels_file(&labels) {
            Ok(_) => self.last_labels = Some(labels),
            Err(e) => log::warn!("writing bar labels: {e:#}"),
        }
    }
}

/// Publish the given config's status once.
fn emit(opts: &WatchOptions, config: &Config) -> Result<()> {
    let status = engine::full_status(&config.groups)?;
    if opts.write_state {
        engine::write_state_file(&status)?;
    }
    if opts.stdout {
        let line = serde_json::to_string(&status)?;
        let mut out = std::io::stdout().lock();
        writeln!(out, "{line}")?;
        out.flush()?;
    }
    Ok(())
}

/// Follow Hyprland events and republish on each one, debounced. Falls back to a slow poll when
/// the event socket is not available (e.g. Hyprland too old to expose it).
pub fn run(opts: &WatchOptions) -> Result<()> {
    let mut state = ConfigState::default();
    // Publish the starting state no matter what.
    emit(opts, state.reload())?;

    let Some(socket) = crate::hypr::event_socket_path() else {
        return poll_loop(opts, &mut state);
    };
    let stream = match UnixStream::connect(&socket) {
        Ok(s) => s,
        Err(_) => return poll_loop(opts, &mut state),
    };
    log::info!("watching Hyprland events on {}", socket.display());

    // A reader thread turns socket activity into ticks; the main loop coalesces bursts. It reads
    // into a fixed buffer and sends one tick per newline, so no single event line is ever
    // buffered whole — a misbehaving compositor cannot make it allocate without bound.
    let (tx, rx) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break, // EOF or error
                Ok(n) => {
                    for &b in &buf[..n] {
                        if b == b'\n' && tx.send(()).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    });

    let debounce = Duration::from_millis(120);
    loop {
        // Block until something happens; if the reader thread is gone, fall back to polling.
        if rx.recv().is_err() {
            return poll_loop(opts, &mut state);
        }
        // Drain the burst: keep swallowing events that arrive within the debounce window.
        let deadline = Instant::now() + debounce;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if rx.recv_timeout(remaining).is_err() {
                break;
            }
        }
        // One republish per burst. A transient hyprctl error is skipped, not fatal.
        if let Err(e) = emit(opts, state.reload()) {
            log::warn!("{e:#}");
        }
    }
}

fn poll_loop(opts: &WatchOptions, state: &mut ConfigState) -> Result<()> {
    log::info!("event socket unavailable; polling every 2s");
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if let Err(e) = emit(opts, state.reload()) {
            log::warn!("{e:#}");
        }
    }
}
