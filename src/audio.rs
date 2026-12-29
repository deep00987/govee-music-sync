//! Native Windows WASAPI system audio loopback capture.
//!
//! Captures live output directly from Windows speakers/headphones (zero microphone
//! required) and feeds mono float32 frames into [`AudioAnalyzer`].

#[cfg(target_os = "windows")]
use crate::dsp::AudioAnalyzer;
use crate::dsp::AudioFrame;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone)]
pub struct SharedAudioParams {
    pub sensitivity: f32,
    pub smoothing: f32,
}

pub struct SharedAudioState {
    pub latest: AudioFrame,
    pub pending_kick: bool,
    pub pending_snare: bool,
    pub pending_drop: bool,
    pub error: Option<String>,
    pub active_device: String,
    pub params: SharedAudioParams,
}

impl Default for SharedAudioState {
    fn default() -> Self {
        Self {
            latest: AudioFrame::default(),
            pending_kick: false,
            pending_snare: false,
            pending_drop: false,
            error: None,
            active_device: String::new(),
            params: SharedAudioParams {
                sensitivity: 1.20,
                smoothing: 0.42,
            },
        }
    }
}

pub struct AudioEngineHandle {
    pub state: Arc<Mutex<SharedAudioState>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AudioEngineHandle {
    pub fn start(
        device_name: Option<String>,
        sensitivity: f32,
        smoothing: f32,
    ) -> Self {
        let state = Arc::new(Mutex::new(SharedAudioState {
            params: SharedAudioParams {
                sensitivity,
                smoothing,
            },
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let st = Arc::clone(&state);
        let sp = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("wasapi-loopback".into())
            .spawn(move || capture_loop(device_name, st, sp))
            .ok();
        Self {
            state,
            stop,
            thread,
        }
    }

    pub fn update_params(&self, sensitivity: f32, smoothing: f32) {
        if let Ok(mut s) = self.state.lock() {
            s.params.sensitivity = sensitivity;
            s.params.smoothing = smoothing;
        }
    }

    /// Peek latest audio features and latched triggers WITHOUT clearing them.
    pub fn peek(&self) -> (AudioFrame, Option<String>, String) {
        if let Ok(s) = self.state.lock() {
            let mut af = s.latest;
            af.is_kick |= s.pending_kick;
            af.is_snare |= s.pending_snare;
            af.is_drop |= s.pending_drop;
            (af, s.error.clone(), s.active_device.clone())
        } else {
            (AudioFrame::default(), None, String::new())
        }
    }

    /// Read latest audio features and atomically consume latched onset triggers.
    pub fn snapshot(&self) -> (AudioFrame, Option<String>, String) {
        if let Ok(mut s) = self.state.lock() {
            let mut af = s.latest;
            af.is_kick |= s.pending_kick;
            af.is_snare |= s.pending_snare;
            af.is_drop |= s.pending_drop;
            s.pending_kick = false;
            s.pending_snare = false;
            s.pending_drop = false;
            (af, s.error.clone(), s.active_device.clone())
        } else {
            (AudioFrame::default(), None, String::new())
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for AudioEngineHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Convert interleaved PCM bytes (float32 or int16/24/32) to mono f32 samples.
pub fn pcm_bytes_to_mono(
    raw: &[u8],
    channels: usize,
    bits_per_sample: usize,
    is_float: bool,
    out: &mut Vec<f32>,
) {
    let ch = channels.max(1);
    let bps = (bits_per_sample / 8).max(1);
    let frame_bytes = ch * bps;
    let frames = raw.len() / frame_bytes;
    out.clear();
    out.reserve(frames);

    for f in 0..frames {
        let base = f * frame_bytes;
        let mut sum = 0.0f32;
        for c in 0..ch {
            let off = base + c * bps;
            let sample = if is_float && bps == 4 {
                f32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]])
            } else if !is_float && bps == 2 {
                i16::from_le_bytes([raw[off], raw[off + 1]]) as f32 / 32768.0
            } else if !is_float && bps == 4 {
                i32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]) as f32
                    / 2_147_483_648.0
            } else if !is_float && bps == 3 {
                let b0 = raw[off] as i32;
                let b1 = (raw[off + 1] as i32) << 8;
                let b2 = ((raw[off + 2] as i8) as i32) << 16;
                (b0 | b1 | b2) as f32 / 8_388_608.0
            } else {
                0.0
            };
            sum += if sample.is_finite() { sample } else { 0.0 };
        }
        out.push(sum / (ch as f32));
    }
}

#[cfg(target_os = "windows")]
pub fn list_render_devices() -> Vec<AudioDeviceInfo> {
    use wasapi::{get_default_device_for_role, initialize_mta, DeviceCollection, Direction, Role};

    let _ = initialize_mta();
    let default_id = get_default_device_for_role(&Direction::Render, &Role::Multimedia)
        .and_then(|d| d.get_id())
        .ok();

    let Ok(col) = DeviceCollection::new(&Direction::Render) else {
        return Vec::new();
    };
    let Ok(count) = col.get_nbr_devices() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for i in 0..count {
        if let Ok(dev) = col.get_device_at_index(i) {
            let id = dev.get_id().unwrap_or_default();
            let name = dev.get_friendlyname().unwrap_or_else(|_| format!("Output {i}"));
            let is_default = default_id.as_deref() == Some(id.as_str());
            out.push(AudioDeviceInfo {
                id,
                name,
                is_default,
            });
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
    out
}

#[cfg(not(target_os = "windows"))]
pub fn list_render_devices() -> Vec<AudioDeviceInfo> {
    Vec::new()
}

/// Decide whether the loopback capture should rebind to a newly reported default device.
///
/// Only auto-follows the system default when `target_name` is empty/`None`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn should_rebind_device(
    target_name: Option<&str>,
    current_device_id: &str,
    default_device_id: &str,
) -> bool {
    let following_default = target_name.map(|s| s.is_empty()).unwrap_or(true);
    following_default && !default_device_id.is_empty() && current_device_id != default_device_id
}

#[cfg(target_os = "windows")]
fn resolve_render_device(target_name: Option<&str>) -> Result<wasapi::Device, String> {
    use wasapi::{get_default_device_for_role, DeviceCollection, Direction, Role};

    if let Some(wanted) = target_name.filter(|s| !s.is_empty()) {
        if let Ok(col) = DeviceCollection::new(&Direction::Render) {
            let count = col.get_nbr_devices().unwrap_or(0);
            for i in 0..count {
                if let Ok(d) = col.get_device_at_index(i) {
                    if d.get_friendlyname().ok().as_deref() == Some(wanted) {
                        return Ok(d);
                    }
                }
            }
        }
    }
    get_default_device_for_role(&Direction::Render, &Role::Multimedia)
        .map_err(|e| format!("No default output device: {e}"))
}

#[cfg(target_os = "windows")]
fn capture_loop(
    target_name: Option<String>,
    state: Arc<Mutex<SharedAudioState>>,
    stop: Arc<AtomicBool>,
) {
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};
    use wasapi::{get_default_device_for_role, initialize_mta, Direction, Role, SampleType, StreamMode};

    let _ = initialize_mta();

    let mut analyzer = AudioAnalyzer::new(48_000, 1.15, 0.45);
    let start = Instant::now();
    let mut raw_q: VecDeque<u8> = VecDeque::with_capacity(65536);
    let mut raw_chunk: Vec<u8> = Vec::with_capacity(16384);
    let mut mono_buf: Vec<f32> = Vec::with_capacity(4096);
    let mut ring: Vec<f32> = Vec::with_capacity(2048);

    // Outer loop automatically rebinds whenever BT headphones connect/disconnect
    // or a WASAPI endpoint becomes invalidated.
    while !stop.load(Ordering::Relaxed) {
        let session: Result<bool, String> = (|| {
            let device = resolve_render_device(target_name.as_deref())?;
            let current_id = device.get_id().unwrap_or_default();
            let friendly = device
                .get_friendlyname()
                .unwrap_or_else(|_| "Default Output".into());

            if let Ok(mut s) = state.lock() {
                s.active_device = friendly;
                s.error = None;
            }

            let mut audio_client = device
                .get_iaudioclient()
                .map_err(|e| format!("Audio client failed: {e}"))?;
            let wave_fmt = audio_client
                .get_mixformat()
                .map_err(|e| format!("Could not query mix format: {e}"))?;

            let sample_rate = wave_fmt.get_samplespersec();
            let channels = wave_fmt.get_nchannels() as usize;
            let bits = wave_fmt.get_bitspersample() as usize;
            let is_float = matches!(wave_fmt.get_subformat(), Ok(SampleType::Float));
            let block_align = (wave_fmt.get_blockalign() as usize).max(1);

            // 40 ms shared polling loopback buffer (works across speakers, USB DACs & BT headsets)
            audio_client
                .initialize_client(
                    &wave_fmt,
                    &Direction::Capture,
                    &StreamMode::PollingShared {
                        autoconvert: false,
                        buffer_duration_hns: 400_000,
                    },
                )
                .map_err(|e| format!("WASAPI loopback init failed: {e}"))?;

            let capture = audio_client
                .get_audiocaptureclient()
                .map_err(|e| format!("Capture client failed: {e}"))?;

            audio_client
                .start_stream()
                .map_err(|e| format!("Failed starting audio stream: {e}"))?;

            analyzer.set_sample_rate(sample_rate);
            analyzer.reset();
            raw_q.clear();
            ring.clear();

            let fft_len = 1024usize;
            let hop_len = 512usize; // 50% overlap -> ~10.6 ms resolution at 48 kHz
            let mut last_device_check = Instant::now();
            let mut consecutive_errors = 0u32;

            while !stop.load(Ordering::Relaxed) {
                if let Ok(s) = state.lock() {
                    analyzer.set_sensitivity(s.params.sensitivity);
                    analyzer.set_smoothness(s.params.smoothing);
                }

                // Periodically detect Windows default output switches (e.g. BT headphones connected!)
                if last_device_check.elapsed() >= Duration::from_millis(600) {
                    last_device_check = Instant::now();
                    if target_name.as_deref().map(|s| s.is_empty()).unwrap_or(true) {
                        if let Ok(def_dev) =
                            get_default_device_for_role(&Direction::Render, &Role::Multimedia)
                        {
                            let def_id = def_dev.get_id().unwrap_or_default();
                            if should_rebind_device(
                                target_name.as_deref(),
                                &current_id,
                                &def_id,
                            ) {
                                let _ = audio_client.stop_stream();
                                return Ok(true); // immediately rebind to new default output
                            }
                        }
                    }
                }

                let mut read_any = false;
                loop {
                    match capture.get_next_packet_size() {
                        Ok(Some(frames)) if frames > 0 => {
                            match capture.read_from_device_to_deque(&mut raw_q) {
                                Ok(_) => {
                                    read_any = true;
                                    consecutive_errors = 0;
                                }
                                Err(_) => {
                                    consecutive_errors += 1;
                                    break;
                                }
                            }
                        }
                        Ok(_) => {
                            consecutive_errors = 0;
                            break;
                        }
                        Err(_) => {
                            consecutive_errors += 1;
                            break;
                        }
                    }
                }

                // Device unplugged/invalidated (e.g., BT headset disconnected mid-stream)
                if consecutive_errors >= 3 {
                    let _ = audio_client.stop_stream();
                    return Ok(true);
                }

                if !read_any && raw_q.len() < hop_len * block_align {
                    let now_s = start.elapsed().as_secs_f64();
                    let silent = [0.0f32; 512];
                    let af = analyzer.process(&silent, now_s);
                    if let Ok(mut s) = state.lock() {
                        s.latest = af;
                    }
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }

                let drain = (raw_q.len() / block_align) * block_align;
                if drain > 0 {
                    raw_chunk.clear();
                    raw_chunk.extend(raw_q.drain(..drain));
                    pcm_bytes_to_mono(&raw_chunk, channels, bits, is_float, &mut mono_buf);
                    ring.extend_from_slice(&mono_buf);

                    while ring.len() >= fft_len {
                        let now_s = start.elapsed().as_secs_f64();
                        let af = analyzer.process(&ring[..fft_len], now_s);
                        ring.drain(..hop_len);
                        if let Ok(mut s) = state.lock() {
                            s.pending_kick |= af.is_kick;
                            s.pending_snare |= af.is_snare;
                            s.pending_drop |= af.is_drop;
                            s.latest = af;
                        }
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }

            let _ = audio_client.stop_stream();
            Ok(false)
        })();

        match session {
            Ok(true) => {
                // Output device changed or invalidated — brief pause for Windows audio routing to settle
                thread::sleep(Duration::from_millis(250));
            }
            Ok(false) => break,
            Err(err) => {
                if let Ok(mut s) = state.lock() {
                    s.error = Some(err);
                }
                // Wait briefly and retry so transient BT handshakes recover automatically
                for _ in 0..10 {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn capture_loop(
    _target_name: Option<String>,
    state: Arc<Mutex<SharedAudioState>>,
    stop: Arc<AtomicBool>,
) {
    if let Ok(mut s) = state.lock() {
        s.active_device = "Unavailable on Linux (Windows WASAPI)".into();
    }
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_stereo_float32_to_mono() {
        let mut raw = Vec::new();
        for (l, r) in [(1.0f32, 0.0f32), (-0.5f32, -0.5f32)] {
            raw.extend_from_slice(&l.to_le_bytes());
            raw.extend_from_slice(&r.to_le_bytes());
        }
        let mut out = Vec::new();
        pcm_bytes_to_mono(&raw, 2, 32, true, &mut out);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.5).abs() < 1e-5);
        assert!((out[1] + 0.5).abs() < 1e-5);
    }

    #[test]
    fn converts_stereo_i16_to_mono() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&(16384i16).to_le_bytes());
        raw.extend_from_slice(&(16384i16).to_le_bytes());
        let mut out = Vec::new();
        pcm_bytes_to_mono(&raw, 2, 16, false, &mut out);
        assert_eq!(out.len(), 1);
        assert!((out[0] - 0.5).abs() < 1e-3);
    }

    #[test]
    fn auto_rebinds_only_when_following_default_output() {
        // Following default: rebind when ID changes (e.g., Speakers -> BT Headphones)
        assert!(should_rebind_device(None, "speakers-id", "bt-headphone-id"));
        assert!(should_rebind_device(Some(""), "speakers-id", "bt-headphone-id"));
        assert!(!should_rebind_device(None, "bt-headphone-id", "bt-headphone-id"));
        assert!(!should_rebind_device(None, "speakers-id", ""));
        // Pinned explicit device: do not hijack when default changes
        assert!(!should_rebind_device(
            Some("Realtek Speakers"),
            "speakers-id",
            "bt-headphone-id"
        ));
    }

    #[test]
    fn peek_preserves_latched_triggers_until_consumed() {
        let mut handle = AudioEngineHandle::start(None, 1.2, 0.3);
        if let Ok(mut s) = handle.state.lock() {
            s.pending_kick = true;
            s.pending_snare = true;
            s.pending_drop = true;
        }
        let (p1, _, _) = handle.peek();
        assert!(p1.is_kick && p1.is_snare && p1.is_drop);
        let (p2, _, _) = handle.peek();
        assert!(p2.is_kick && p2.is_snare && p2.is_drop);

        let (snap, _, _) = handle.snapshot();
        assert!(snap.is_kick && snap.is_snare && snap.is_drop);
        let (after, _, _) = handle.peek();
        assert!(!after.is_kick && !after.is_snare && !after.is_drop);
        handle.stop();
    }
}
