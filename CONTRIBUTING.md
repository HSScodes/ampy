# Contributing

Thanks for stopping by. Ampy is young and small on purpose — that's the brand.

## Ground rules

- **Tiny is a feature.** The desktop app idles at about 2 MB resident when
  minimized to the tray. PRs that add dependencies or background work need to
  justify their bytes and wakeups.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and
  `cargo test --workspace` must pass.
- The renderer (`crates/ui`) is software rasterization (tiny-skia) blitted
  through wgpu — keep it free of windowing/event-loop code so the desktop app
  and the Android companion can both drive it.

## Good first contributions

- **Skins.** A skin is a palette + per-theme icon set (see
  `crates/ui/src/theme.rs` and `crates/ui/assets/`).
- **Sprite art.** Ampy animations are 128×128 frames in horizontal strips at
  8 fps (`crates/ui/assets/ampy/`). The walk and knock strips are placeholder
  art — better ones are very welcome.
- **Hardware reports.** Sensor coverage varies wildly by machine; an issue
  with your hardware and what shows up (or doesn't) is genuinely useful.

## Bug reports

Include OS, GPU, whether the phone companion was connected, and the log
output if you have it. Screenshots beat prose.
