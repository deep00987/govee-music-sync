#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use govee_music_sync::audio::{list_render_devices, AudioDeviceInfo, AudioEngineHandle};
use govee_music_sync::ble::{BleCommand, BleHandle};
use govee_music_sync::config::AppConfig;
use govee_music_sync::dsp::MEL_BANDS;
use govee_music_sync::modes::{
    AppMode, ColorMode, LightingEngine, MusicStyle, NormalStyle, RenderInput, PRESET_PALETTES,
    QUICK_SWATCHES,
};
use govee_music_sync::protocol::{
    apply_calibration, parse_hex_color, rgb_to_hex, ProtocolMode,
};
use std::time::{Duration, Instant};

// Minimalist obsidian palette matched to the setup
const BG: Color32 = Color32::from_rgb(13, 13, 19);
const CARD: Color32 = Color32::from_rgb(22, 22, 31);
const CHIP: Color32 = Color32::from_rgb(33, 33, 47);
const BORDER: Color32 = Color32::from_rgb(44, 44, 62);
const TEXT: Color32 = Color32::from_rgb(242, 242, 248);
const MUTED: Color32 = Color32::from_rgb(144, 144, 170);
const ACCENT: Color32 = Color32::from_rgb(240, 40, 250);
const ACCENT_BG: Color32 = Color32::from_rgb(142, 24, 158);
const OK: Color32 = Color32::from_rgb(53, 224, 154);
const WARN: Color32 = Color32::from_rgb(255, 180, 72);
const ERR: Color32 = Color32::from_rgb(255, 92, 114);

struct GoveeApp {
    cfg: AppConfig,
    show_settings: bool,
    hex_input: String,
    power_on: bool,
    ble: BleHandle,
    audio: AudioEngineHandle,
    audio_devices: Vec<AudioDeviceInfo>,
    engine: LightingEngine,
    last_send_ts: Instant,
    last_save_ts: Instant,
    dirty_cfg: bool,
    preview_rgb: [u8; 3],
    synced_mac: String,
}

