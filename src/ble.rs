//! Ultra-low-latency Bluetooth LE worker for Govee H6178 using `btleplug`.
//!
//! Uses a single-slot **latest-frame mailbox** (`Mutex<Option<[u8; 3]>>` + `Notify`)
//! instead of a FIFO queue for color updates, so stale frames are automatically dropped
//! and kicks/blackouts ALWAYS hit the LED strip with the lowest possible hardware lag.

use crate::modes::DEFAULT_SYNC_RGB;
use crate::protocol::{
    build_brightness_packet, build_color_packet, build_keepalive_packet, build_power_packet,
    ProtocolMode, GOVEE_NAME_PREFIXES, GOVEE_SERVICE_UUID, GOVEE_WRITE_CHAR_UUID,
    KEEPALIVE_INTERVAL_MS,
};
use btleplug::api::{
    Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};

#[derive(Debug, Clone)]
pub enum BleCommand {
    Connect {
        address: String,
        protocol: ProtocolMode,
        scale_255: bool,
    },
    Disconnect,
    Power(bool),
    SetProtocol {
        protocol: ProtocolMode,
        scale_255: bool,
    },
    TestSequence {
        protocol: ProtocolMode,
        scale_255: bool,
    },
}

#[derive(Debug, Clone)]
pub struct BleStatus {
    pub connected: bool,
    pub device_name: String,
    pub resolved_address: String,
    pub message: String,
    pub is_error: bool,
    pub testing: bool,
    pub override_rgb: Option<[u8; 3]>,
    /// Actual BLE writes/sec delivered to the strip (for live latency feedback).
    pub tx_fps: u32,
}

impl Default for BleStatus {
    fn default() -> Self {
        Self {
            connected: false,
            device_name: String::new(),
            resolved_address: String::new(),
            message: "Disconnected — click Scan & Connect".into(),
            is_error: false,
            testing: false,
            override_rgb: None,
            tx_fps: 0,
        }
    }
}

pub struct BleHandle {
    tx: mpsc::Sender<BleCommand>,
    latest_frame: Arc<Mutex<Option<[u8; 3]>>>,
    frame_notify: Arc<Notify>,
    pub status: Arc<Mutex<BleStatus>>,
    shutdown: Arc<AtomicBool>,
}

impl BleHandle {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<BleCommand>(16);
        let latest_frame = Arc::new(Mutex::new(None));
        let frame_notify = Arc::new(Notify::new());
        let status = Arc::new(Mutex::new(BleStatus::default()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let lf = Arc::clone(&latest_frame);
        let fn_ = Arc::clone(&frame_notify);
        let st = Arc::clone(&status);
        let sd = Arc::clone(&shutdown);

        std::thread::Builder::new()
            .name("govee-ble".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                rt.block_on(ble_worker(rx, lf, fn_, st, sd));
            })
            .expect("spawn ble worker");

        Self {
            tx,
            latest_frame,
            frame_notify,
            status,
            shutdown,
        }
    }

    pub fn send(&self, cmd: BleCommand) {
        let _ = self.tx.try_send(cmd);
    }

    /// Coalescing non-blocking frame send: overwrites any unsent stale frame immediately.
    pub fn send_frame(&self, rgb: [u8; 3]) {
        if let Ok(mut slot) = self.latest_frame.lock() {
            *slot = Some(rgb);
        }
        self.frame_notify.notify_one();
    }

    pub fn snapshot(&self) -> BleStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.tx.try_send(BleCommand::Disconnect);
        self.frame_notify.notify_one();
    }
}

impl Drop for BleHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set_status(status: &Arc<Mutex<BleStatus>>, msg: impl Into<String>, is_error: bool) {
    if let Ok(mut s) = status.lock() {
        s.message = msg.into();
        s.is_error = is_error;
    }
}

fn normalize_mac(s: &str) -> String {
    s.trim()
        .to_ascii_uppercase()
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect()
}

async fn get_adapter() -> Result<Adapter, String> {
    let manager = Manager::new()
        .await
        .map_err(|e| format!("Bluetooth manager error: {e}"))?;
    let adapters = manager
        .adapters()
        .await
        .map_err(|e| format!("Failed listing Bluetooth adapters: {e}"))?;
    adapters
        .into_iter()
        .next()
        .ok_or_else(|| "No Bluetooth adapter found. Turn Bluetooth ON in Windows Settings.".into())
}

