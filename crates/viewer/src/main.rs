//! Desktop runner for the Ampy companion display.
//!
//! Starts a window that connects to the local PC server (`127.0.0.1`) and
//! renders the dashboard — the same code path the Android app runs. Useful for
//! validating the end-to-end pipeline on a PC before deploying to a phone.

#[cfg(not(target_os = "android"))]
fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    ampy_companion::run();
}

// On Android the entry point is the cdylib's `android_main` (see lib.rs), not
// this desktop binary; it only needs to compile, so keep it inert there.
#[cfg(target_os = "android")]
fn main() {}
