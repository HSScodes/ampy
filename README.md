<div align="center">

<img src="docs/media/ampy-moods.gif" width="192" alt="Ampy cycling through his moods">

# Ampy

**A tiny pet that lives in your hardware.**

[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)
[![Made with Rust](https://img.shields.io/badge/rust-1.77+-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/platform-Windows%20%2B%20Android%20companion-blue.svg)](#the-phone-trick)

</div>

Ampy is a hardware monitor written in Rust and designed to be efficient from
the ground up: native code, a software rasterizer, no browser runtime, no
background services — it idles at around **2 MB of RAM** minimized to the
tray. A monitor that eats your hardware to tell you about your hardware is a
joke we didn't want to be part of.

Living inside it is Ampy, a little chip whose mood *is* the status display.
When your machine is coasting he gets sleepy. When you fire up a game he gets
busy. And when something redlines, he leaves his dock, walks to the failing
gauge, and knocks on it:

<div align="center">
<img src="docs/media/ampy-live.gif" width="800" alt="Ampy reacting to a GPU overload, live renderer output">
<br><sub>Real renderer output: load climbs, the GPU pegs, and Ampy goes to deal with it.</sub>
</div>

You can read your whole system's state from his face before you read a
single number — and the numbers are all there too: CPU, RAM, GPU, and VRAM
with live scopes, peaks, and averages, in an interface that commits to the
retro bit all the way down.

## Why you might like it

- **Efficient by design.** Rust front to back, software-rendered into one
  texture, sensor polling decoupled from drawing. No Electron, no WebView,
  no surprise 400 MB helper process.
- **It's a character, not a widget.** Moods, a boot animation, patrol
  rounds, speech bubbles, a knock on whichever card is in trouble.
- **It respects your machine.** No account, no cloud, no telemetry. The
  only sockets it opens are localhost (for the phone companion) and an
  update check you trigger yourself.
- **Three skins, two layouts.** Classic black-phosphor, a light theme, and
  Ampy98 — a loving stock-grey throwback with sunken bezels and LED-green
  scopes. Instant (big numbers) or Graph (scopes), switchable live.

| Classic | Light |
|---|---|
| ![Classic skin](docs/media/dashboard-classic.png) | ![Light skin](docs/media/dashboard-light.png) |

## The phone trick

Got an old Android phone in a drawer? Give it a retirement job. Plug it in
over USB and it becomes Ampy's second home — a little desk display with the
same live dashboard, built for sitting next to your tower:

<div align="center">
<img src="docs/media/companion.png" width="720" alt="Ampy Companion on a phone, landscape">
</div>

It streams a few KB/s of sensor data over the USB cable (an adb reverse
tunnel — nothing touches your network), renders natively at the phone's
resolution, and takes care of OLED panels with pixel-shifting, luminance
breathing, and a deep dim when things are calm. Unplug the cable and Ampy
gets... emotional:

<div align="center">
<img src="docs/media/companion-unplugged.png" width="720" alt="The disconnected screen">
</div>

## Getting started

### Windows (the dashboard)

1. Grab `ampy-windows.zip` from the
   [latest release](https://github.com/HSScodes/ampy/releases/latest).
2. Unzip anywhere and run `ampy.exe`. That's it — no installer, no admin
   rights. Settings live in `%APPDATA%\Ampy`.
3. SmartScreen will warn you the first time: these builds aren't code-signed
   yet (certificates cost real money this project doesn't have yet). Verify
   the SHA-256 from the release page if you like, or build from source
   below. "More info → Run anyway."

**Keys:** `O` settings · `G` graph/instant · `S` skin · `F` fullscreen ·
`N` next GPU. Close to tray and it keeps watching from the corner.

### Android (the companion) — optional

You need the desktop app running; the phone is a display for it, not a
standalone monitor. One-time setup:

1. Install `ampy-companion.apk` from the same release on the phone (Android
   8+, arm64 — you'll need to allow installs from your browser or file
   manager).
2. On the phone, enable **Developer Options** (tap *Settings → About →
   Build number* seven times), then turn on **USB debugging** inside
   Developer Options. This is what lets the PC push data over the cable —
   it's also why no network permissions are needed.
3. You also need `adb` on the PC ([platform-tools](https://developer.android.com/tools/releases/platform-tools),
   unzip it anywhere on your PATH). If you've ever done anything
   Android-dev-adjacent, you already have it.

Daily flow after that:

1. Plug the phone into the PC while Ampy is running.
2. First time only: accept the **"Allow USB debugging?"** prompt on the
   phone (tick "always allow").
3. The desktop app spots the phone, opens the tunnel, and launches the
   companion on it by itself. The desktop window quietly retires to the
   tray — the phone *is* the dashboard now.
4. Unplug whenever; the desktop window comes back, and the phone shows the
   "bring him home" screen until next time.

Full details — and how to build the APK yourself — in
[docs/BUILDING_ANDROID.md](docs/BUILDING_ANDROID.md).

## Building from source

```powershell
git clone https://github.com/HSScodes/ampy
cd ampy
cargo run -p ampy --release
```

That's the whole desktop build. Stable Rust 1.77+, no special setup.
Android instructions: [docs/BUILDING_ANDROID.md](docs/BUILDING_ANDROID.md).

## A note on sensors (and one honest caveat)

CPU and RAM usage work everywhere. GPU usage and VRAM work for **any
vendor** — Intel iGPUs included — read from Windows' own GPU performance
counters and DXGI, the same sources Task Manager uses. On NVIDIA, NVML adds
GPU temperature and clock on top; there's no generic Windows API for those,
so other vendors show usage and memory only (for now). Reports from
unusual hardware are very welcome.

**CPU temperature is the caveat.** Reading it on Windows requires a kernel
driver, and we have an in-house one in the works — but shipping a kernel
driver to the public means paying the Microsoft tax: an EV certificate plus
WHQL attestation signing, hundreds of dollars a year. This project is free
and open source and simply can't pay that yet. So rather than bundle
something sketchy or show a dead `TEMP --` forever, Ampy hides the field
until a trustworthy source exists. The Linux build won't have this problem —
no signing tax there — and CPU temperature will ship with it from day one.

## What's next

Roughly in order: real walking animation art (the current strips are
placeholders, and yes, he knows), an amber phosphor skin, the Linux build,
Wi-Fi for the companion so the cable becomes optional, and the signed CPU
temperature driver. If any of that sounds fun to build, see
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). The Ampy character and name are part of this project's
identity — fork the code, but please give your fork's pet its own name.
