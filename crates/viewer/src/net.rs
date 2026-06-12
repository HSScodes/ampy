//! Background snapshot receiver for the companion display.
//!
//! Connects to the PC's loopback server (reachable over USB via `adb reverse`)
//! and keeps the newest [`HardwareSnapshot`] in a shared slot for the renderer.
//! Reconnects automatically so unplugging/replugging the phone just resumes.

use ampy_sensors::link;
use ampy_sensors::link::DEFAULT_PORT;
use ampy_ui::CompanionFrame;
use std::io::BufReader;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Shared receiver state polled by the render loop.
pub struct SnapshotReceiver {
    latest: Arc<Mutex<CompanionFrame>>,
    connected: Arc<AtomicBool>,
}

impl SnapshotReceiver {
    /// Spawns the receiver thread and returns the shared handle.
    #[must_use]
    pub fn start() -> Self {
        let latest = Arc::new(Mutex::new(CompanionFrame::default()));
        let connected = Arc::new(AtomicBool::new(false));
        let thread_latest = Arc::clone(&latest);
        let thread_connected = Arc::clone(&connected);
        std::thread::Builder::new()
            .name("companion-receiver".to_owned())
            .spawn(move || receive_loop(&thread_latest, &thread_connected))
            .ok();
        Self { latest, connected }
    }

    /// The most recent companion frame received (default until the first frame).
    #[must_use]
    pub fn latest(&self) -> CompanionFrame {
        self.latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether a live connection to the PC currently exists.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

fn receive_loop(latest: &Arc<Mutex<CompanionFrame>>, connected: &Arc<AtomicBool>) {
    loop {
        match TcpStream::connect(("127.0.0.1", DEFAULT_PORT)) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut reader = BufReader::new(stream);
                // On Android the connect lands on adbd's reverse-tunnel
                // listener, which accepts even when the PC app is gone — a
                // bare connect proves nothing. Only a decoded frame marks the
                // link up; a read timeout (PC streams at 10 Hz) marks it down.
                while let Ok(frame) = link::read_frame::<_, CompanionFrame>(&mut reader) {
                    connected.store(true, Ordering::Relaxed);
                    *latest
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = frame;
                }
                connected.store(false, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(_) => {
                // PC server not reachable yet (phone not plugged / app closed).
                std::thread::sleep(Duration::from_millis(750));
            }
        }
    }
}
