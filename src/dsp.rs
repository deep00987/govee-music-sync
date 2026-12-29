//! Music-reactive audio DSP combining the best open-source LED algorithms:
//! - **Triangular Mel Filterbank** (16 perceptual bands, inspired by Scott Lawson's
//!   `audio-reactive-led-strip` and `LedFx`)
//! - **MilkDrop v2.25c `DoCustomSoundAnalysis()` self-normalizing relative bands**
//!   (`bass_rel`, `mid_rel`, `treb_rel` vs `*_att`, as ported in FastLED's `VibeDetector`)
//! - **FPS-independent `dt`-calibrated exponential smoothing (`ExpFilter`)** so animations
//!   feel equally velvety smooth at any sample rate or update rate.

use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::Arc;

/// Number of perceptual mel-scaled bands exposed for lighting & visualizer.
pub const MEL_BANDS: usize = 16;

/// Convert frequency (Hz) to the perceptual Mel scale.
#[inline]
fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

/// Convert Mel value back to frequency (Hz).
#[inline]
fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10.0f32.powf(mel / 2595.0) - 1.0)
}

/// `dt`-independent exponential smoothing factor (`alpha = 1 - exp(-dt / tau)`).
#[inline]
fn exp_alpha(dt: f32, tau: f32) -> f32 {
    if tau <= 1.0e-5 {
        return 1.0;
    }
    (1.0 - (-dt.max(0.0) / tau).exp()).clamp(0.0, 1.0)
}

/// Asymmetric `dt`-independent exponential filter (`ExpFilter`).
#[derive(Debug, Clone, Copy)]
pub struct ExpFilter {
    pub value: f32,
    pub rise_tau: f32,
    pub decay_tau: f32,
}

impl ExpFilter {
    pub fn new(initial: f32, rise_tau: f32, decay_tau: f32) -> Self {
        Self {
            value: initial,
            rise_tau,
            decay_tau,
        }
    }

    pub fn update(&mut self, target: f32, dt: f32) -> f32 {
        let tau = if target > self.value {
            self.rise_tau
        } else {
            self.decay_tau
        };
        let a = exp_alpha(dt, tau);
        self.value += a * (target - self.value);
        self.value
    }

    pub fn reset(&mut self, val: f32) {
        self.value = val;
    }
}

/// Precomputed sparse triangular Mel filterbank weights.
struct MelFilterbank {
    sample_rate: u32,
    fft_size: usize,
    filters: Vec<Vec<(usize, f32)>>,
}

impl MelFilterbank {
    fn build(sample_rate: u32, fft_size: usize, num_bands: usize) -> Self {
        let half = fft_size / 2;
        let f_min = 40.0f32;
        let f_max = 12_000.0f32.min(sample_rate as f32 * 0.45);
        let mel_min = hz_to_mel(f_min);
        let mel_max = hz_to_mel(f_max);
        let bin_hz = sample_rate as f32 / fft_size as f32;

        // num_bands + 2 evenly spaced mel anchor points
        let points: Vec<f32> = (0..=num_bands + 1)
            .map(|i| {
                let t = i as f32 / (num_bands + 1) as f32;
                mel_to_hz(mel_min + t * (mel_max - mel_min))
            })
            .collect();

        let mut filters = Vec::with_capacity(num_bands);
        for b in 0..num_bands {
            let f_left = points[b];
            let f_center = points[b + 1];
            let f_right = points[b + 2];
            let mut weights = Vec::new();
            let mut sum = 0.0f32;

            let k_start = (f_left / bin_hz).floor().max(1.0) as usize;
            let k_end = ((f_right / bin_hz).ceil() as usize).min(half);
            for k in k_start..k_end {
                let freq = k as f32 * bin_hz;
                let w = if freq < f_center {
                    (freq - f_left) / (f_center - f_left).max(1.0e-3)
                } else {
                    (f_right - freq) / (f_right - f_center).max(1.0e-3)
                };
                if w > 0.0 {
                    weights.push((k, w));
                    sum += w;
                }
            }

            // Ensure narrow low-frequency mel bands still capture their nearest FFT bin
            if weights.is_empty() {
                let k_near = (f_center / bin_hz).round().clamp(1.0, (half - 1) as f32) as usize;
                weights.push((k_near, 1.0));
                sum = 1.0;
            }
            for (_, w) in &mut weights {
                *w /= sum;
            }
            filters.push(weights);
        }

        Self {
            sample_rate,
            fft_size,
            filters,
        }
    }

