//! USB companion display support.
//!
//! Streams the live [`HardwareSnapshot`] to a phone running the companion app so
//! the handset acts as the mini monitor. The phone reaches the PC over USB: when
//! a device is connected, `adb reverse tcp:PORT tcp:PORT` tunnels the phone's
//! loopback to this server, so the phone simply connects to `127.0.0.1:PORT`.
//!
//! This module owns two pieces:
//! - [`CompanionServer`]: a loopback TCP server that fan-outs the newest snapshot
//!   to every connected client.
//! - [`AdbBridge`]: best-effort `adb` automation that detects a connected phone,
//!   establishes the reverse tunnel, and launches the companion app on it.

use ampy_sensors::link::{self, DEFAULT_PORT};
use ampy_ui::CompanionFrame;
use std::io::Write;
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Shared latest frame plus a monotonically increasing generation counter and a
/// condvar. `publish` bumps the generation and notifies; each client thread
/// blocks until the generation advances, then sends — so a frame leaves the PC
/// the instant the data changes, with no fixed-interval polling latency and no
/// socket backlog of stale frames.
struct Channel {
    latest: Mutex<CompanionFrame>,
    generation: Mutex<u64>,
    signal: Condvar,
}

/// Loopback server that streams the latest companion frame (snapshot + skin +
/// layout) to connected companions so they mirror the app exactly.
pub struct CompanionServer {
    channel: Arc<Channel>,
    clients: Arc<AtomicUsize>,
    bound: bool,
}

impl CompanionServer {
    /// Binds the loopback listener on [`DEFAULT_PORT`] and starts accepting
    /// companion connections. A failed bind (port already in use) is non-fatal:
    /// the dashboard runs normally and `client_count` simply stays zero.
    #[must_use]
    pub fn start() -> Self {
        Self::start_on(DEFAULT_PORT)
    }

    /// Like [`start`](Self::start) but on an explicit port (used by tests).
    #[must_use]
    pub fn start_on(port: u16) -> Self {
        let channel = Arc::new(Channel {
            latest: Mutex::new(CompanionFrame::default()),
            generation: Mutex::new(0),
            signal: Condvar::new(),
        });
        let clients = Arc::new(AtomicUsize::new(0));
        let bound = match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => {
                let channel = Arc::clone(&channel);
                let clients = Arc::clone(&clients);
                std::thread::Builder::new()
                    .name("companion-accept".to_owned())
                    .spawn(move || accept_loop(&listener, &channel, &clients))
                    .ok()
                    .is_some()
            }
            Err(error) => {
                log::debug!("companion server not started: {error}");
                false
            }
        };
        Self {
            channel,
            clients,
            bound,
        }
    }

    /// Publishes the newest companion frame and wakes every connected client to
    /// send it immediately.
    pub fn publish(&self, frame: CompanionFrame) {
        if !self.bound {
            return;
        }
        *self
            .channel
            .latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = frame;
        {
            let mut generation = self
                .channel
                .generation
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *generation = generation.wrapping_add(1);
        }
        self.channel.signal.notify_all();
    }

    /// Number of phones currently mirroring the dashboard; drives the USB-C
    /// "COMPANION" indicator in the desktop footer.
    #[must_use]
    pub fn client_count(&self) -> usize {
        self.clients.load(Ordering::Relaxed)
    }
}

fn accept_loop(listener: &TcpListener, channel: &Arc<Channel>, clients: &Arc<AtomicUsize>) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_nodelay(true);
        let channel = Arc::clone(channel);
        let clients = Arc::clone(clients);
        std::thread::Builder::new()
            .name("companion-client".to_owned())
            .spawn(move || {
                clients.fetch_add(1, Ordering::Relaxed);
                // Block until the PC publishes a new frame, then send it at once.
                // This pushes data the moment it changes (no fixed interval) and
                // never lets stale frames pile up in the socket. Start at one
                // behind so the current frame is sent immediately on connect.
                let mut last_sent = u64::MAX;
                loop {
                    let frame = {
                        let mut generation = channel
                            .generation
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        while *generation == last_sent {
                            generation = channel
                                .signal
                                .wait(generation)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                        last_sent = *generation;
                        drop(generation);
                        channel
                            .latest
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone()
                    };
                    if link::write_frame(&mut stream, &frame).is_err() {
                        break;
                    }
                }
                let _ = stream.flush();
                clients.fetch_sub(1, Ordering::Relaxed);
            })
            .ok();
    }
}

/// Android application id of the companion display app (auto-launched on USB
/// connect when installed).
pub const COMPANION_PACKAGE: &str = "com.ampy.companion";

/// Best-effort `adb` automation to attach a USB-connected phone as the display.
pub struct AdbBridge;

