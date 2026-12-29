//! Clean, silky-smooth two-mode lighting engine for Govee H6178:
//! - **Normal Mode**: Solid, Breathe, Color Flow, Aurora, Ember — completely independent of audio.
//! - **Music Mode**: Pulse, Rhythm, Drop, Sparkle, Wave — driven by our Mel + MilkDrop DSP
//!   with `dt`-independent exponential RGB/brightness smoothing and perceptual gamma (2.2) so
//!   animations feel fluid, hypnotic, and genuinely musical instead of choppy/flickery.

use crate::dsp::{AudioFrame, ExpFilter};
use serde::{Deserialize, Serialize};

/// Exact motherboard sync color from your fans & RAM (`#F028FA`).
pub const DEFAULT_SYNC_RGB: [u8; 3] = [240, 40, 250];
/// Vivid electric violet swatch (`#8C00FF`).
pub const VIOLET_RGB: [u8; 3] = [140, 0, 255];

/// Minimal, tasteful quick color swatches.
pub const QUICK_SWATCHES: &[(&str, [u8; 3])] = &[
    ("Mobo #F028FA", [240, 40, 250]),
    ("Violet #8C00FF", [140, 0, 255]),
    ("Cyan", [0, 212, 255]),
    ("Teal", [0, 225, 165]),
    ("Crimson", [255, 36, 66]),
    ("Orange", [255, 108, 0]),
    ("Gold", [255, 206, 0]),
    ("Hot Pink", [255, 46, 151]),
    ("Cool White", [255, 255, 255]),
    ("Warm White", [255, 206, 144]),
];

/// Curated color palettes.
#[derive(Debug, Clone)]
pub struct PresetPalette {
    pub id: &'static str,
    pub name: &'static str,
    pub colors: &'static [[u8; 3]],
}

pub const PRESET_PALETTES: &[PresetPalette] = &[
    PresetPalette {
        id: "mobo_glow",
        name: "Motherboard Glow",
        colors: &[
            [240, 40, 250],  // #F028FA
            [140, 0, 255],   // #8C00FF
            [255, 46, 151],  // Hot pink
            [0, 195, 255],   // Cyan accent
        ],
    },
    PresetPalette {
        id: "cyberpunk",
        name: "Cyberpunk",
        colors: &[
            [255, 0, 128],
            [0, 230, 255],
            [155, 0, 255],
            [255, 215, 0],
        ],
    },
    PresetPalette {
        id: "expedition_33",
        name: "Expedition 33",
        colors: &[
            [62, 34, 138],
            [220, 48, 22],
            [255, 198, 132],
            [150, 28, 42],
        ],
    },
    PresetPalette {
        id: "neon_sunset",
        name: "Neon Sunset",
        colors: &[
            [255, 58, 0],
            [255, 0, 118],
            [138, 0, 255],
            [255, 172, 0],
        ],
    },
    PresetPalette {
        id: "ocean_ice",
        name: "Ocean Ice",
        colors: &[
            [0, 90, 255],
            [0, 225, 255],
            [0, 240, 170],
            [95, 0, 255],
        ],
    },
    PresetPalette {
        id: "blood_moon",
        name: "Blood Moon",
        colors: &[
            [255, 18, 28],
            [150, 0, 35],
            [255, 76, 0],
            [90, 0, 120],
        ],
    },
];

/// Top-level app mode: completely separates ambient Normal lighting from Music Sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppMode {
    Normal,
    #[default]
    Music,
}

/// Normal Mode styles (ignores audio completely, even when music plays).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NormalStyle {
    #[default]
    Solid,
    Breathe,
    ColorFlow,
    Aurora,
    Ember,
}

impl NormalStyle {
    pub const ALL: &'static [NormalStyle] = &[
        NormalStyle::Solid,
        NormalStyle::Breathe,
        NormalStyle::ColorFlow,
        NormalStyle::Aurora,
        NormalStyle::Ember,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NormalStyle::Solid => "Solid",
            NormalStyle::Breathe => "Breathe",
            NormalStyle::ColorFlow => "Color Flow",
            NormalStyle::Aurora => "Aurora",
            NormalStyle::Ember => "Ember",
        }
    }
}

