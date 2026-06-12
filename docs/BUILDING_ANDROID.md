# Building the Android companion

The companion turns a USB-tethered phone into Ampy's second home. It renders
the **same** dashboard as the desktop app (it reuses `ampy-ui`), driven by
live snapshots streamed from the PC.

```
PC (ampy.exe)                               Phone (Ampy Companion)
┌────────────────────────────┐   USB / adb   ┌─────────────────────────────┐
│ sensors → HardwareSnapshot │   reverse     │ 127.0.0.1:8077 → read_frame │
│ companion::CompanionServer │◄──tunnel─────►│ net::SnapshotReceiver       │
│   binds 127.0.0.1:8077     │  tcp:8077     │ ampy_ui::Scene → wgpu blit  │
└────────────────────────────┘               └─────────────────────────────┘
```

Everything stays on the wire between your PC and your phone: the transport is
length-prefixed JSON over a loopback socket that `adb reverse` tunnels across
the USB cable. A few KB/s, no video stream, no cloud.

## Try the pipeline on a PC first (no phone needed)

```powershell
cargo run -p ampy --release                  # the dashboard; starts the companion server
cargo run -p ampy-companion --release        # second window = "the phone"
```

The second window shows the disconnected screen until the first frame
arrives, then mirrors the dashboard.

## One-time setup

You need the Android SDK + NDK (easiest via Android Studio), a JDK, and:

```powershell
rustup target add aarch64-linux-android
cargo install cargo-apk
```

Point three environment variables at your SDK/NDK and the JDK **root**
(a `JAVA_HOME` ending in `\bin` breaks `apksigner`, which appends
`\bin\java`):

```powershell
$env:ANDROID_HOME     = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_ROOT = "$env:LOCALAPPDATA\Android\Sdk\ndk\<your version>"
$env:JAVA_HOME        = "C:\Program Files\Java\jdk-21"   # root, not \bin
```

## Build the APK

`--lib` is required: the crate is both a desktop binary and an Android
`cdylib`, and cargo-apk refuses to package the binary:

```powershell
cargo apk build -p ampy-companion --release --target aarch64-linux-android --lib
# -> target/release/apk/ampy-companion.apk  (~2 MB)
```

Release builds are signed with a self-signed sideload keystore that is **not
in the repository** (`*.keystore` is gitignored). Generate your own once —
the password must match `[package.metadata.android.signing.release]` in
`crates/viewer/Cargo.toml`:

```powershell
& "$env:JAVA_HOME\bin\keytool.exe" -genkeypair -v `
  -keystore crates/viewer/ampy-release.keystore `
  -alias ampy -keyalg RSA -keysize 2048 -validity 10000 `
  -storepass ampycompanion -keypass ampycompanion `
  -dname "CN=Ampy Companion, O=Ampy, C=US"
```

For a quick test build, drop `--release`: cargo-apk signs with the Android
debug keystore automatically and writes to `target/debug/apk/`.

Note: an APK signed with a different key than the one already on the phone
won't install over it — uninstall the old one first (this is why the official
release APKs are the easiest path for non-developers).

## Install and run

```powershell
adb install -r target/release/apk/ampy-companion.apk
```

Then just plug the phone in while the desktop app is running: the app's
background adb bridge establishes the reverse tunnel and launches the
companion automatically. If your PC doesn't have adb installed, establish the
tunnel manually once:

```powershell
adb reverse tcp:8077 tcp:8077
```

Logs, if you need them:

```powershell
adb logcat -s RustStdoutStderr ampy_companion:V
```

## Phone-side notes

- Landscape only, by design — the centerpiece layout is built for a phone
  resting on a desk stand.
- OLED care is built in: pixel-shift ring, gentle luminance breathing, and a
  deep dim after a few calm minutes.
- One adb gotcha: if you have **two different adb versions** on your machine
  (say, one on PATH and one in `platform-tools`), they kill each other's
  server on every call and the phone can appear to randomly de-authorize.
  Use one adb consistently.