impl GoveeApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = BG;
        visuals.panel_fill = BG;
        visuals.widgets.noninteractive.bg_fill = CARD;
        visuals.widgets.inactive.bg_fill = CHIP;
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 42, 68);
        visuals.widgets.active.bg_fill = ACCENT_BG;
        visuals.selection.bg_fill = ACCENT_BG;
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        cc.egui_ctx.set_visuals(visuals);

        let cfg = AppConfig::load();
        let hex_input = rgb_to_hex(cfg.base_rgb);
        let audio_devices = list_render_devices();
        let wanted_audio = if cfg.audio_device.is_empty() {
            None
        } else {
            Some(cfg.audio_device.clone())
        };
        let audio = AudioEngineHandle::start(wanted_audio, cfg.sensitivity, cfg.smoothness);
        let ble = BleHandle::spawn();

        if cfg.auto_connect {
            ble.send(BleCommand::Connect {
                address: cfg.address.clone(),
                protocol: cfg.protocol_mode,
                scale_255: cfg.scale_255,
            });
        }

        let now = Instant::now();
        Self {
            preview_rgb: cfg.base_rgb,
            synced_mac: cfg.address.clone(),
            cfg,
            show_settings: false,
            hex_input,
            power_on: true,
            ble,
            audio,
            audio_devices,
            engine: LightingEngine::default(),
            last_send_ts: now - Duration::from_secs(1),
            last_save_ts: now,
            dirty_cfg: false,
        }
    }

    fn mark_dirty(&mut self) {
        self.dirty_cfg = true;
    }

    fn maybe_save(&mut self) {
        if self.dirty_cfg && self.last_save_ts.elapsed() >= Duration::from_millis(350) {
            self.cfg.save();
            self.dirty_cfg = false;
            self.last_save_ts = Instant::now();
        }
    }

    fn restart_audio(&mut self) {
        let wanted = if self.cfg.audio_device.is_empty() {
            None
        } else {
            Some(self.cfg.audio_device.clone())
        };
        self.audio = AudioEngineHandle::start(wanted, self.cfg.sensitivity, self.cfg.smoothness);
    }

    fn set_base_rgb(&mut self, rgb: [u8; 3]) {
        self.cfg.base_rgb = rgb;
        self.hex_input = rgb_to_hex(rgb);
        self.mark_dirty();
    }

    fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) {
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui);
            });
    }

    fn chip(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
        let btn = egui::Button::new(
            RichText::new(label)
                .size(12.0)
                .color(if active { Color32::WHITE } else { TEXT }),
        )
        .fill(if active { ACCENT_BG } else { CHIP })
        .stroke(Stroke::new(
            1.0_f32,
            if active { ACCENT } else { Color32::TRANSPARENT },
        ))
        .corner_radius(CornerRadius::same(8));
        ui.add(btn).clicked()
    }

    fn section_label(ui: &mut egui::Ui, text: &str) {
        ui.label(RichText::new(text).size(10.0).strong().color(MUTED));
        ui.add_space(4.0);
    }

    fn draw_preview(&self, ui: &mut egui::Ui, spectrum: &[f32; MEL_BANDS], music_active: bool) {
        let col = Color32::from_rgb(
            self.preview_rgb[0],
            self.preview_rgb[1],
            self.preview_rgb[2],
        );
        let lum = (self.preview_rgb[0] as u16
            + self.preview_rgb[1] as u16
            + self.preview_rgb[2] as u16) as f32
            / 765.0;
        let w = ui.available_width();

        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), egui::Sense::hover());
        {
            let p = ui.painter();
            if self.power_on && lum > 0.06 {
                let glow = Color32::from_rgba_unmultiplied(
                    self.preview_rgb[0],
                    self.preview_rgb[1],
                    self.preview_rgb[2],
                    (lum * 85.0) as u8,
                );
                p.rect_filled(rect.expand(4.0), CornerRadius::same(12), glow);
            }
            p.rect_filled(rect, CornerRadius::same(9), col);
            let txt = if !self.power_on {
                "OFF".to_string()
            } else {
                rgb_to_hex(self.preview_rgb)
            };
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                txt,
                egui::FontId::monospace(10.5),
                if lum > 0.52 {
                    Color32::from_rgb(16, 16, 22)
                } else {
                    Color32::WHITE
                },
            );
        }

        if music_active {
            ui.add_space(8.0);
            let (sr, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::hover());
            let p = ui.painter();
            let gap = 4.0;
            let bw = ((sr.width() - gap * (MEL_BANDS as f32 - 1.0)) / MEL_BANDS as f32).max(4.0);
            for (i, &v) in spectrum.iter().enumerate() {
                let t = i as f32 / (MEL_BANDS - 1) as f32;
                let bar_c = Color32::from_rgba_unmultiplied(
                    (240.0 * (1.0 - t) + 0.0 * t) as u8,
                    (40.0 * (1.0 - t) + 212.0 * t) as u8,
                    252,
                    210,
                );
                let x = sr.min.x + (i as f32) * (bw + gap);
                let h = (v.clamp(0.0, 1.0) * sr.height()).max(2.0);
                p.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x, sr.max.y - h),
                        egui::pos2(x + bw, sr.max.y),
                    ),
                    CornerRadius::same(2),
                    bar_c,
                );
            }
        }
    }

    fn draw_color_controls(&mut self, ui: &mut egui::Ui, is_music: bool) {
        let color_mode = if is_music {
            &mut self.cfg.music_color_mode
        } else {
            &mut self.cfg.normal_color_mode
        };
        let options = if is_music {
            ColorMode::MUSIC_OPTIONS
        } else {
            ColorMode::NORMAL_OPTIONS
        };

        Self::section_label(ui, "COLOR");
        ui.horizontal_wrapped(|ui| {
            for &cm in options {
                if Self::chip(ui, cm.label(), *color_mode == cm) {
                    *color_mode = cm;
                    self.dirty_cfg = true;
                }
            }
        });

        let active_cm = *color_mode;
        ui.add_space(10.0);

        match active_cm {
            ColorMode::Single => {
                ui.horizontal_wrapped(|ui| {
                    for &(name, rgb) in QUICK_SWATCHES {
                        let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                        let sel = self.cfg.base_rgb == rgb;
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(26.0, 24.0), egui::Sense::click());
                        ui.painter().rect_filled(r, CornerRadius::same(6), c);
                        if sel {
                            ui.painter().rect_stroke(
                                r,
                                CornerRadius::same(6),
                                Stroke::new(2.0_f32, Color32::WHITE),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if resp
                            .on_hover_text(format!("{name} ({})", rgb_to_hex(rgb)))
                            .clicked()
                        {
                            self.set_base_rgb(rgb);
                        }
                    }
                    let mut col3 = self.cfg.base_rgb;
                    if ui.color_edit_button_srgb(&mut col3).changed() {
                        self.set_base_rgb(col3);
                    }
                    let resp = ui.add_sized(
                        [74.0, 24.0],
                        egui::TextEdit::singleline(&mut self.hex_input)
                            .font(egui::TextStyle::Monospace),
                    );
                    if resp.changed() {
                        if let Some(parsed) = parse_hex_color(&self.hex_input) {
                            self.cfg.base_rgb = parsed;
                            self.mark_dirty();
                        }
                    }
                });
            }

            ColorMode::Palette => {
                ui.horizontal_wrapped(|ui| {
                    for pal in PRESET_PALETTES {
                        let active = self.cfg.palette_id == pal.id;
                        let (resp, p) =
                            ui.allocate_painter(Vec2::new(150.0, 32.0), egui::Sense::click());
                        let rect = resp.rect;
                        p.rect_filled(
                            rect,
                            CornerRadius::same(7),
                            if active { ACCENT_BG } else { CHIP },
                        );
                        p.rect_stroke(
                            rect,
                            CornerRadius::same(7),
                            Stroke::new(1.0_f32, if active { ACCENT } else { BORDER }),
                            egui::StrokeKind::Inside,
                        );
                        let sw_w = (rect.width() - 14.0) / pal.colors.len() as f32;
                        for (i, c) in pal.colors.iter().enumerate() {
                            p.rect_filled(
                                egui::Rect::from_min_size(
                                    egui::pos2(rect.min.x + 7.0 + i as f32 * sw_w, rect.max.y - 9.0),
                                    Vec2::new(sw_w, 4.0),
                                ),
                                CornerRadius::same(2),
                                Color32::from_rgb(c[0], c[1], c[2]),
                            );
                        }
                        p.text(
                            egui::pos2(rect.min.x + 8.0, rect.min.y + 11.0),
                            egui::Align2::LEFT_CENTER,
                            pal.name,
                            egui::FontId::proportional(11.0),
                            if active { Color32::WHITE } else { TEXT },
                        );
                        if resp.clicked() {
                            self.cfg.apply_preset_palette(pal.id);
                            self.mark_dirty();
                        }
                    }
                });

                ui.add_space(6.0);
                let mut remove_idx = None;
                let mut edited = false;
                ui.horizontal_wrapped(|ui| {
                    let can_remove = self.cfg.custom_palette.len() > 2;
                    for (i, rgb) in self.cfg.custom_palette.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.color_edit_button_srgb(rgb).changed() {
                                edited = true;
                            }
                            if can_remove && ui.small_button("×").clicked() {
                                remove_idx = Some(i);
                            }
                        });
                    }
                    if ui.small_button("+").on_hover_text("Add swatch").clicked() {
                        self.cfg.custom_palette.push(self.cfg.base_rgb);
                        edited = true;
                    }
                });
                if let Some(i) = remove_idx {
                    self.cfg.custom_palette.remove(i);
                    edited = true;
                }
                if edited {
                    self.cfg.palette_id = "custom".into();
                    self.mark_dirty();
                }
            }

            ColorMode::Gradient => {
                ui.label(
                    RichText::new("Smoothly maps bass → violet, mids → magenta, and highs → cyan.")
                        .size(11.5)
                        .color(MUTED),
                );
            }

            ColorMode::Dynamic => {
                ui.label(
                    RichText::new(if is_music {
                        "Smooth organic hue flow that accelerates with song energy & beats."
                    } else {
                        "Smooth continuous rainbow spectrum flow."
                    })
                    .size(11.5)
                    .color(MUTED),
                );
            }
        }
    }

    fn draw_settings_panel(&mut self, ui: &mut egui::Ui, active_audio: &str) {
        Self::card(ui, |ui| {
            Self::section_label(ui, "DEVICE & CALIBRATION");
            ui.horizontal(|ui| {
                ui.label(RichText::new("MAC:").size(11.5).color(MUTED));
                if ui
                    .add_sized(
                        [165.0, 22.0],
                        egui::TextEdit::singleline(&mut self.cfg.address)
                            .hint_text("auto-discover")
                            .font(egui::TextStyle::Monospace),
                    )
                    .changed()
                {
                    self.mark_dirty();
                }
                if ui.button("Test R→G→B→#F028FA").clicked() {
                    self.ble.send(BleCommand::TestSequence {
                        protocol: self.cfg.protocol_mode,
                        scale_255: self.cfg.scale_255,
                    });
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Protocol:").size(11.5).color(MUTED));
                let prev = self.cfg.protocol_mode;
                egui::ComboBox::from_id_salt("proto_cb")
                    .selected_text(self.cfg.protocol_mode.label())
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for &pm in ProtocolMode::ALL {
                            ui.selectable_value(&mut self.cfg.protocol_mode, pm, pm.label());
                        }
                    });
                if self.cfg.protocol_mode != prev {
                    self.ble.send(BleCommand::SetProtocol {
                        protocol: self.cfg.protocol_mode,
                        scale_255: self.cfg.scale_255,
                    });
                    self.mark_dirty();
                }
                if ui
                    .checkbox(&mut self.cfg.auto_connect, "Auto-connect")
                    .changed()
                {
                    self.mark_dirty();
                }
                if ui
                    .checkbox(&mut self.cfg.scale_255, "0–255 brightness")
                    .changed()
                {
                    self.ble.send(BleCommand::SetProtocol {
                        protocol: self.cfg.protocol_mode,
                        scale_255: self.cfg.scale_255,
                    });
                    self.mark_dirty();
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Audio:").size(11.5).color(MUTED));
                let sel = if self.cfg.audio_device.is_empty() {
                    if active_audio.is_empty() {
                        "[Default Output]".to_string()
                    } else {
                        format!("[Default] {active_audio}")
                    }
                } else {
                    self.cfg.audio_device.clone()
                };
                let mut restart = false;
                egui::ComboBox::from_id_salt("aud_cb")
                    .selected_text(sel)
                    .width(ui.available_width() - 80.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(
                                &mut self.cfg.audio_device,
                                String::new(),
                                "[Default Output]",
                            )
                            .clicked()
                        {
                            restart = true;
                        }
                        for dev in &self.audio_devices {
                            let label = if dev.is_default {
                                format!("[Default] {}", dev.name)
                            } else {
                                dev.name.clone()
                            };
                            if ui
                                .selectable_value(
                                    &mut self.cfg.audio_device,
                                    dev.name.clone(),
                                    label,
                                )
                                .clicked()
                            {
                                restart = true;
                            }
                        }
                    });
                if ui.button("Refresh").clicked() {
                    self.audio_devices = list_render_devices();
                    restart = true;
                }
                if restart {
                    self.mark_dirty();
                    self.restart_audio();
                }
            });

            ui.add_space(6.0);
            let mut changed = false;
            changed |= ui
                .add(egui::Slider::new(&mut self.cfg.fps, 12..=30).text("BLE Update Hz"))
                .changed();
            ui.add_space(4.0);
            ui.label(
                RichText::new("RGB tint calibration (lower Green if #F028FA looks pastel vs fans/RAM):")
                    .size(10.5)
                    .color(MUTED),
            );
            changed |= ui
                .add(egui::Slider::new(&mut self.cfg.gains[0], 0.3..=1.2).text("Red"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut self.cfg.gains[1], 0.0..=1.2).text("Green"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut self.cfg.gains[2], 0.3..=1.2).text("Blue"))
                .changed();
            if ui.small_button("Reset Tint").clicked() {
                self.cfg.gains = [1.0, 1.0, 1.0];
                changed = true;
            }
            if changed {
                self.mark_dirty();
            }

            ui.add_space(10.0);
            ui.label(
                RichText::new("Unofficial hobby project · Not affiliated with Govee · Personal use only, run at your own risk.")
                    .size(9.5)
                    .color(MUTED),
            );
        });
    }
}