/// Music Mode styles (all smooth, perceptual-gamma, MilkDrop + Mel driven).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MusicStyle {
    /// Silky subwoofer beat pulse riding a subtle ambient floor.
    Pulse,
    /// Full musical energy ride (Govee Rhythm / LedFx inspired smooth swings).
    #[default]
    Rhythm,
    /// High-contrast deep dark valleys that bloom explosively on kicks & drops.
    Drop,
    /// Smooth bass bed with luminous snare/hi-hat shimmer flares.
    Sparkle,
    /// Hypnotic liquid wave modulated continuously by audio loudness & beats.
    Wave,
}

impl MusicStyle {
    pub const ALL: &'static [MusicStyle] = &[
        MusicStyle::Pulse,
        MusicStyle::Rhythm,
        MusicStyle::Drop,
        MusicStyle::Sparkle,
        MusicStyle::Wave,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MusicStyle::Pulse => "Pulse",
            MusicStyle::Rhythm => "Rhythm",
            MusicStyle::Drop => "Drop",
            MusicStyle::Sparkle => "Sparkle",
            MusicStyle::Wave => "Wave",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            MusicStyle::Pulse => "Deep trough with snappy kick slams & smooth fades",
            MusicStyle::Rhythm => "Punchy kicks & snares with smooth musical swings",
            MusicStyle::Drop => "Ducks dark before drops, then explodes bright on impact",
            MusicStyle::Sparkle => "Bass bed with crisp snare & hi-hat shimmer flares",
            MusicStyle::Wave => "Hypnotic fluid glow steered by song energy",
        }
    }
}

/// Color selection shared cleanly by Normal & Music modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    /// One static chosen color (e.g., `#F028FA` motherboard sync).
    Single,
    /// Smoothly blends through a chosen color palette.
    #[default]
    Palette,
    /// Continuous frequency-mapped gradient (bass→violet, mids→magenta, highs→cyan).
    Gradient,
    /// Organic dynamic color drift accelerated by song energy & beats.
    Dynamic,
}

impl ColorMode {
    pub const NORMAL_OPTIONS: &'static [ColorMode] = &[
        ColorMode::Single,
        ColorMode::Palette,
        ColorMode::Dynamic,
    ];

    pub const MUSIC_OPTIONS: &'static [ColorMode] = &[
        ColorMode::Single,
        ColorMode::Palette,
        ColorMode::Gradient,
        ColorMode::Dynamic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Single => "Single Color",
            ColorMode::Palette => "Palette",
            ColorMode::Gradient => "Gradient",
            ColorMode::Dynamic => "Dynamic",
        }
    }
}

/// Parameters for one rendered lighting frame.
pub struct RenderInput<'a> {
    pub app_mode: AppMode,
    pub normal_style: NormalStyle,
    pub music_style: MusicStyle,
    pub color_mode: ColorMode,
    pub base_rgb: [u8; 3],
    pub palette: &'a [[u8; 3]],
    /// Normal animation speed (`0.1..=2.0`).
    pub speed: f32,
    /// Music smoothness (`0.0` punchy .. `1.0` velvety).
    pub smoothness: f32,
    /// Minimum ambient glow floor during quiet moments (`0.0..=0.45`).
    pub floor_glow: f32,
    pub dt: f32,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn lerp_rgb_f(c1: [f32; 3], c2: [f32; 3], t: f32) -> [f32; 3] {
    let u = t.clamp(0.0, 1.0);
    [
        lerp(c1[0], c2[0], u),
        lerp(c1[1], c2[1], u),
        lerp(c1[2], c2[2], u),
    ]
}

fn rgb_f(c: [u8; 3]) -> [f32; 3] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]
}

fn to_u8(c: [f32; 3]) -> [u8; 3] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn hsv_f(h: f32, s: f32, v: f32) -> [f32; 3] {
    let hh = h.rem_euclid(1.0) * 6.0;
    let ss = s.clamp(0.0, 1.0);
    let vv = v.clamp(0.0, 1.0);
    let i = hh.floor() as i32;
    let f = hh - i as f32;
    let p = vv * (1.0 - ss);
    let q = vv * (1.0 - f * ss);
    let t = vv * (1.0 - (1.0 - f) * ss);
    match i % 6 {
        0 => [vv, t, p],
        1 => [q, vv, p],
        2 => [p, vv, t],
        3 => [p, q, vv],
        4 => [t, p, vv],
        _ => [vv, p, q],
    }
}

