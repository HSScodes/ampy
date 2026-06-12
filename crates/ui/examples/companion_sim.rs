//! Companion event simulator: stands in for the PC dashboard on the companion
//! port and cycles through scripted system events so the phone app's reactions
//! (moods, alerts, theme/layout mirroring) can be exercised without real load.
//!
//! Run on the PC with the phone tunneled (`adb reverse tcp:8077 tcp:8077`):
//!
//! ```text
//! cargo run -p ampy-ui --example companion_sim [-- <phase>]
//! ```
//!
//! With `<phase>` (idle | busy | panic | sleep | ampy98) the simulator holds
//! that scenario; without it, it advances through all of them every 10 s.

use ampy_sensors::link::{self, DEFAULT_PORT};
use ampy_sensors::HardwareSnapshot;
use ampy_ui::{CompanionFrame, DashboardOptions, Layout, SkinKind};
use std::net::TcpListener;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PHASES: [&str; 5] = ["idle", "busy", "panic", "sleep", "ampy98"];
const PHASE_SECS: u64 = 10;

fn scripted_frame(phase: &str, t: f32) -> CompanionFrame {
    let mut snapshot = HardwareSnapshot::demo();
    let wave =
        |base: f32, swing: f32, speed: f32| (base + (t * speed).sin() * swing).clamp(1.0, 100.0);
    let (cpu, ram, gpu, vram, degraded) = match phase {
        "busy" => (wave(62.0, 8.0, 1.3), 71.0, wave(88.0, 4.0, 2.1), 64.0, 0),
        "panic" => (wave(97.0, 2.0, 3.0), 88.0, wave(96.0, 3.0, 2.6), 97.0, 1),
        "sleep" => (wave(3.0, 1.5, 0.7), 6.0, 2.0, 4.0, 0),
        _ => (wave(24.0, 9.0, 1.1), 38.0, wave(31.0, 14.0, 1.7), 12.0, 0),
    };
    snapshot.cpu.utilization_percent = cpu;
    snapshot.memory.utilization_percent = ram;
    if let Some(g) = snapshot.gpus.first_mut() {
        g.utilization_percent = Some(gpu);
        let total = g.vram_total_bytes.unwrap_or(11_200_000_000);
        g.vram_used_bytes = Some((total as f32 * vram / 100.0) as u64);
    }
    // finalize() recomputes the sensor tallies from sensor health, so the
    // scripted degraded count must be applied AFTER it.
    snapshot.finalize();
    snapshot.system.degraded_sensors = degraded;
    snapshot.system.active_sensors = 5 - degraded;
    snapshot.system.timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    CompanionFrame {
        snapshot,
        skin: if phase == "ampy98" {
            SkinKind::Ampy98
        } else {
            SkinKind::Classic
        },
        layout: Layout::Graph,
        options: DashboardOptions {
            polling_ms: 250,
            companion_link: true,
            ..DashboardOptions::default()
        },
    }
}

fn main() -> std::io::Result<()> {
    let hold = std::env::args().nth(1);
    let listener = TcpListener::bind(("127.0.0.1", DEFAULT_PORT))?;
    println!("companion_sim listening on {DEFAULT_PORT} (hold: {hold:?})");
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let hold = hold.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            println!("client connected");
            loop {
                let t = start.elapsed().as_secs_f32();
                let phase = hold.as_deref().unwrap_or_else(|| {
                    PHASES[(start.elapsed().as_secs() / PHASE_SECS) as usize % PHASES.len()]
                });
                if link::write_frame(&mut stream, &scripted_frame(phase, t)).is_err() {
                    println!("client dropped");
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
    Ok(())
}