impl eframe::App for GoveeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let (peek_frame, audio_err, active_audio) = self.audio.peek();
        let ble_status = self.ble.snapshot();

        if !ble_status.resolved_address.is_empty() && ble_status.resolved_address != self.synced_mac
        {
            self.synced_mac = ble_status.resolved_address.clone();
            self.cfg.address = ble_status.resolved_address.clone();
            self.mark_dirty();
        }

        let is_music = self.cfg.app_mode == AppMode::Music;
        let elapsed = now.duration_since(self.last_send_ts);
        let send_interval = Duration::from_secs_f32(1.0 / self.cfg.fps.clamp(15, 35) as f32);
        let has_onset = peek_frame.is_kick || peek_frame.is_snare || peek_frame.is_drop;
        let should_send =
            elapsed >= send_interval || (is_music && has_onset && elapsed >= Duration::from_millis(18));
        let mut audio_frame = peek_frame;
        if should_send {
            // Consume latched kick/snare/drop triggers ONLY on frames that actually render & transmit!
            audio_frame = self.audio.snapshot().0;
            let dt = elapsed.as_secs_f32().clamp(0.01, 0.2);
            let active_cm = if is_music {
                self.cfg.music_color_mode
            } else {
                self.cfg.normal_color_mode
            };
            let inp = RenderInput {
                app_mode: self.cfg.app_mode,
                normal_style: self.cfg.normal_style,
                music_style: self.cfg.music_style,
                color_mode: active_cm,
                base_rgb: self.cfg.base_rgb,
                palette: self.cfg.active_palette(),
                speed: self.cfg.normal_speed,
                smoothness: self.cfg.smoothness,
                floor_glow: self.cfg.floor_glow,
                dt,
            };
            let raw = self.engine.render(audio_frame, &inp);
            let cal = apply_calibration(raw, self.cfg.gains, self.cfg.max_brightness);
            if !ble_status.testing {
                self.preview_rgb = if self.power_on { cal } else { [0, 0, 0] };
                if ble_status.connected && self.power_on {
                    self.ble.send_frame(cal);
                }
            }
            self.last_send_ts = now;
        }
        if ble_status.testing {
            self.preview_rgb = ble_status.override_rgb.unwrap_or(self.preview_rgb);
        }

        self.maybe_save();
        ctx.request_repaint_after(Duration::from_millis(if is_music { 12 } else { 16 }));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::same(16)))
            .show(ctx, |ui| {
                // Minimalist Header Bar
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Music Sync").size(19.0).strong().color(TEXT));
                    ui.label(
                        RichText::new("for Govee H6178 · Unofficial")
                            .size(10.5)
                            .color(MUTED),
                    );
                    let dot_c = if ble_status.is_error || (is_music && audio_err.is_some()) {
                        ERR
                    } else if ble_status.testing {
                        WARN
                    } else if ble_status.connected {
                        OK
                    } else {
                        MUTED
                    };
                    let (dr, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dr.center(), 4.0, dot_c);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let gear = Self::chip(ui, "Settings", self.show_settings);
                        if gear {
                            self.show_settings = !self.show_settings;
                        }
                        let pwr_btn = egui::Button::new(
                            RichText::new(if self.power_on { "On" } else { "Off" })
                                .size(12.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(if self.power_on {
                            Color32::from_rgb(35, 132, 95)
                        } else {
                            Color32::from_rgb(95, 38, 48)
                        })
                        .corner_radius(CornerRadius::same(8));
                        if ui.add(pwr_btn).clicked() {
                            self.power_on = !self.power_on;
                            self.ble.send(BleCommand::Power(self.power_on));
                        }
                        if ble_status.connected {
                            if Self::chip(ui, "Disconnect", false) {
                                self.ble.send(BleCommand::Disconnect);
                            }
                        } else if Self::chip(ui, "Connect", true) {
                            self.ble.send(BleCommand::Connect {
                                address: self.cfg.address.clone(),
                                protocol: self.cfg.protocol_mode,
                                scale_255: self.cfg.scale_255,
                            });
                        }
                    });
                });

                // Subtle single-line status
                let msg = if is_music {
                    if let Some(ref e) = audio_err {
                        e.as_str()
                    } else {
                        ble_status.message.as_str()
                    }
                } else {
                    ble_status.message.as_str()
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(msg).size(10.5).color(MUTED));
                    if ble_status.connected {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} fps", ble_status.tx_fps))
                                    .monospace()
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        });
                    }
                });

                ui.add_space(10.0);

                // Sleek Preview + (Music Mode only) Mel Visualizer
                Self::card(ui, |ui| {
                    self.draw_preview(ui, &audio_frame.spectrum, is_music && self.power_on);
                });

                ui.add_space(10.0);

                // Big, unmistakable 2-way toggle: Normal Mode vs Music Mode
                ui.columns(2, |cols| {
                    let norm_active = self.cfg.app_mode == AppMode::Normal;
                    let mus_active = self.cfg.app_mode == AppMode::Music;
                    let b_norm = egui::Button::new(
                        RichText::new("Normal Mode")
                            .size(13.5)
                            .strong()
                            .color(if norm_active { Color32::WHITE } else { MUTED }),
                    )
                    .fill(if norm_active { ACCENT_BG } else { CARD })
                    .stroke(Stroke::new(1.0_f32, if norm_active { ACCENT } else { BORDER }))
                    .corner_radius(CornerRadius::same(10));
                    if cols[0].add_sized([cols[0].available_width(), 38.0], b_norm).clicked() {
                        self.cfg.app_mode = AppMode::Normal;
                        self.mark_dirty();
                    }

                    let b_mus = egui::Button::new(
                        RichText::new("Music Mode")
                            .size(13.5)
                            .strong()
                            .color(if mus_active { Color32::WHITE } else { MUTED }),
                    )
                    .fill(if mus_active { ACCENT_BG } else { CARD })
                    .stroke(Stroke::new(1.0_f32, if mus_active { ACCENT } else { BORDER }))
                    .corner_radius(CornerRadius::same(10));
                    if cols[1].add_sized([cols[1].available_width(), 38.0], b_mus).clicked() {
                        self.cfg.app_mode = AppMode::Music;
                        self.mark_dirty();
                    }
                });

                ui.add_space(10.0);

                egui::ScrollArea::vertical().show(ui, |ui| {
                    Self::card(ui, |ui| {
                        if !is_music {
                            // --- NORMAL MODE ---
                            Self::section_label(ui, "STYLE");
                            ui.horizontal_wrapped(|ui| {
                                for &st in NormalStyle::ALL {
                                    if Self::chip(ui, st.label(), self.cfg.normal_style == st) {
                                        self.cfg.normal_style = st;
                                        self.mark_dirty();
                                    }
                                }
                            });

                            ui.add_space(12.0);
                            self.draw_color_controls(ui, false);

                            ui.add_space(12.0);
                            let mut changed = false;
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.cfg.max_brightness, 0.05..=1.0)
                                        .text("Brightness"),
                                )
                                .changed();
                            if self.cfg.normal_style != NormalStyle::Solid {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(&mut self.cfg.normal_speed, 0.15..=2.2)
                                            .text("Speed"),
                                    )
                                    .changed();
                            }
                            if changed {
                                self.mark_dirty();
                            }
                        } else {
                            // --- MUSIC MODE ---
                            Self::section_label(ui, "MUSIC STYLE");
                            ui.horizontal_wrapped(|ui| {
                                for &ms in MusicStyle::ALL {
                                    if Self::chip(ui, ms.label(), self.cfg.music_style == ms) {
                                        self.cfg.music_style = ms;
                                        self.mark_dirty();
                                    }
                                }
                            });
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(self.cfg.music_style.hint())
                                    .size(10.5)
                                    .italics()
                                    .color(MUTED),
                            );

                            ui.add_space(12.0);
                            self.draw_color_controls(ui, true);

                            ui.add_space(12.0);
                            let mut changed = false;
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.cfg.max_brightness, 0.10..=1.0)
                                        .text("Brightness"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.cfg.sensitivity, 0.4..=2.6)
                                        .text("Sensitivity"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.cfg.smoothness, 0.05..=0.95)
                                        .text("Smoothness"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.cfg.floor_glow, 0.0..=0.40)
                                        .text("Floor Glow"),
                                )
                                .changed();
                            if changed {
                                self.audio
                                    .update_params(self.cfg.sensitivity, self.cfg.smoothness);
                                self.mark_dirty();
                            }
                        }
                    });

                    if self.show_settings {
                        ui.add_space(10.0);
                        self.draw_settings_panel(ui, &active_audio);
                    }
                });
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.cfg.save();
        self.ble.stop();
        self.audio.stop();
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Music Sync for Govee H6178 (Unofficial)")
            .with_inner_size([560.0, 560.0])
            .with_min_inner_size([480.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Music Sync for Govee H6178 (Unofficial)",
        options,
        Box::new(|cc| Ok(Box::new(GoveeApp::new(cc)))),
    )
}