async fn find_peripheral(
    adapter: &Adapter,
    target_mac: &str,
    status: &Arc<Mutex<BleStatus>>,
) -> Result<(Peripheral, String, String), String> {
    let wanted = normalize_mac(target_mac);
    set_status(status, "Scanning for Govee H6178...", false);

    adapter
        .start_scan(ScanFilter::default())
        .await
        .map_err(|e| format!("BLE scan failed: {e}"))?;
    tokio::time::sleep(Duration::from_millis(4500)).await;
    let _ = adapter.stop_scan().await;

    let peripherals = adapter
        .peripherals()
        .await
        .map_err(|e| format!("Failed reading scan results: {e}"))?;

    let mut best: Option<(i32, i16, Peripheral, String, String)> = None;
    for p in peripherals {
        let Ok(Some(props)) = p.properties().await else {
            continue;
        };
        let addr_str = props.address.to_string();
        let norm_addr = normalize_mac(&addr_str);
        let name = props.local_name.unwrap_or_default();
        let rssi = props.rssi.unwrap_or(-100);
        let has_uuid = props.services.contains(&GOVEE_SERVICE_UUID);
        let matches_mac = !wanted.is_empty() && norm_addr == wanted;
        let matches_name = GOVEE_NAME_PREFIXES.iter().any(|pref| name.starts_with(pref));

        if !matches_mac && !matches_name && !has_uuid {
            continue;
        }
        let priority = if matches_mac {
            0
        } else if name.to_ascii_uppercase().contains("H6178") {
            1
        } else if name.to_ascii_uppercase().contains("H617") {
            2
        } else {
            3
        };

        let replace = match &best {
            None => true,
            Some((bp, br, _, _, _)) => (priority, -rssi) < (*bp, -*br),
        };
        if replace {
            let label = if name.is_empty() {
                "Govee BLE".to_string()
            } else {
                name
            };
            best = Some((priority, rssi, p, label, addr_str));
        }
    }

    best.map(|(_, _, p, name, addr)| (p, name, addr)).ok_or_else(|| {
        "No Govee H6178 found. Make sure it has USB power, Bluetooth is ON, and the Govee phone app is closed."
            .into()
    })
}

async fn locate_write_char(p: &Peripheral) -> Result<Characteristic, String> {
    p.discover_services()
        .await
        .map_err(|e| format!("Service discovery failed: {e}"))?;

    let chars = p.characteristics();
    if let Some(exact) = chars.iter().find(|c| c.uuid == GOVEE_WRITE_CHAR_UUID) {
        return Ok(exact.clone());
    }
    if let Some(fallback) = chars.iter().find(|c| c.service_uuid == GOVEE_SERVICE_UUID) {
        return Ok(fallback.clone());
    }
    Err("Found device, but Govee control characteristic was missing.".into())
}

async fn write_frame(p: &Peripheral, ch: &Characteristic, data: &[u8; 20]) -> Result<(), String> {
    p.write(ch, data, WriteType::WithoutResponse)
        .await
        .map_err(|e| format!("BLE write failed: {e}"))
}

