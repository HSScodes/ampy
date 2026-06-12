//! Generates the visual-regression acceptance matrix.

use ampy_sensors::HardwareSnapshot;
use ampy_ui::{DashboardOptions, History, Layout, OverlayModel, Palette, Scene, SkinKind};
use std::fs;

fn main() -> anyhow::Result<()> {
    fs::create_dir_all("../../design/references/generated")?;
    let snapshot = HardwareSnapshot::demo();
    // Varied (deterministic) history so graph captures show real equalizer
    // movement instead of a flat line.
    let mut history = History::new(120);
    let mut sample = snapshot.clone();
    for step in 0..120 {
        let phase = step as f32 / 120.0 * std::f32::consts::TAU;
        sample.cpu.utilization_percent =
            (25.0 + (phase * 3.0).sin() * 18.0 + (phase * 7.0).sin() * 8.0).clamp(2.0, 100.0);
        sample.memory.utilization_percent = (38.0 + (phase * 2.0).sin() * 6.0).clamp(2.0, 100.0);
        if let Some(gpu) = sample.gpus.first_mut() {
            gpu.utilization_percent = Some(
                (30.0 + (phase * 4.0).sin() * 30.0 + (phase * 11.0).cos() * 12.0).clamp(2.0, 100.0),
            );
            gpu.vram_used_bytes = Some(1_470_000_000 + (step % 24) * 41_000_000);
        }
        history.push(&sample);
    }

    for skin in [SkinKind::Classic, SkinKind::Light, SkinKind::Ampy98] {
        for layout in [Layout::Instant, Layout::Graph] {
            for (width, height) in [(720, 576), (1024, 600), (1280, 720), (1920, 1080)] {
                let mut scene = Scene::new(width, height, Palette::new(skin));
                scene.render(
                    layout,
                    &snapshot,
                    &snapshot,
                    &history,
                    "16:48",
                    &DashboardOptions {
                        // Sample steady state: past Ampy's boot animation.
                        animation_phase: 30.0 * 4.0,
                        ..DashboardOptions::default()
                    },
                    None,
                );
                let path = format!(
                    "../../design/references/generated/{skin:?}_{layout:?}_{width}x{height}.png"
                )
                .to_lowercase();
                scene.save_png(&path)?;
                println!("wrote {path}");
            }
        }
    }

    // Companion living dashboard (landscape only by design).
    let mut options = DashboardOptions::default();
    options.animation_phase = 30.0 * 4.0; // past the enter animation
    for skin in [SkinKind::Classic, SkinKind::Ampy98] {
        for (width, height) in [(720, 576), (1600, 746)] {
            for link_active in [true, false] {
                let mut scene = Scene::new(width, height, Palette::new(skin));
                scene.render_companion(
                    Layout::Graph,
                    &snapshot,
                    &snapshot,
                    &history,
                    if link_active { "16:48" } else { "--:--" },
                    "WED - JUN 11",
                    link_active,
                    None,
                    None,
                    &options,
                );
                let state = if link_active { "" } else { "_unplugged" };
                let path = format!(
                    "../../design/references/generated/companion_{skin:?}_{width}x{height}{state}.png"
                )
                .to_lowercase();
                scene.save_png(&path)?;
                println!("wrote {path}");
            }
        }
    }

    let mut scene = Scene::new(1024, 600, Palette::new(SkinKind::Light));
    scene.render(
        Layout::Instant,
        &snapshot,
        &snapshot,
        &history,
        "16:48",
        &DashboardOptions::default(),
        Some(&OverlayModel {
            title: "APPEARANCE".to_owned(),
            subtitle: "SETUP 2/6  |  AMPY".to_owned(),
            items: vec![
                "SKIN                 LIGHT".to_owned(),
                "LAYOUT               INSTANT".to_owned(),
                "UNITS                METRIC".to_owned(),
                "SCANLINES            ON".to_owned(),
                "BURN-IN MITIGATION   ON".to_owned(),
                "MODULE PRESET        ALL".to_owned(),
            ],
            help: Vec::new(),
            selected: 0,
            footer: "UP/DOWN SELECT  LEFT/RIGHT CHANGE  ENTER APPLY  PGUP/PGDN PAGE  O CLOSE"
                .to_owned(),
        }),
    );
    let path = "../../design/references/generated/light_first_run_1024x600.png";
    scene.save_png(path)?;
    println!("wrote {path}");
    Ok(())
}