    fn apply(&self, mags: &[f32], out: &mut [f32; MEL_BANDS]) {
        for (i, filt) in self.filters.iter().enumerate() {
            let mut acc = 0.0f32;
            for &(k, w) in filt {
                if let Some(&m) = mags.get(k) {
                    acc += m * w;
                }
            }
            // Gentle perceptual high-frequency tilt so treble feels as alive as bass
            let tilt = 1.0 + (i as f32 / (MEL_BANDS - 1) as f32) * 2.1;
            out[i] = acc * tilt;
        }
    }
}

/// Clean, smooth audio features exported to the lighting engine & minimalist GUI.
#[derive(Debug, Clone, Copy)]
pub struct AudioFrame {
    /// Smoothed perceptual bass (0..1).
    pub bass: f32,
    /// Smoothed perceptual mids (0..1).
    pub mid: f32,
    /// Smoothed perceptual highs (0..1).
    pub high: f32,
    /// Overall smoothed loudness (0..1).
    pub volume: f32,
    /// MilkDrop immediate relative bass (hovers around 1.0; spikes >1.2 on beats).
    pub bass_rel: f32,
    /// Smoothly decaying beat pulse envelope (0..1) driven by excess `bass - bass_att`.
    pub beat_env: f32,
    /// Smoothly decaying snare/clap sparkle envelope (0..1).
    pub snare_env: f32,
    /// Smoothly decaying explosive drop surge (0..1).
    pub drop_env: f32,
    /// Tension dip factor (0..1): ramps up during pre-drop bass cuts / breakdowns so lights can duck dark right before the slam.
    pub pre_drop_dip: f32,
    /// Short-term vs long-term energy ratio (~0.4 quiet verse, ~1.0 groove, >1.3 drop).
    pub energy_ratio: f32,
    /// Single-frame trigger for a detected kick beat.
    pub is_kick: bool,
    /// Single-frame trigger for a detected snare/clap hit.
    pub is_snare: bool,
    /// Single-frame trigger for a verse/breakdown -> drop surge.
    pub is_drop: bool,
    /// 16-band smoothed mel spectrum (0..1) for the visualizer.
    pub spectrum: [f32; MEL_BANDS],
    /// True during silence.
    pub is_silent: bool,
}

impl Default for AudioFrame {
    fn default() -> Self {
        Self {
            bass: 0.0,
            mid: 0.0,
            high: 0.0,
            volume: 0.0,
            bass_rel: 0.0,
            beat_env: 0.0,
            snare_env: 0.0,
            drop_env: 0.0,
            pre_drop_dip: 0.0,
            energy_ratio: 1.0,
            is_kick: false,
            is_snare: false,
            is_drop: false,
            spectrum: [0.0; MEL_BANDS],
            is_silent: true,
        }
    }
}

/// Real-time Mel + MilkDrop audio analyzer.
pub struct AudioAnalyzer {
    sample_rate: u32,
    sensitivity: f32,
    smoothness: f32, // 0.0 = punchy/snappy, 1.0 = velvety smooth

    // MilkDrop long-term self-normalizing averages (tau ~ 2.6 s)
    bass_avg: f32,
    mid_avg: f32,
    treb_avg: f32,

    // MilkDrop smoothed relative ("attenuated") levels
    bass_att: f32,
    mid_att: f32,
    treb_att: f32,

    // Smooth perceptual output envelopes (0..1)
    bass_out: ExpFilter,
    mid_out: ExpFilter,
    high_out: ExpFilter,
    beat_out: ExpFilter,
    snare_out: ExpFilter,
    drop_out: ExpFilter,
    pre_drop_out: ExpFilter,
    mel_out: [ExpFilter; MEL_BANDS],
    mel_gain: f32,

    // Macro drop tracking & cooldowns
    short_energy: f32,
    long_energy: f32,
    recent_bass_peak: f32,
    in_breakdown: bool,
    last_kick_s: f64,
    last_snare_s: f64,
    last_drop_s: f64,
    last_ts: Option<f64>,
    flux_hist: VecDeque<f32>,
    hi_flux_hist: VecDeque<f32>,
    prev_mags: Vec<f32>,

    // FFT buffers
    fft_size: usize,
    fft: Option<Arc<dyn Fft<f32>>>,
    window: Vec<f32>,
    scratch: Vec<Complex32>,
    buffer: Vec<Complex32>,
    mags: Vec<f32>,
    mel_fb: Option<MelFilterbank>,
}

