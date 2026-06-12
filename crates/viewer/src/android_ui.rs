//! Android-only window behaviour: keep the screen on.
//!
//! Set through android-activity's window flags, which wrap
//! `ANativeActivity_setWindowFlags` and post to the Java UI thread internally —
//! safe to call from the render thread with no JNI. Re-asserted on every
//! `Resumed` because the system can clear it across focus changes.
//!
//! Note: the legacy `FULLSCREEN` window flag does NOT hide the bars on modern
//! One UI (and disturbed the surface), so it's intentionally not set here.
//! Hiding the system bars needs `WindowInsetsController` over JNI — a separate
//! follow-up.

use android_activity::{AndroidApp, WindowManagerFlags};

/// Keeps the display awake and requests fullscreen (hide the status bar). Call
/// once before the surface is created — re-applying flags on a live surface
/// blanks the view.
pub fn keep_screen_on(app: &AndroidApp) {
    app.set_window_flags(
        WindowManagerFlags::KEEP_SCREEN_ON | WindowManagerFlags::FULLSCREEN,
        WindowManagerFlags::empty(),
    );
}