fn sample_palette_smooth(pal: &[[u8; 3]], pos: f32) -> [f32; 3] {
    if pal.is_empty() {
        return rgb_f(DEFAULT_SYNC_RGB);
    }
    if pal.len() == 1 {
        return rgb_f(pal[0]);
    }
    let wrapped = pos.rem_euclid(pal.len() as f32);
    let i0 = wrapped.floor() as usize % pal.len();
    let i1 = (i0 + 1) % pal.len();
    // Cosine easing makes palette blends feel liquid-smooth instead of linear ramps
    let frac = wrapped.fract();
    let eased = 0.5 - 0.5 * (frac * std::f32::consts::PI).cos();
    lerp_rgb_f(rgb_f(pal[i0]), rgb_f(pal[i1]), eased)
}

/// Stateful smooth renderer using `dt`-independent exponential RGB & level filters.
pub struct LightingEngine {
    phase: f32,
    palette_pos: f32,
    palette_target: f32,
    hue_pos: f32,
    out_rgb: [ExpFilter; 3],
    out_level: ExpFilter,
    flare: ExpFilter,
}

impl Default for LightingEngine {
    fn default() -> Self {
        Self {
            phase: 0.0,
            palette_pos: 0.0,
            palette_target: 0.0,
            hue_pos: 0.82,
            out_rgb: [
                ExpFilter::new(240.0 / 255.0, 0.035, 0.14),
                ExpFilter::new(40.0 / 255.0, 0.035, 0.14),
                ExpFilter::new(250.0 / 255.0, 0.035, 0.14),
            ],
            out_level: ExpFilter::new(0.5, 0.015, 0.24),
            flare: ExpFilter::new(0.0, 0.012, 0.16),
        }
    }
}

impl LightingEngine {
    fn smooth_color_and_level(
        &mut self,
        target_col: [f32; 3],
        target_lvl: f32,
        dt: f32,
        smoothness: f32,
        is_music: bool,
        snap_hit: bool,
        pre_drop_dip: f32,
    ) -> [u8; 3] {
        // Color glides smoothly without dragging half a beat behind on BLE
        let col_tau = if is_music {
            if snap_hit {
                0.008 + smoothness * 0.025
            } else {
                0.018 + smoothness * 0.065
            }
        } else {
            0.12
        };
        // Asymmetric envelope: instant snap UP on kicks/drops, silky velvety glide DOWN!
        let lvl_rise = if is_music {
            if snap_hit {
                0.002 + smoothness * 0.006
            } else {
                0.006 + smoothness * 0.020
            }
        } else {
            0.08
        };
        let lvl_decay = if is_music {
            let base_decay = 0.070 + smoothness * 0.19;
            // Duck swiftly into darkness during pre-drop cuts / breakdowns
            lerp(base_decay, 0.042, pre_drop_dip.clamp(0.0, 1.0))
        } else {
            0.18
        };

        for i in 0..3 {
            self.out_rgb[i].rise_tau = col_tau;
            self.out_rgb[i].decay_tau = col_tau;
            self.out_rgb[i].update(target_col[i].clamp(0.0, 1.0), dt);
        }
        self.out_level.rise_tau = lvl_rise;
        self.out_level.decay_tau = lvl_decay;
        let lvl = self.out_level.update(target_lvl.clamp(0.0, 1.0), dt);

        // Perceptual gamma (2.15) keeps dark valleys rich & peaks explosively bright
        let perceived = if is_music {
            if lvl < 0.018 { 0.0 } else { lvl.powf(2.15) }
        } else {
            lvl
        };
        to_u8([
            self.out_rgb[0].value * perceived,
            self.out_rgb[1].value * perceived,
            self.out_rgb[2].value * perceived,
        ])
    }

    pub fn render(&mut self, audio: AudioFrame, inp: &RenderInput<'_>) -> [u8; 3] {
        let dt = inp.dt.clamp(0.001, 0.20);
        self.phase += dt;

        match inp.app_mode {
            AppMode::Normal => self.render_normal(inp, dt),
            AppMode::Music => self.render_music(audio, inp, dt),
        }
    }