async fn ble_worker(
    mut rx: mpsc::Receiver<BleCommand>,
    latest_frame: Arc<Mutex<Option<[u8; 3]>>>,
    frame_notify: Arc<Notify>,
    status: Arc<Mutex<BleStatus>>,
    shutdown: Arc<AtomicBool>,
) {
    let mut connected: Option<(Peripheral, Characteristic)> = None;
    let mut protocol = ProtocolMode::Rgb;
    let mut last_rgb: Option<[u8; 3]> = None;
    let mut last_write = Instant::now();
    let mut power_on = true;
    let mut ka_tick = tokio::time::interval(Duration::from_millis(500));
    let mut tx_count: u32 = 0;
    let mut tx_window_start = Instant::now();

    loop {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }

        // Prioritize control commands over color frames cleanly (biased select)
        tokio::select! {
            biased;

            cmd = rx.recv() => {
                let Some(cmd) = cmd else { break; };
                match cmd {
                    BleCommand::Connect { address, protocol: pmode, scale_255: s255 } => {
                        protocol = pmode;
                        if let Some((old_p, _)) = connected.take() {
                            let _ = old_p.disconnect().await;
                        }
                        if let Ok(mut s) = status.lock() {
                            s.connected = false;
                            s.is_error = false;
                            s.tx_fps = 0;
                        }
                        let connect_res: Result<(), String> = async {
                            let adapter = get_adapter().await?;
                            let (p, name, addr) = find_peripheral(&adapter, &address, &status).await?;
                            set_status(&status, format!("Connecting to {name} ({addr})..."), false);
                            p.connect().await.map_err(|e| format!("Connect failed: {e}"))?;
                            let ch = locate_write_char(&p).await?;
                            write_frame(&p, &ch, &build_power_packet(true)).await?;
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            write_frame(&p, &ch, &build_brightness_packet(100, s255)).await?;
                            last_write = Instant::now();
                            last_rgb = None;
                            power_on = true;
                            if let Ok(mut s) = status.lock() {
                                s.connected = true;
                                s.device_name = name.clone();
                                s.resolved_address = addr.clone();
                                s.message = format!("Connected to {name} ({})", protocol.short_name());
                                s.is_error = false;
                            }
                            connected = Some((p, ch));
                            Ok(())
                        }.await;

                        if let Err(err) = connect_res {
                            set_status(&status, err, true);
                        }
                    }

                    BleCommand::Disconnect => {
                        if let Some((p, _)) = connected.take() {
                            let _ = p.disconnect().await;
                        }
                        last_rgb = None;
                        if let Ok(mut s) = status.lock() {
                            s.connected = false;
                            s.testing = false;
                            s.override_rgb = None;
                            s.tx_fps = 0;
                            s.message = "Disconnected".into();
                            s.is_error = false;
                        }
                    }

                    BleCommand::Power(on) => {
                        power_on = on;
                        if let Some((ref p, ref ch)) = connected {
                            if let Err(err) = write_frame(p, ch, &build_power_packet(on)).await {
                                set_status(&status, err, true);
                            } else {
                                last_write = Instant::now();
                                if on {
                                    last_rgb = None;
                                }
                            }
                        }
                    }

                    BleCommand::SetProtocol { protocol: pmode, scale_255: s255 } => {
                        protocol = pmode;
                        last_rgb = None;
                        if let Some((ref p, ref ch)) = connected {
                            let _ = write_frame(p, ch, &build_brightness_packet(100, s255)).await;
                            last_write = Instant::now();
                        }
                        if let Ok(mut s) = status.lock() {
                            if s.connected {
                                s.message = format!("Connected to {} ({})", s.device_name, protocol.short_name());
                                s.is_error = false;
                            }
                        }
                    }

                    BleCommand::TestSequence { protocol: pmode, scale_255: s255 } => {
                        protocol = pmode;
                        if let Some((ref p, ref ch)) = connected {
                            if let Ok(mut s) = status.lock() {
                                s.testing = true;
                            }
                            let steps = [
                                ("RED", [255, 0, 0]),
                                ("GREEN", [0, 255, 0]),
                                ("BLUE", [0, 0, 255]),
                                ("SYNC #F028FA", DEFAULT_SYNC_RGB),
                            ];
                            let _ = write_frame(p, ch, &build_power_packet(true)).await;
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            let _ = write_frame(p, ch, &build_brightness_packet(100, s255)).await;
                            for (label, rgb) in steps {
                                if let Ok(mut s) = status.lock() {
                                    s.override_rgb = Some(rgb);
                                    s.message = format!("Testing {} → {label}", protocol.short_name());
                                    s.is_error = false;
                                }
                                let _ = write_frame(p, ch, &build_color_packet(rgb, protocol)).await;
                                last_write = Instant::now();
                                last_rgb = Some(rgb);
                                tokio::time::sleep(Duration::from_millis(650)).await;
                            }
                            if let Ok(mut s) = status.lock() {
                                s.testing = false;
                                s.override_rgb = None;
                                s.message = format!(
                                    "Test done ({}) — if colors didn't change, try another protocol.",
                                    protocol.short_name()
                                );
                                s.is_error = false;
                            }
                        } else {
                            set_status(&status, "Connect to the strip first, then click Test.", true);
                        }
                    }
                }
            }

            _ = frame_notify.notified() => {
                let maybe_rgb = latest_frame.lock().ok().and_then(|mut s| s.take());
                let Some(rgb) = maybe_rgb else { continue; };
                if !power_on || last_rgb == Some(rgb) {
                    continue;
                }
                if let Some((ref p, ref ch)) = connected {
                    if let Err(err) = write_frame(p, ch, &build_color_packet(rgb, protocol)).await {
                        set_status(&status, format!("BLE disconnected: {err}"), true);
                        connected = None;
                        if let Ok(mut s) = status.lock() {
                            s.connected = false;
                            s.tx_fps = 0;
                        }
                    } else {
                        last_rgb = Some(rgb);
                        last_write = Instant::now();
                        tx_count = tx_count.saturating_add(1);
                    }
                }
            }

            _ = ka_tick.tick() => {
                if tx_window_start.elapsed() >= Duration::from_secs(1) {
                    let fps = tx_count;
                    tx_count = 0;
                    tx_window_start = Instant::now();
                    if let Ok(mut s) = status.lock() {
                        s.tx_fps = fps;
                    }
                }
                if let Some((ref p, ref ch)) = connected {
                    if !p.is_connected().await.unwrap_or(false) {
                        connected = None;
                        if let Ok(mut s) = status.lock() {
                            s.connected = false;
                            s.tx_fps = 0;
                            s.message = "BLE link dropped — click Scan & Connect".into();
                            s.is_error = true;
                        }
                        continue;
                    }
                    if last_write.elapsed() >= Duration::from_millis(KEEPALIVE_INTERVAL_MS) {
                        let _ = write_frame(p, ch, &build_keepalive_packet()).await;
                        last_write = Instant::now();
                    }
                }
            }
        }
    }

    if let Some((p, _)) = connected.take() {
        let _ = p.disconnect().await;
    }
}