impl AdbBridge {
    /// Spawns a background thread that auto-attaches a USB phone: it probes for
    /// `adb` once, and if present polls for a connected device every few seconds,
    /// establishing the reverse tunnel and launching the companion app.
    ///
    /// This MUST NOT run on the UI thread: every `adb` call is a synchronous
    /// child process with no timeout (starting the adb daemon, USB enumeration,
    /// or `adb shell` against a stalled device can block for seconds or hang),
    /// which would freeze the dashboard's event loop.
    pub fn start_auto() {
        std::thread::Builder::new()
            .name("companion-adb".to_owned())
            .spawn(|| {
                // No adb on this machine: do nothing, ever.
                if !Self::is_available() {
                    return;
                }
                let mut launched = false;
                let mut nudge_countdown = 0u32;
                loop {
                    if Self::devices().is_empty() {
                        launched = false;
                        // A phone stuck on "unauthorized" means the USB
                        // debugging trust dialog was dismissed or never shown
                        // (adb key churn does this). `adb reconnect` re-runs
                        // the handshake, which forces the dialog back onto the
                        // phone screen. Nudge every ~30 s, not every poll, so
                        // an intentionally-declined dialog doesn't spam.
                        if Self::has_unauthorized() {
                            if nudge_countdown == 0 {
                                log::info!(
                                    "phone present but not trusted; re-asking for USB debugging"
                                );
                                let _ = run_adb(&["reconnect"]);
                                nudge_countdown = 6;
                            } else {
                                nudge_countdown -= 1;
                            }
                        } else {
                            nudge_countdown = 0;
                        }
                    } else {
                        nudge_countdown = 0;
                        Self::establish_reverse();
                        if !launched {
                            Self::launch_companion(COMPANION_PACKAGE);
                            launched = true;
                        }
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
            })
            .ok();
    }

    /// Whether `adb` is installed and runnable.
    #[must_use]
    pub fn is_available() -> bool {
        run_adb(&["version"]).is_some()
    }

    /// Returns the serials of connected, authorized `adb` devices.
    #[must_use]
    pub fn devices() -> Vec<String> {
        let Some(output) = run_adb(&["devices"]) else {
            return Vec::new();
        };
        output
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let serial = parts.next()?;
                (parts.next() == Some("device")).then(|| serial.to_owned())
            })
            .collect()
    }

    /// Whether any connected device is waiting on USB-debugging authorization.
    #[must_use]
    pub fn has_unauthorized() -> bool {
        run_adb(&["devices"]).is_some_and(|output| {
            output
                .lines()
                .skip(1)
                .any(|line| line.split_whitespace().nth(1) == Some("unauthorized"))
        })
    }

    /// Establishes the USB reverse tunnel so the phone's loopback reaches this
    /// server. Returns true on success.
    pub fn establish_reverse() -> bool {
        run_adb(&[
            "reverse",
            &format!("tcp:{DEFAULT_PORT}"),
            &format!("tcp:{DEFAULT_PORT}"),
        ])
        .is_some()
    }

    /// Launches the companion app on the phone (no-op if it is not installed).
    pub fn launch_companion(package: &str) {
        let _ = run_adb(&[
            "shell",
            "monkey",
            "-p",
            package,
            "-c",
            "android.intent.category.LAUNCHER",
            "1",
        ]);
    }
}

#[cfg(windows)]
fn run_adb(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new(adb_program())
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(not(windows))]
fn run_adb(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(adb_program())
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The adb binary to drive. The Android SDK platform-tools copy is preferred
/// over whatever is on PATH: mixed adb versions kill each other's server on
/// every call (client/server version mismatch), which drops the device's
/// authorization state and reads as the phone randomly "untrusting" the PC.
fn adb_program() -> &'static std::path::Path {
    static PROGRAM: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PROGRAM.get_or_init(|| {
        let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
        if let Some(local) = dirs::data_local_dir() {
            let sdk = local.join("Android").join("Sdk").join("platform-tools").join(exe);
            if sdk.exists() {
                return sdk;
            }
        }
        std::path::PathBuf::from(exe)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ampy_sensors::HardwareSnapshot;
    use ampy_ui::{Layout, SkinKind};
    use std::io::BufReader;
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    #[test]
    fn server_streams_published_frame_to_a_client() {
        // A fixed high port keeps this off the real companion port.
        let server = CompanionServer::start_on(48077);
        let mut snapshot = HardwareSnapshot::demo();
        snapshot.cpu.utilization_percent = 73.0;
        snapshot.finalize();
        server.publish(CompanionFrame {
            snapshot: snapshot.clone(),
            skin: SkinKind::Ampy98,
            layout: Layout::Graph,
            ..CompanionFrame::default()
        });

        // Give the accept thread a moment to bind, then connect as a companion.
        let start = Instant::now();
        let stream = loop {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", 48077)) {
                break s;
            }
            assert!(start.elapsed().as_secs() < 5, "server never accepted");
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut reader = BufReader::new(stream);
        let received: CompanionFrame = link::read_frame(&mut reader).expect("read frame");
        assert_eq!(received.snapshot.cpu.utilization_percent, 73.0);
        assert_eq!(received.snapshot.cpu.name, snapshot.cpu.name);
        // The skin and layout the PC was showing must travel with the snapshot.
        assert_eq!(received.skin, SkinKind::Ampy98);
        assert_eq!(received.layout, Layout::Graph);
        assert_eq!(server.client_count(), 1);
    }
}