    fn render_normal(&mut self, inp: &RenderInput<'_>, dt: f32) -> [u8; 3] {
        let spd = inp.speed.clamp(0.1, 2.5);
        let pal = if inp.palette.is_empty() {
            &[inp.base_rgb][..]
        } else {
            inp.palette
        };

        let normal_col = |hue_pos: &mut f32, pal_pos: &mut f32| -> [f32; 3] {
            match inp.color_mode {
                ColorMode::Single => rgb_f(inp.base_rgb),
                ColorMode::Palette => {
                    *pal_pos = (*pal_pos + dt * spd * 0.22) % (pal.len().max(1) as f32);
                    sample_palette_smooth(pal, *pal_pos)
                }
                ColorMode::Gradient | ColorMode::Dynamic => {
                    *hue_pos = (*hue_pos + dt * spd * 0.045) % 1.0;
                    hsv_f(*hue_pos, 0.92, 1.0)
                }
            }
        };

        match inp.normal_style {
            NormalStyle::Solid => {
                // Solid ignores animation speed and snaps cleanly to exact chosen color
                let col = match inp.color_mode {
                    ColorMode::Single => rgb_f(inp.base_rgb),
                    ColorMode::Palette => rgb_f(pal[0]),
                    ColorMode::Gradient | ColorMode::Dynamic => hsv_f(self.hue_pos, 0.92, 1.0),
                };
                self.smooth_color_and_level(col, 1.0, dt, 0.3, false, false, 0.0)
            }

            NormalStyle::Breathe => {
                let col = normal_col(&mut self.hue_pos, &mut self.palette_pos);
                // Natural lung-like cosine breathing curve (lingers softly near top & bottom)
                let wave = 0.5 + 0.5 * (self.phase * spd * 0.85).sin();
                let lvl = 0.16 + 0.84 * (wave * wave * (3.0 - 2.0 * wave));
                self.smooth_color_and_level(col, lvl, dt, 0.6, false, false, 0.0)
            }

            NormalStyle::ColorFlow => {
                let col = match inp.color_mode {
                    ColorMode::Single => {
                        // Gentle hue shimmer around the chosen single color
                        self.hue_pos = (self.hue_pos + dt * spd * 0.05) % 1.0;
                        let drift = 0.5 + 0.5 * (self.phase * spd * 0.7).sin();
                        lerp_rgb_f(rgb_f(inp.base_rgb), rgb_f(VIOLET_RGB), drift * 0.65)
                    }
                    ColorMode::Palette => {
                        self.palette_pos =
                            (self.palette_pos + dt * spd * 0.35) % (pal.len().max(1) as f32);
                        sample_palette_smooth(pal, self.palette_pos)
                    }
                    ColorMode::Gradient | ColorMode::Dynamic => {
                        self.hue_pos = (self.hue_pos + dt * spd * 0.085) % 1.0;
                        hsv_f(self.hue_pos, 0.95, 1.0)
                    }
                };
                self.smooth_color_and_level(col, 1.0, dt, 0.6, false, false, 0.0)
            }

            NormalStyle::Aurora => {
                // Organic 3-harmonic wave drifting between violet, magenta & cyan-teal
                let t = self.phase * spd * 0.32;
                let w1 = 0.5 + 0.5 * t.sin();
                let w2 = 0.5 + 0.5 * (t * 1.618 + 1.1).sin();
                let col = match inp.color_mode {
                    ColorMode::Palette => {
                        let pos = w1 * (pal.len().max(1) as f32);
                        sample_palette_smooth(pal, pos)
                    }
                    _ => {
                        let hue = 0.52 + 0.36 * (0.65 * w1 + 0.35 * w2);
                        hsv_f(hue, 0.88, 1.0)
                    }
                };
                let lvl = 0.45 + 0.55 * (0.55 * w2 + 0.45 * w1);
                self.smooth_color_and_level(col, lvl, dt, 0.7, false, false, 0.0)
            }

            NormalStyle::Ember => {
                // Warm cozy fireplace / Expedition 33 ambient glow
                let t = self.phase * spd * 1.4;
                let flick = (t.sin() * 0.45 + (t * 2.37).sin() * 0.35 + (t * 4.13).cos() * 0.20)
                    * 0.5
                    + 0.5;
                let base = if inp.color_mode == ColorMode::Single {
                    rgb_f(inp.base_rgb)
                } else {
                    lerp_rgb_f([0.85, 0.14, 0.04], [1.0, 0.55, 0.16], flick)
                };
                let lvl = 0.38 + 0.62 * flick.powf(1.2);
                self.smooth_color_and_level(base, lvl, dt, 0.5, false, false, 0.0)
            }
        }
    }

