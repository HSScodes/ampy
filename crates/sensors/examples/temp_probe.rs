//! Smoke-test the CPU temperature fallback provider in isolation.
//!
//! Run with: `cargo run -p ampy-sensors --example temp_probe`

use ampy_sensors::cpu_temp_wmi::OhmTempProvider;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug")).init();
    let provider = OhmTempProvider::new();
    for i in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(700));
        println!("t+{}ms current = {:?}", (i + 1) * 700, provider.current());
    }
}
