//! Themed egui layer used for first-run setup, settings, and diagnostics.

use crate::config::Skin;
use crate::overlay::{OverlayAction, OverlayController};
use crate::settings::Settings;
use ampy_sensors::HardwareSnapshot;
use egui::{Align, Color32, FontId, Layout, RichText, Stroke, ViewportId};
use winit::event::WindowEvent;
use winit::window::Window;

pub struct EguiFrame {
    pub paint_jobs: Vec<egui::ClippedPrimitive>,
    pub textures_delta: egui::TexturesDelta,
    pub screen: egui_wgpu::ScreenDescriptor,
}

pub struct EguiOverlay {
    context: egui::Context,
    state: egui_winit::State,
}

impl EguiOverlay {
    pub fn new(window: &Window) -> Self {
        let context = egui::Context::default();
        let state = egui_winit::State::new(
            context.clone(),
            ViewportId::ROOT,
            window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        Self { context, state }
    }

    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> bool {
        self.state.on_window_event(window, event).consumed
    }

    pub fn build(
        &mut self,
        window: &Window,
        controller: &mut OverlayController,
        settings: &mut Settings,
        snapshot: &HardwareSnapshot,
    ) -> (Option<EguiFrame>, Vec<OverlayAction>) {
        if !controller.open {
            return (None, Vec::new());
        }

        let input = self.state.take_egui_input(window);
        let mut actions = Vec::new();
        let full_output = self.context.run(input, |ctx| {
            apply_style(ctx, settings.skin);
            let model = controller
                .model(settings, snapshot)
                .expect("open overlay has a model");
            let available = ctx.screen_rect();
            let panel_width = (available.width() * 0.76).clamp(480.0, 920.0);

            egui::Window::new("product-settings")
                .title_bar(false)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .min_width(panel_width)
                .max_width(panel_width)
                .show(ctx, |ui| {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(&model.title)
                            .font(FontId::proportional(30.0))
                            .strong()
                            .color(accent(settings.skin)),
                    );
                    ui.label(
                        RichText::new(&model.subtitle)
                            .font(FontId::monospace(13.0))
                            .color(dim(settings.skin)),
                    );
                    ui.separator();

                    egui::ScrollArea::vertical()
                        .max_height((available.height() * 0.58).max(260.0))
                        .show(ui, |ui| {
                            for (index, item) in model.items.iter().enumerate() {
                                let selected = model.selected == index;
                                let mut response = ui.add_sized(
                                    [ui.available_width(), 34.0],
                                    egui::Button::new(
                                        RichText::new(item).font(FontId::monospace(15.0)),
                                    )
                                    .selected(selected),
                                );
                                if let Some(help) = model.help.get(index) {
                                    response = response.on_hover_text(
                                        RichText::new(help).font(FontId::proportional(13.0)),
                                    );
                                }
                                if response.clicked() {
                                    controller.select_item(index, settings, snapshot);
                                    actions.push(controller.activate(settings, snapshot));
                                }
                            }
                        });

                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("PREVIOUS").clicked() {
                            controller.previous_page();
                        }
                        if ui.button("NEXT").clicked() {
                            controller.next_page();
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("CLOSE").clicked() {
                                actions.push(OverlayAction::Close);
                            }
                        });
                    });
                    ui.label(
                        RichText::new(&model.footer)
                            .font(FontId::monospace(11.0))
                            .color(dim(settings.skin)),
                    );
                });
        });
        self.state
            .handle_platform_output(window, full_output.platform_output);
        let size = window.inner_size();
        let pixels_per_point = full_output.pixels_per_point;
        let paint_jobs = self
            .context
            .tessellate(full_output.shapes, pixels_per_point);
        (
            Some(EguiFrame {
                paint_jobs,
                textures_delta: full_output.textures_delta,
                screen: egui_wgpu::ScreenDescriptor {
                    size_in_pixels: [size.width.max(1), size.height.max(1)],
                    pixels_per_point,
                },
            }),
            actions,
        )
    }
}

fn apply_style(ctx: &egui::Context, skin: Skin) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = match skin {
        Skin::Classic => Color32::from_rgb(0, 8, 12),
        Skin::Light => Color32::from_rgba_premultiplied(5, 24, 40, 246),
        // Ampy98: solid stock-gray panel with black text.
        Skin::Ampy98 => Color32::from_rgb(192, 192, 192),
    };
    visuals.window_fill = visuals.panel_fill;
    visuals.window_stroke = Stroke::new(2.0, accent(skin));
    visuals.selection.bg_fill = match skin {
        Skin::Classic => Color32::from_rgb(0, 62, 76),
        Skin::Light => Color32::from_rgb(16, 82, 112),
        Skin::Ampy98 => Color32::from_rgb(0, 0, 132),
    };
    visuals.selection.stroke = Stroke::new(1.0, accent(skin));
    if skin == Skin::Ampy98 {
        // Classic gray controls: black text, light raised button faces.
        visuals.override_text_color = Some(Color32::from_rgb(0, 0, 0));
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(192, 192, 192);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(212, 208, 200);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(212, 208, 200);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(224, 223, 217);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(224, 223, 217);
        visuals.widgets.active.bg_fill = Color32::from_rgb(176, 176, 176);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(176, 176, 176);
        let ink = Stroke::new(1.0, Color32::from_rgb(0, 0, 0));
        visuals.widgets.inactive.fg_stroke = ink;
        visuals.widgets.hovered.fg_stroke = ink;
        visuals.widgets.active.fg_stroke = ink;
        visuals.widgets.noninteractive.fg_stroke = ink;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(128, 128, 128));
    } else {
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(2, 18, 28);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(8, 48, 68);
        visuals.widgets.active.bg_fill = Color32::from_rgb(12, 72, 88);
        visuals.widgets.noninteractive.fg_stroke =
            Stroke::new(1.0, Color32::from_rgb(122, 226, 255));
    }
    ctx.set_visuals(visuals);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.visuals.window_rounding =
        egui::Rounding::same(if matches!(skin, Skin::Classic | Skin::Ampy98) {
            1.0
        } else {
            12.0
        });
    ctx.set_style(style);
}

fn accent(skin: Skin) -> Color32 {
    match skin {
        Skin::Classic => Color32::from_rgb(0, 248, 220),
        Skin::Light => Color32::from_rgb(82, 255, 238),
        Skin::Ampy98 => Color32::from_rgb(0, 0, 132),
    }
}

fn dim(skin: Skin) -> Color32 {
    match skin {
        Skin::Classic => Color32::from_rgb(0, 138, 184),
        Skin::Light => Color32::from_rgb(78, 168, 205),
        Skin::Ampy98 => Color32::from_rgb(64, 64, 64),
    }
}