    fn render_music(&mut self, audio: AudioFrame, inp: &RenderInput<'_>, dt: f32) -> [u8; 3] {
        let floor = inp.floor_glow.clamp(0.0, 0.45);
        let sm = inp.smoothness.clamp(0.0, 1.0);
        let dip = audio.pre_drop_dip.clamp(0.0, 1.0);
        let pal = if inp.palette.is_empty() {
            &[inp.base_rgb][..]
        } else {
            inp.palette
        };

        // Crisp luminous flare on drops, big kicks (Drop mode), and snares (Sparkle/Rhythm)
        self.flare.rise_tau = 0.003;
        self.flare.decay_tau = 0.075 + sm * 0.14;
        let flare_target = if audio.is_drop {
            1.0
        } else if audio.is_kick && inp.music_style == MusicStyle::Drop {
            0.52
        } else if audio.is_snare && inp.music_style == MusicStyle::Sparkle {
            0.78
        } else if audio.is_snare && inp.music_style == MusicStyle::Rhythm {
            0.30
        } else if audio.drop_env > 0.25 {
            audio.drop_env * 0.85
        } else {
            0.0
        };
        let flare = self.flare.update(flare_target, dt);

        // Choose responsive target color based on ColorMode
        let mut col = match inp.color_mode {
            ColorMode::Single => rgb_f(inp.base_rgb),

            ColorMode::Palette => {
                // Snappily advance to next palette color on kicks & drops without losing glide
                if audio.is_drop {
                    self.palette_target += 2.0;
                } else if audio.is_kick {
                    self.palette_target += 1.0;
                }
                let glide = (1.0 - (-dt / (0.055 + sm * 0.14)).exp()).clamp(0.0, 1.0);
                self.palette_pos += glide * (self.palette_target - self.palette_pos);
                sample_palette_smooth(pal, self.palette_pos)
            }

            ColorMode::Gradient => {
                // Continuous frequency-balance gradient: deep violet (bass) -> magenta (mid) -> cyan (high)
                let total = (audio.bass + audio.mid + audio.high).max(0.05);
                let low_w = audio.bass / total;
                let high_w = audio.high / total;
                let warm = lerp_rgb_f(
                    rgb_f(VIOLET_RGB),
                    rgb_f(DEFAULT_SYNC_RGB),
                    (audio.mid / total * 1.45).clamp(0.0, 1.0),
                );
                lerp_rgb_f(warm, [0.0, 0.88, 1.0], (high_w * 2.0 - low_w * 0.25).clamp(0.0, 1.0))
            }

            ColorMode::Dynamic => {
                // Organic hue drift propelled forward cleanly on every kick & drop
                let drift_speed = if audio.is_silent {
                    0.025
                } else {
                    0.04 + 0.18 * audio.volume + 0.45 * audio.beat_env
                };
                if audio.is_drop {
                    self.hue_pos = (self.hue_pos + 0.18) % 1.0;
                } else if audio.is_kick {
                    self.hue_pos = (self.hue_pos + 0.045) % 1.0;
                }
                self.hue_pos = (self.hue_pos + drift_speed * dt) % 1.0;
                hsv_f(self.hue_pos, 0.96 - flare * 0.45, 1.0)
            }
        };

        // Blazing luminous white-bloom punch on drops, snares & big hits
        if flare > 0.04 {
            col = lerp_rgb_f(col, [1.0, 1.0, 1.0], (flare * 0.72).clamp(0.0, 0.82));
        }

        // Silence settles gently into a soft breathing ambient glow — EXCEPT during a
        // dramatic pre-drop silence cut inside a song, where we duck dark for anticipation!
        if audio.is_silent {
            if dip > 0.18 {
                let dark = floor * (1.0 - dip).powf(1.5);
                return self.smooth_color_and_level(col, dark, dt, sm * 0.5, true, false, dip);
            }
            let breath = 0.5 + 0.5 * (self.phase * 0.9).sin();
            let idle = (floor + 0.09 * breath).clamp(0.0, 0.38);
            return self.smooth_color_and_level(col, idle, dt, 0.75, false, false, 0.0);
        }

        let snap_hit = audio.is_kick || audio.is_drop
            || (audio.is_snare && matches!(inp.music_style, MusicStyle::Sparkle | MusicStyle::Rhythm));

        // High-contrast dynamic range curves with generous headroom so kicks & drops POP!
        let (energy, dip_depth) = match inp.music_style {
            MusicStyle::Pulse => {
                // Deep calm trough -> crisp subwoofer kick slam -> silky smooth decay
                let kick_punch = if audio.is_kick || audio.is_drop {
                    1.0
                } else {
                    audio.beat_env
                };
                let raw = 0.16 * audio.bass + 0.94 * kick_punch + 0.25 * audio.drop_env;
                (raw.clamp(0.0, 1.0), 0.88)
            }
            MusicStyle::Rhythm => {
                // Dynamic musical groove with real dark headroom so kicks & snares stand out!
                let bed = 0.20 * audio.bass + 0.16 * audio.mid + 0.10 * audio.high;
                let kick = if audio.is_kick {
                    0.82_f32.max(audio.beat_env)
                } else {
                    audio.beat_env * 0.72
                };
                let snare = if audio.is_snare {
                    0.46_f32.max(audio.snare_env * 0.42)
                } else {
                    audio.snare_env * 0.32
                };
                let macro_boost = (0.76 + 0.26 * audio.energy_ratio).clamp(0.60, 1.18);
                let raw = (bed + kick + snare + 0.38 * audio.drop_env) * macro_boost;
                (raw.clamp(0.0, 1.0), 0.86)
            }
            MusicStyle::Drop => {
                // Maximum cinema: ducks genuinely dark in breakdowns/pre-drops -> explodes to 100%!
                if audio.is_drop {
                    (1.0, 1.0)
                } else {
                    let punch = if audio.is_kick {
                        0.96_f32.max(audio.beat_env)
                    } else {
                        audio.beat_env.powf(1.25)
                    };
                    let valley = if audio.beat_env < 0.20 && !audio.is_kick {
                        audio.bass * 0.16
                    } else {
                        audio.bass * 0.28
                    };
                    let raw = punch.max(valley) + 0.45 * audio.drop_env;
                    (raw.clamp(0.0, 1.0), 1.0)
                }
            }
            MusicStyle::Sparkle => {
                // Controlled bass bed + crisp bright snare/clap/hi-hat fireworks
                let bed = 0.28 * audio.bass + 0.14 * audio.mid;
                let pop = if audio.is_snare {
                    0.98_f32.max(audio.snare_env)
                } else {
                    0.92 * audio.snare_env + 0.34 * audio.high
                };
                let raw = bed.max(pop) + 0.30 * audio.drop_env;
                (raw.clamp(0.0, 1.0), 0.72)
            }
            MusicStyle::Wave => {
                // Fluid song-energy wave with clear beat swells & breakdown dips
                let wave = 0.5 + 0.5 * (self.phase * (1.3 + 2.8 * audio.volume)).sin();
                let raw = 0.28 * audio.volume
                    + 0.58 * audio.beat_env
                    + 0.18 * wave * audio.energy_ratio
                    + 0.32 * audio.drop_env;
                (raw.clamp(0.0, 1.0), 0.68)
            }
        };

        // Pre-drop tension duck: smoothly pulls both bed & floor toward darkness before the slam!
        let eff_floor = floor * (1.0 - dip * dip_depth).clamp(0.0, 1.0);
        let eff_energy = if audio.is_drop {
            1.0
        } else {
            energy * (1.0 - dip * dip_depth * 0.85).clamp(0.0, 1.0)
        };
        let target_lvl = eff_floor + (1.0 - eff_floor) * eff_energy;

        self.smooth_color_and_level(col, target_lvl, dt, sm, true, snap_hit, dip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music_input<'a>(style: MusicStyle, color: ColorMode, pal: &'a [[u8; 3]]) -> RenderInput<'a> {
        RenderInput {
            app_mode: AppMode::Music,
            normal_style: NormalStyle::Solid,
            music_style: style,
            color_mode: color,
            base_rgb: DEFAULT_SYNC_RGB,
            palette: pal,
            speed: 1.0,
            smoothness: 0.4,
            floor_glow: 0.05,
            dt: 0.045,
        }
    }

