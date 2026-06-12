//! Prints two real hardware snapshots as JSON for sensor-coverage audits.
//!
//! The second poll matters: CPU utilization needs a delta interval, and stale
//! markers only appear once a previous snapshot exists.
//!
//! ```text
//! cargo run -p ampy-sensors --example dump
//! ```

fn main() {
    env_logger::init();
    let mut aggregator = ampy_sensors::default_aggregator(false, true);
    let _ = aggregator.read();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let snapshot = aggregator.read();
    match serde_json::to_string_pretty(&snapshot) {
        Ok(json) => println!("{json}"),
        Err(error) => eprintln!("serialize failed: {error}"),
    }
}