impl AudioAnalyzer {
    pub fn new(sample_rate: u32, sensitivity: f32, smoothness: f32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000),
            sensitivity: sensitivity.clamp(0.3, 3.0),
            smoothness: smoothness.clamp(0.0, 1.0),
            bass_avg: 0.0,
            mid_avg: 0.0,
            treb_avg: 0.0,
            bass_att: 1.0,
            mid_att: 1.0,
            treb_att: 1.0,
            bass_out: ExpFilter::new(0.0, 0.008, 0.14),
            mid_out: ExpFilter::new(0.0, 0.012, 0.16),
            high_out: ExpFilter::new(0.0, 0.008, 0.12),
            beat_out: ExpFilter::new(0.0, 0.005, 0.14),
            snare_out: ExpFilter::new(0.0, 0.005, 0.10),
            drop_out: ExpFilter::new(0.0, 0.004, 0.34),
            pre_drop_out: ExpFilter::new(0.0, 0.09, 0.03),
            mel_out: [ExpFilter::new(0.0, 0.012, 0.16); MEL_BANDS],
            mel_gain: 0.01,
            short_energy: 0.0,
            long_energy: 0.0,
            recent_bass_peak: 0.0,
            in_breakdown: false,
            last_kick_s: -10.0,
            last_snare_s: -10.0,
            last_drop_s: -10.0,
            last_ts: None,
            flux_hist: VecDeque::with_capacity(48),
            hi_flux_hist: VecDeque::with_capacity(48),
            prev_mags: Vec::new(),
            fft_size: 0,
            fft: None,
            window: Vec::new(),
            scratch: Vec::new(),
            buffer: Vec::new(),
            mags: Vec::new(),
            mel_fb: None,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8_000);
        if sr != self.sample_rate {
            self.sample_rate = sr;
            self.mel_fb = None;
        }
    }

    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.sensitivity = sensitivity.clamp(0.3, 3.0);
    }

    pub fn set_smoothness(&mut self, smoothness: f32) {
        self.smoothness = smoothness.clamp(0.0, 1.0);
    }

    pub fn reset(&mut self) {
        self.bass_avg = 0.0;
        self.mid_avg = 0.0;
        self.treb_avg = 0.0;
        self.bass_att = 1.0;
        self.mid_att = 1.0;
        self.treb_att = 1.0;
        self.bass_out.reset(0.0);
        self.mid_out.reset(0.0);
        self.high_out.reset(0.0);
        self.beat_out.reset(0.0);
        self.snare_out.reset(0.0);
        self.drop_out.reset(0.0);
        self.pre_drop_out.reset(0.0);
        for f in &mut self.mel_out {
            f.reset(0.0);
        }
        self.mel_gain = 0.01;
        self.short_energy = 0.0;
        self.long_energy = 0.0;
        self.recent_bass_peak = 0.0;
        self.in_breakdown = false;
        self.last_kick_s = -10.0;
        self.last_snare_s = -10.0;
        self.last_drop_s = -10.0;
        self.last_ts = None;
        self.flux_hist.clear();
        self.hi_flux_hist.clear();
        self.prev_mags.fill(0.0);
    }

    fn ensure_resources(&mut self, n: usize) {
        if self.fft_size != n {
            self.fft_size = n;
            let mut planner = FftPlanner::<f32>::new();
            let fft = planner.plan_fft_forward(n);
            let scratch_len = fft.get_inplace_scratch_len();
            self.fft = Some(fft);
            self.scratch = vec![Complex32::new(0.0, 0.0); scratch_len];
            self.buffer = vec![Complex32::new(0.0, 0.0); n];
            self.mags = vec![0.0; n / 2];
            self.prev_mags = vec![0.0; n / 2];
            self.window = (0..n)
                .map(|i| {
                    let x = (2.0 * PI * i as f32) / (n.saturating_sub(1).max(1) as f32);
                    0.5 * (1.0 - x.cos())
                })
                .collect();
            self.mel_fb = None;
        }
        if self.mel_fb.is_none()
            || self
                .mel_fb
                .as_ref()
                .is_some_and(|fb| fb.sample_rate != self.sample_rate || fb.fft_size != n)
        {
            self.mel_fb = Some(MelFilterbank::build(self.sample_rate, n, MEL_BANDS));
        }
    }

    fn apply_smoothness_taus(&mut self) {
        // Crisp DSP envelopes: fast snap attack so hits land ON the beat, smooth musical decay
        // calibrated to `smoothness` without double-smoothing lag.
        let s = self.smoothness;
        self.bass_out.rise_tau = 0.004 + s * 0.014;
        self.bass_out.decay_tau = 0.075 + s * 0.16;
        self.mid_out.rise_tau = 0.006 + s * 0.018;
        self.mid_out.decay_tau = 0.09 + s * 0.18;
        self.high_out.rise_tau = 0.004 + s * 0.012;
        self.high_out.decay_tau = 0.065 + s * 0.14;
        self.beat_out.rise_tau = 0.003 + s * 0.009;
        self.beat_out.decay_tau = 0.085 + s * 0.19;
        self.snare_out.rise_tau = 0.003 + s * 0.008;
        self.snare_out.decay_tau = 0.055 + s * 0.12;
        self.drop_out.rise_tau = 0.003;
        self.drop_out.decay_tau = 0.24 + s * 0.20;
    }

    pub fn process(&mut self, mono_samples: &[f32], now_s: f64) -> AudioFrame {
        let n = mono_samples.len();
        if n < 64 {
            return AudioFrame::default();
        }
        let dt = match self.last_ts {
            Some(prev) => (now_s - prev).clamp(0.004, 0.15) as f32,
            None => 0.021,
        };
        self.last_ts = Some(now_s);
        self.apply_smoothness_taus();

        // Noise gate — smooth decay to silence (and detect sudden pre-drop silence cuts!)
        let mean_sq = mono_samples.iter().map(|&s| s * s).sum::<f32>() / (n as f32);
        let rms = mean_sq.sqrt();
        if rms < 1.5e-4 {
            let bass = self.bass_out.update(0.0, dt);
            let mid = self.mid_out.update(0.0, dt);
            let high = self.high_out.update(0.0, dt);
            let beat = self.beat_out.update(0.0, dt);
            let snare = self.snare_out.update(0.0, dt);
            let drop_env = self.drop_out.update(0.0, dt);
            let mut spec = [0.0f32; MEL_BANDS];
            for (i, f) in self.mel_out.iter_mut().enumerate() {
                spec[i] = f.update(0.0, dt);
            }
            self.short_energy *= 1.0 - exp_alpha(dt, 0.22);
            self.recent_bass_peak *= 1.0 - exp_alpha(dt, 2.5);
            let silent = bass < 0.02 && mid < 0.02 && high < 0.02;
            // A brief silence pocket inside an active track is often a dramatic pre-drop cut!
            let cut_target = if self.recent_bass_peak > 0.35 && self.long_energy > 0.002 {
                self.in_breakdown = true;
                1.0
            } else {
                0.0
            };
            let pre_drop_dip = self.pre_drop_out.update(cut_target, dt);
            return AudioFrame {
                bass,
                mid,
                high,
                volume: (bass * 0.55 + mid * 0.30 + high * 0.15).clamp(0.0, 1.0),
                bass_rel: 0.0,
                beat_env: beat,
                snare_env: snare,
                drop_env,
                pre_drop_dip,
                energy_ratio: (self.short_energy / self.long_energy.max(1.0e-4)).clamp(0.0, 2.5),
                is_kick: false,
                is_snare: false,
                is_drop: false,
                spectrum: spec,
                is_silent: silent,
            };
        }

        self.ensure_resources(n);
        for (i, &s) in mono_samples.iter().enumerate() {
            self.buffer[i] = Complex32::new(s * self.window[i], 0.0);
        }
        if let Some(fft) = &self.fft {
            fft.process_with_scratch(&mut self.buffer, &mut self.scratch);
        }

        let half = n / 2;
        let norm_factor = 1.0 / (n as f32 * 0.5);
        for k in 0..half {
            self.mags[k] = self.buffer[k].norm() * norm_factor;
        }

        // 16-band triangular Mel filterbank (Scott Lawson / LedFx style)
        let mut mel = [0.0f32; MEL_BANDS];
        if let Some(fb) = &self.mel_fb {
            fb.apply(&self.mags, &mut mel);
        }

        // Group mel bands with max+mean blend so single-tone kicks & snares aren't diluted
        let band_mix = |slice: &[f32]| -> f32 {
            let max_v = slice.iter().copied().fold(0.0f32, f32::max);
            let mean_v = slice.iter().sum::<f32>() / slice.len().max(1) as f32;
            0.70 * max_v + 0.30 * mean_v
        };
        let raw_bass = band_mix(&mel[0..4]);
        let raw_mid = band_mix(&mel[4..10]);
        let raw_treb = band_mix(&mel[10..16]);

        // Positive spectral flux for BOTH low-band kicks (40–185 Hz) and snares/claps (1.5–8 kHz)
        let bin_hz = self.sample_rate as f32 / n as f32;
        let k_lo = (40.0 / bin_hz).floor().max(1.0) as usize;
        let k_hi = ((185.0 / bin_hz).ceil() as usize).min(half);
        let mut kick_flux = 0.0f32;
        for k in k_lo..k_hi {
            let d = self.mags[k] - self.prev_mags[k];
            if d > 0.0 {
                kick_flux += d;
            }
        }
        kick_flux /= (k_hi.saturating_sub(k_lo)).max(1) as f32;

        let h_lo = (1_500.0 / bin_hz).floor().max(1.0) as usize;
        let h_hi = ((8_000.0 / bin_hz).ceil() as usize).min(half);
        let mut hi_flux = 0.0f32;
        for k in h_lo..h_hi {
            let d = self.mags[k] - self.prev_mags[k];
            if d > 0.0 {
                hi_flux += d;
            }
        }
        hi_flux /= (h_hi.saturating_sub(h_lo)).max(1) as f32;
        self.prev_mags.copy_from_slice(&self.mags);

        // Self-normalizing MilkDrop long-term averages (seeded immediately on first frame)
        let a_avg = exp_alpha(dt, 2.4);
        if self.bass_avg <= 1.0e-5 {
            self.bass_avg = raw_bass.max(1.0e-4);
            self.mid_avg = raw_mid.max(1.0e-4);
            self.treb_avg = raw_treb.max(1.0e-4);
        } else {
            self.bass_avg = (self.bass_avg + a_avg * (raw_bass - self.bass_avg)).max(1.0e-4);
            self.mid_avg = (self.mid_avg + a_avg * (raw_mid - self.mid_avg)).max(1.0e-4);
            self.treb_avg = (self.treb_avg + a_avg * (raw_treb - self.treb_avg)).max(1.0e-4);
        }

        let bass_rel = (raw_bass / self.bass_avg).clamp(0.0, 4.5);
        let mid_rel = (raw_mid / self.mid_avg).clamp(0.0, 4.5);
        let treb_rel = (raw_treb / self.treb_avg).clamp(0.0, 4.5);

        // Slightly slower attenuated baseline so consecutive chorus kicks keep popping sharply!
        let a_att_rise = exp_alpha(dt, 0.075);
        let a_att_fall = exp_alpha(dt, 0.28);
        self.bass_att += (if bass_rel > self.bass_att { a_att_rise } else { a_att_fall })
            * (bass_rel - self.bass_att);
        self.mid_att += (if mid_rel > self.mid_att { a_att_rise } else { a_att_fall })
            * (mid_rel - self.mid_att);
        self.treb_att += (if treb_rel > self.treb_att { a_att_rise } else { a_att_fall })
            * (treb_rel - self.treb_att);

        // Adaptive mel peak tracker for smooth 0..1 band normalization
        let frame_peak = mel.iter().copied().fold(0.0f32, f32::max).max(1.0e-4);
        let a_gain = if frame_peak > self.mel_gain {
            exp_alpha(dt, 0.06)
        } else {
            exp_alpha(dt, 2.2)
        };
        self.mel_gain = (self.mel_gain + a_gain * (frame_peak - self.mel_gain)).max(1.0e-3);

        let g = self.sensitivity / self.mel_gain;
        let bass_norm = (raw_bass * g).clamp(0.0, 1.0);
        let mid_norm = (raw_mid * g).clamp(0.0, 1.0);
        let treb_norm = (raw_treb * g).clamp(0.0, 1.0);

        if bass_norm > self.recent_bass_peak {
            self.recent_bass_peak = bass_norm;
        } else {
            self.recent_bass_peak *= 1.0 - exp_alpha(dt, 2.2);
        }

        // Excess above MilkDrop average = pure musical punch (0 on flat drone, big spikes on hits!)
        let beat_excess = ((bass_rel - self.bass_att * 0.90).max(0.0) * 1.95 * self.sensitivity.sqrt())
            .clamp(0.0, 1.0);
        let snare_excess = ((treb_rel - self.treb_att * 0.92).max(0.0) * 1.85 * self.sensitivity.sqrt())
            .clamp(0.0, 1.0);

        // Adaptive kick trigger (130 ms cooldown catches rapid 120–160 BPM & double-kick patterns!)
        let mut is_kick = false;
        let mut kick_flux_ratio = 0.0f32;
        if self.flux_hist.len() >= 6 {
            let mean = self.flux_hist.iter().sum::<f32>() / self.flux_hist.len() as f32;
            let var = self
                .flux_hist
                .iter()
                .map(|&v| (v - mean) * (v - mean))
                .sum::<f32>()
                / self.flux_hist.len() as f32;
            let std = var.sqrt();
            let k_mult = (1.28 - (self.sensitivity - 1.0) * 0.30).clamp(0.70, 1.65);
            let thresh = (mean + k_mult * std).max(0.008 * self.mel_gain * 2.0);
            kick_flux_ratio = ((kick_flux - mean) / std.max(1.0e-4)).clamp(0.0, 4.0);
            if (kick_flux > thresh || beat_excess > 0.38)
                && bass_norm > 0.14
                && (now_s - self.last_kick_s) > 0.13
            {
                is_kick = true;
                self.last_kick_s = now_s;
            }
        }
        if self.flux_hist.len() >= 44 {
            self.flux_hist.pop_front();
        }
        self.flux_hist.push_back(kick_flux);

        // Adaptive snare/clap trigger combining MilkDrop excess + mid-high flux (120 ms cooldown)
        let mut is_snare = false;
        if self.hi_flux_hist.len() >= 6 {
            let mean = self.hi_flux_hist.iter().sum::<f32>() / self.hi_flux_hist.len() as f32;
            let var = self
                .hi_flux_hist
                .iter()
                .map(|&v| (v - mean) * (v - mean))
                .sum::<f32>()
                / self.hi_flux_hist.len() as f32;
            let h_mult = (1.35 - (self.sensitivity - 1.0) * 0.25).clamp(0.75, 1.75);
            let h_thresh = (mean + h_mult * var.sqrt()).max(0.006 * self.mel_gain * 2.0);
            if (snare_excess > 0.32 || hi_flux > h_thresh)
                && treb_norm > 0.12
                && (now_s - self.last_snare_s) > 0.12
            {
                is_snare = true;
                self.last_snare_s = now_s;
            }
        } else if snare_excess > 0.34 && treb_norm > 0.14 && (now_s - self.last_snare_s) > 0.12 {
            is_snare = true;
            self.last_snare_s = now_s;
        }
        if self.hi_flux_hist.len() >= 44 {
            self.hi_flux_hist.pop_front();
        }
        self.hi_flux_hist.push_back(hi_flux);

        // Macro track energy, pre-drop bass cut / breakdown pocket, and INSTANT drop slam
        let macro_e = raw_bass * 0.58 + raw_mid * 0.27 + raw_treb * 0.15;
        if self.long_energy <= 1.0e-5 {
            self.short_energy = macro_e;
            self.long_energy = macro_e.max(1.0e-4);
        } else {
            self.short_energy += exp_alpha(dt, 0.08) * (macro_e - self.short_energy);
            self.long_energy =
                (self.long_energy + exp_alpha(dt, 2.8) * (macro_e - self.long_energy)).max(1.0e-4);
        }
        let energy_ratio = (self.short_energy / self.long_energy).clamp(0.0, 2.5);

        // Detect dramatic pre-drop tension dip: either overall energy dips into a breakdown
        // OR bass cuts out while a loud track is playing (classic riser / fakeout before a drop!).
        let bass_cut = self.recent_bass_peak > 0.42 && bass_norm < 0.20;
        let energy_dip = energy_ratio < 0.72;
        if energy_dip || bass_cut {
            self.in_breakdown = true;
        }
        let pre_drop_target = if bass_cut {
            ((0.22 - bass_norm) / 0.22).clamp(0.35, 1.0)
        } else if energy_ratio < 0.68 && self.long_energy > 0.0015 {
            ((0.68 - energy_ratio) / 0.38).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Fire drop IMMEDIATELY on frame 0 when kick/bass slams back in!
        let mut is_drop = false;
        let strong_slam = (is_kick && (macro_e > self.long_energy * 1.08 || bass_rel > 1.32))
            || (bass_rel > 1.48 && energy_ratio > 1.05);
        if (self.in_breakdown || self.pre_drop_out.value > 0.28)
            && strong_slam
            && (now_s - self.last_drop_s) > 1.8
        {
            is_drop = true;
            self.in_breakdown = false;
            self.last_drop_s = now_s;
        } else if energy_ratio > 1.35 && !bass_cut && self.pre_drop_out.value < 0.12 {
            self.in_breakdown = false;
        }

        let pre_drop_dip = if is_drop || is_kick && bass_norm > 0.55 {
            self.pre_drop_out.reset(0.0);
            0.0
        } else {
            self.pre_drop_out.update(pre_drop_target, dt)
        };

        // Crisp, punchy output envelopes (snaps high on actual onset, glides down smoothly!)
        let bass = self.bass_out.update(bass_norm, dt);
        let mid = self.mid_out.update(mid_norm, dt);
        let high = self.high_out.update(treb_norm, dt);

        let flux_punch = (kick_flux_ratio * 0.28).clamp(0.0, 0.85);
        let beat_target = if is_drop {
            1.0
        } else if is_kick {
            beat_excess.max(flux_punch).max(0.84).min(1.0)
        } else {
            beat_excess.max(flux_punch * 0.45)
        };
        let beat_env = self.beat_out.update(beat_target, dt);

        let snare_target = if is_snare {
            snare_excess.max(0.78).min(1.0)
        } else {
            snare_excess
        };
        let snare_env = self.snare_out.update(snare_target, dt);

        let drop_env = self.drop_out.update(if is_drop { 1.0 } else { 0.0 }, dt);

        let mut spectrum = [0.0f32; MEL_BANDS];
        for i in 0..MEL_BANDS {
            let v = (mel[i] * g).clamp(0.0, 1.0).powf(0.85);
            spectrum[i] = self.mel_out[i].update(v, dt);
        }

        let volume = (0.50 * bass + 0.30 * mid + 0.20 * high).clamp(0.0, 1.0);
        AudioFrame {
            bass,
            mid,
            high,
            volume,
            bass_rel,
            beat_env,
            snare_env,
            drop_env,
            pre_drop_dip,
            energy_ratio,
            is_kick,
            is_snare,
            is_drop,
            spectrum,
            is_silent: volume < 0.025,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq_hz: f32, amp: f32, sr: u32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| amp * (2.0 * PI * freq_hz * (i as f32) / (sr as f32)).sin())
            .collect()
    }

    #[test]
    fn exp_filter_is_fps_independent() {
        // Reaching a step target over 0.2s should give nearly the same result at 20Hz vs 60Hz
        let mut f20 = ExpFilter::new(0.0, 0.15, 0.15);
        let mut f60 = ExpFilter::new(0.0, 0.15, 0.15);
        for _ in 0..4 {
            f20.update(1.0, 0.05);
        }
        for _ in 0..12 {
            f60.update(1.0, 0.2 / 12.0);
        }
        assert!(
            (f20.value - f60.value).abs() < 1.0e-4,
            "20Hz={} vs 60Hz={}",
            f20.value,
            f60.value
        );
    }

    #[test]
    fn silence_decays_cleanly_to_silent() {
        let mut az = AudioAnalyzer::new(48_000, 1.0, 0.45);
        let zeros = vec![0.0f32; 1024];
        let af = az.process(&zeros, 1.0);
        assert!(af.is_silent);
        assert_eq!(af.volume, 0.0);
        assert!(!af.is_kick);
    }

    #[test]
    fn mel_filterbank_separates_bass_and_treble() {
        let mut az = AudioAnalyzer::new(48_000, 1.0, 0.25);
        let bass = sine_wave(80.0, 0.5, 48_000, 1024);
        let mut af_bass = AudioFrame::default();
        for i in 0..10 {
            af_bass = az.process(&bass, i as f64 * 0.02);
        }
        assert!(af_bass.bass > af_bass.high * 4.0, "bass={}, high={}", af_bass.bass, af_bass.high);
        assert!(af_bass.spectrum[1] > af_bass.spectrum[14]);

        az.reset();
        let hi = sine_wave(5500.0, 0.5, 48_000, 1024);
        let mut af_hi = AudioFrame::default();
        for i in 0..10 {
            af_hi = az.process(&hi, i as f64 * 0.02);
        }
        assert!(af_hi.high > af_hi.bass * 4.0, "high={}, bass={}", af_hi.high, af_hi.bass);
        assert!(af_hi.spectrum[14] > af_hi.spectrum[1]);
    }

    #[test]
    fn milkdrop_excess_triggers_kick_and_smooth_beat_env() {
        let mut az = AudioAnalyzer::new(48_000, 1.15, 0.4);
        let bed = sine_wave(75.0, 0.08, 48_000, 1024);
        let kick = sine_wave(70.0, 0.85, 48_000, 1024);
        for i in 0..18 {
            az.process(&bed, i as f64 * 0.02);
        }
        let af_hit = az.process(&kick, 1.0);
        assert!(af_hit.is_kick, "expected kick trigger");
        assert!(af_hit.bass_rel > 1.3, "expected bass_rel spike, got {}", af_hit.bass_rel);
        assert!(af_hit.beat_env > 0.35, "expected beat envelope lift, got {}", af_hit.beat_env);

        // Next quiet frame should decay smoothly rather than dropping instantly to 0
        let af_after = az.process(&bed, 1.02);
        assert!(
            af_after.beat_env > 0.15 && af_after.beat_env <= af_hit.beat_env,
            "expected smooth exponential decay: hit={} after={}",
            af_hit.beat_env,
            af_after.beat_env
        );
    }

    #[test]
    fn detects_snare_excess_and_drop() {
        let mut az = AudioAnalyzer::new(48_000, 1.2, 0.35);
        let chorus = sine_wave(75.0, 0.55, 48_000, 1024);
        let breakdown = sine_wave(75.0, 0.10, 48_000, 1024);
        let drop_hit = sine_wave(72.0, 0.95, 48_000, 1024);
        let snare_hit = sine_wave(5000.0, 0.80, 48_000, 1024);
        let mut t = 0.0;
        for _ in 0..30 {
            az.process(&chorus, t);
            t += 0.025;
        }
        for _ in 0..24 {
            az.process(&breakdown, t);
            t += 0.025;
        }
        let mut saw_drop = false;
        let mut saw_snare = false;
        for _ in 0..6 {
            let af = az.process(&drop_hit, t);
            saw_drop |= af.is_drop;
            t += 0.025;
        }
        for _ in 0..4 {
            let af = az.process(&snare_hit, t);
            saw_snare |= af.is_snare;
            t += 0.025;
        }
        assert!(saw_drop, "expected drop trigger after breakdown");
        assert!(saw_snare, "expected snare trigger on treble burst");
    }

    #[test]
    fn detects_pre_drop_dip_and_immediate_drop_slam() {
        let mut az = AudioAnalyzer::new(48_000, 1.2, 0.3);
        let groove = sine_wave(72.0, 0.65, 48_000, 1024);
        let silence_cut = vec![0.0f32; 1024];
        let drop_slam = sine_wave(68.0, 0.98, 48_000, 1024);

        let mut t = 0.0;
        for _ in 0..24 {
            az.process(&groove, t);
            t += 0.025;
        }
        // Brief dramatic silence cut before the drop
        let mut max_dip = 0.0f32;
        for _ in 0..14 {
            let af = az.process(&silence_cut, t);
            max_dip = max_dip.max(af.pre_drop_dip);
            t += 0.025;
        }
        assert!(
            max_dip > 0.5,
            "expected pre_drop_dip to climb during silence cut before drop, got {max_dip}"
        );

        // First heavy slam frame must trigger drop immediately!
        let af_drop = az.process(&drop_slam, t);
        assert!(af_drop.is_drop, "expected immediate frame-0 drop trigger on slam");
        assert!(af_drop.drop_env > 0.7, "expected explosive drop_env, got {}", af_drop.drop_env);
        assert!(af_drop.pre_drop_dip < 0.05, "pre_drop_dip must snap to 0 on drop");
    }

    #[test]
    fn rapid_chorus_kicks_stay_punchy() {
        let mut az = AudioAnalyzer::new(48_000, 1.2, 0.3);
        let kick = sine_wave(70.0, 0.85, 48_000, 1024);
        let bed = sine_wave(70.0, 0.25, 48_000, 1024);

        let mut t = 0.0;
        let mut kicks = 0u32;
        // 6 beats at ~140 BPM (~0.425 s apart)
        for beat in 0..6 {
            for frame in 0..17 {
                let sig = if frame < 2 { &kick } else { &bed };
                let af = az.process(sig, t);
                if beat >= 1 && frame < 3 && af.is_kick {
                    kicks += 1;
                }
                t += 0.025;
            }
        }
        assert!(
            kicks >= 4,
            "expected at least 4 of 5 steady 140 BPM chorus kicks detected, got {kicks}"
        );
    }
}