    #[test]
    fn normal_mode_ignores_music_completely() {
        let mut e1 = LightingEngine::default();
        let mut e2 = LightingEngine::default();
        let pal = PRESET_PALETTES[0].colors;
        let inp = RenderInput {
            app_mode: AppMode::Normal,
            normal_style: NormalStyle::Solid,
            music_style: MusicStyle::Drop,
            color_mode: ColorMode::Single,
            base_rgb: DEFAULT_SYNC_RGB,
            palette: pal,
            speed: 1.0,
            smoothness: 0.4,
            floor_glow: 0.05,
            dt: 0.05,
        };
        let quiet = AudioFrame::default();
        let loud = AudioFrame {
            bass: 1.0,
            beat_env: 1.0,
            volume: 1.0,
            is_kick: true,
            is_drop: true,
            is_silent: false,
            ..Default::default()
        };
        for _ in 0..20 {
            let c1 = e1.render(quiet, &inp);
            let c2 = e2.render(loud, &inp);
            assert_eq!(c1, c2, "Normal mode must ignore audio completely");
        }
        assert_eq!(e1.render(quiet, &inp), DEFAULT_SYNC_RGB);
    }

    #[test]
    fn music_mode_pulse_glides_smoothly_without_hard_jumps() {
        let mut eng = LightingEngine::default();
        let pal = PRESET_PALETTES[0].colors;
        let inp = music_input(MusicStyle::Pulse, ColorMode::Single, pal);
        let kick = AudioFrame {
            bass: 0.9,
            beat_env: 1.0,
            volume: 0.9,
            is_kick: true,
            is_silent: false,
            ..Default::default()
        };
        let quiet_beat = AudioFrame {
            bass: 0.25,
            beat_env: 0.15,
            volume: 0.25,
            is_silent: false,
            ..Default::default()
        };
        let peak = eng.render(kick, &inp);
        let step1 = eng.render(quiet_beat, &inp);
        let step2 = eng.render(quiet_beat, &inp);
        let lum = |c: [u8; 3]| c[0] as i32 + c[1] as i32 + c[2] as i32;
        assert!(lum(peak) > lum(step1), "should decay after kick");
        assert!(lum(step1) > lum(step2), "should continue decaying smoothly");
        assert!(lum(step1) > 80, "first decay frame should stay smoothly lit, not black cut");
    }

    #[test]
    fn normal_animations_move_over_time() {
        let mut eng = LightingEngine::default();
        let pal = PRESET_PALETTES[1].colors;
        let quiet = AudioFrame::default();
        for style in [NormalStyle::Breathe, NormalStyle::ColorFlow, NormalStyle::Aurora, NormalStyle::Ember] {
            let inp = RenderInput {
                app_mode: AppMode::Normal,
                normal_style: style,
                music_style: MusicStyle::Rhythm,
                color_mode: ColorMode::Palette,
                base_rgb: DEFAULT_SYNC_RGB,
                palette: pal,
                speed: 1.5,
                smoothness: 0.5,
                floor_glow: 0.05,
                dt: 0.1,
            };
            let first = eng.render(quiet, &inp);
            let mut changed = false;
            for _ in 0..25 {
                if eng.render(quiet, &inp) != first {
                    changed = true;
                    break;
                }
            }
            assert!(changed, "normal style {style:?} should animate smoothly");
        }
    }

    #[test]
    fn all_music_color_modes_work_and_differ() {
        let pal = PRESET_PALETTES[1].colors;
        let hit = AudioFrame {
            bass: 0.9,
            mid: 0.4,
            high: 0.8,
            volume: 0.85,
            beat_env: 0.9,
            snare_env: 0.7,
            is_kick: true,
            is_silent: false,
            ..Default::default()
        };
        let mut colors = Vec::new();
        for cm in ColorMode::MUSIC_OPTIONS {
            let mut eng = LightingEngine::default();
            let inp = music_input(MusicStyle::Rhythm, *cm, pal);
            let mut c = [0u8; 3];
            for _ in 0..10 {
                c = eng.render(hit, &inp);
            }
            colors.push(c);
            assert!(c[0] > 0 || c[1] > 0 || c[2] > 0);
        }
        assert!(colors.windows(2).any(|w| w[0] != w[1]));
    }

    #[test]
    fn drop_mode_ducks_dark_before_drop_and_explodes_on_slam() {
        let mut eng = LightingEngine::default();
        let pal = PRESET_PALETTES[0].colors;
        let inp = RenderInput {
            app_mode: AppMode::Music,
            normal_style: NormalStyle::Solid,
            music_style: MusicStyle::Drop,
            color_mode: ColorMode::Single,
            base_rgb: DEFAULT_SYNC_RGB,
            palette: pal,
            speed: 1.0,
            smoothness: 0.3,
            floor_glow: 0.12,
            dt: 0.036,
        };
        let lum = |c: [u8; 3]| c[0] as u32 + c[1] as u32 + c[2] as u32;

        let pre_drop = AudioFrame {
            bass: 0.08,
            mid: 0.15,
            high: 0.25,
            volume: 0.12,
            pre_drop_dip: 0.98,
            is_silent: false,
            ..Default::default()
        };
        let mut dark = [255u8; 3];
        for _ in 0..14 {
            dark = eng.render(pre_drop, &inp);
        }
        assert!(
            lum(dark) < 25,
            "expected Drop mode to duck genuinely dark before drop even with floor_glow=0.12, got {dark:?}"
        );

        let slam = AudioFrame {
            bass: 1.0,
            mid: 0.85,
            high: 0.9,
            volume: 0.95,
            beat_env: 1.0,
            drop_env: 1.0,
            pre_drop_dip: 0.0,
            is_kick: true,
            is_drop: true,
            is_silent: false,
            ..Default::default()
        };
        let boom = eng.render(slam, &inp);
        assert!(
            lum(boom) > 550,
            "expected single-frame explosive slam bloom on drop, got {boom:?}"
        );
    }

    #[test]
    fn rhythm_mode_keeps_dynamic_headroom_and_snappy_attack() {
        let mut eng = LightingEngine::default();
        let pal = PRESET_PALETTES[0].colors;
        let inp = RenderInput {
            app_mode: AppMode::Music,
            normal_style: NormalStyle::Solid,
            music_style: MusicStyle::Rhythm,
            color_mode: ColorMode::Single,
            base_rgb: DEFAULT_SYNC_RGB,
            palette: pal,
            speed: 1.0,
            smoothness: 0.3,
            floor_glow: 0.03,
            dt: 0.036,
        };
        let lum = |c: [u8; 3]| c[0] as u32 + c[1] as u32 + c[2] as u32;

        // Steady moderate groove (no kick) must NOT saturate near full white/max
        let groove = AudioFrame {
            bass: 0.45,
            mid: 0.40,
            high: 0.35,
            volume: 0.42,
            beat_env: 0.08,
            energy_ratio: 1.0,
            is_silent: false,
            ..Default::default()
        };
        let mut bed_c = [0u8; 3];
        for _ in 0..16 {
            bed_c = eng.render(groove, &inp);
        }

        // Kick hits -> single frame must punch dramatically above the groove bed!
        let kick = AudioFrame {
            bass: 0.90,
            mid: 0.55,
            high: 0.45,
            volume: 0.72,
            beat_env: 0.96,
            energy_ratio: 1.15,
            is_kick: true,
            is_silent: false,
            ..Default::default()
        };
        let hit_c = eng.render(kick, &inp);
        assert!(
            lum(bed_c) < 200,
            "groove bed should leave strong headroom, got {bed_c:?} (lum={})",
            lum(bed_c)
        );
        assert!(
            lum(hit_c) > lum(bed_c) + 250,
            "kick must punch far above groove bed immediately: bed={bed_c:?}, hit={hit_c:?}"
        );
    }
}
