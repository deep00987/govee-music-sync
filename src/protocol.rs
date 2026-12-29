//! Govee H6178 / H617x BLE packet protocol (20-byte XOR-checksummed frames).

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Standard Govee BLE control GATT service UUID.
pub const GOVEE_SERVICE_UUID: Uuid = Uuid::from_u128(0x00010203_0405_0607_0809_0a0b0c0d1910);

/// Standard Govee BLE Write-Without-Response characteristic UUID.
pub const GOVEE_WRITE_CHAR_UUID: Uuid = Uuid::from_u128(0x00010203_0405_0607_0809_0a0b0c0d2b11);

/// Common advertised name prefixes across Govee firmware revisions.
pub const GOVEE_NAME_PREFIXES: &[&str] = &[
    "Govee_H6178",
    "ihoment_H6178",
    "GBK_H6178",
    "Govee_H617",
    "Govee_",
    "ihoment_",
    "GBK_",
];

/// Govee H617x controllers drop idle BLE connections after ~10 seconds.
pub const KEEPALIVE_INTERVAL_MS: u64 = 2000;

/// Supported whole-strip RGB packet opcodes for Govee H617x firmware revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolMode {
    /// Standard plain RGB opcode: `33 05 02 R G B 00..00 [XOR]`
    #[default]
    Rgb,
    /// Extended/segmented opcode required by newer H617A/H617E firmware:
    /// `33 05 15 01 R G B 00 00 00 00 00 FF 7F 00..00 [XOR]`
    RgbSeg,
    /// Alternate plain RGB opcode used on older hardware: `33 05 0D R G B 00..00 [XOR]`
    RgbLegacy,
}

impl ProtocolMode {
    pub const ALL: &'static [ProtocolMode] = &[
        ProtocolMode::Rgb,
        ProtocolMode::RgbSeg,
        ProtocolMode::RgbLegacy,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProtocolMode::Rgb => "rgb (Standard H6178)",
            ProtocolMode::RgbSeg => "rgb_seg (Newer H617x)",
            ProtocolMode::RgbLegacy => "rgb_legacy (0x0D)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            ProtocolMode::Rgb => "rgb",
            ProtocolMode::RgbSeg => "rgb_seg",
            ProtocolMode::RgbLegacy => "rgb_legacy",
        }
    }
}

/// Pad payload to 19 bytes and append the 1-byte XOR checksum (20 bytes total).
pub fn sign_packet(payload: &[u8]) -> [u8; 20] {
    assert!(
        payload.len() <= 19,
        "Govee BLE payload must be <= 19 bytes, got {}",
        payload.len()
    );
    let mut buf = [0u8; 20];
    buf[..payload.len()].copy_from_slice(payload);
    let mut checksum = 0u8;
    for &b in &buf[..19] {
        checksum ^= b;
    }
    buf[19] = checksum;
    buf
}

/// Power ON (`33 01 01 ... 33`) or OFF (`33 01 00 ... 32`).
pub fn build_power_packet(on: bool) -> [u8; 20] {
    sign_packet(&[0x33, 0x01, u8::from(on)])
}

/// Heartbeat / power-query keep-alive packet (`AA 01 ... AB`).
pub fn build_keepalive_packet() -> [u8; 20] {
    sign_packet(&[0xAA, 0x01])
}

/// Master brightness packet.
/// Modern Govee firmware expects 0..=100 (`0x00..=0x64`); older firmware uses 0..=255.
pub fn build_brightness_packet(percent: u8, scale_255: bool) -> [u8; 20] {
    let p = percent.min(100);
    let val = if scale_255 {
        ((p as f32 * 255.0) / 100.0).round() as u8
    } else {
        p
    };
    sign_packet(&[0x33, 0x04, val])
}

/// Whole-strip RGB color packet for the selected protocol mode.
pub fn build_color_packet(rgb: [u8; 3], mode: ProtocolMode) -> [u8; 20] {
    let [r, g, b] = rgb;
    match mode {
        ProtocolMode::Rgb => sign_packet(&[0x33, 0x05, 0x02, r, g, b]),
        ProtocolMode::RgbSeg => sign_packet(&[
            0x33, 0x05, 0x15, 0x01, r, g, b, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x7F,
        ]),
        ProtocolMode::RgbLegacy => sign_packet(&[0x33, 0x05, 0x0D, r, g, b]),
    }
}

/// Apply per-channel tint calibration gains and master brightness scalar.
pub fn apply_calibration(rgb: [u8; 3], gains: [f32; 3], brightness: f32) -> [u8; 3] {
    let br = brightness.clamp(0.0, 1.0);
    [
        (rgb[0] as f32 * gains[0].max(0.0) * br).round().clamp(0.0, 255.0) as u8,
        (rgb[1] as f32 * gains[1].max(0.0) * br).round().clamp(0.0, 255.0) as u8,
        (rgb[2] as f32 * gains[2].max(0.0) * br).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Format an RGB triplet as uppercase `#RRGGBB`.
pub fn rgb_to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

/// Parse `#RRGGBB` or `RRGGBB` into `[r, g, b]`.
pub fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let t = s.trim().trim_start_matches('#');
    if t.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&t[0..2], 16).ok()?;
    let g = u8::from_str_radix(&t[2..4], 16).ok()?;
    let b = u8::from_str_radix(&t[4..6], 16).ok()?;
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xor19(pkt: &[u8; 20]) -> u8 {
        pkt[..19].iter().fold(0u8, |acc, &x| acc ^ x)
    }

    #[test]
    fn power_frames_match_hardware_spec() {
        let on = build_power_packet(true);
        assert_eq!(&on[..3], &[0x33, 0x01, 0x01]);
        assert_eq!(on[19], 0x33);

        let off = build_power_packet(false);
        assert_eq!(&off[..3], &[0x33, 0x01, 0x00]);
        assert_eq!(off[19], 0x32);
    }

    #[test]
    fn keepalive_frame_exact() {
        let ka = build_keepalive_packet();
        assert_eq!(&ka[..2], &[0xAA, 0x01]);
        assert_eq!(ka[19], 0xAB);
    }

    #[test]
    fn brightness_frames_clamped_and_signed() {
        let b100 = build_brightness_packet(100, false);
        assert_eq!(&b100[..3], &[0x33, 0x04, 100]);
        assert_eq!(b100[19], xor19(&b100));

        let b255 = build_brightness_packet(100, true);
        assert_eq!(&b255[..3], &[0x33, 0x04, 255]);
        assert_eq!(b255[19], xor19(&b255));

        let b_over = build_brightness_packet(220, false);
        assert_eq!(b_over[2], 100);
    }

    #[test]
    fn all_color_opcodes_signed_correctly() {
        let sync = [240, 40, 250];
        let p_rgb = build_color_packet(sync, ProtocolMode::Rgb);
        assert_eq!(&p_rgb[..6], &[0x33, 0x05, 0x02, 240, 40, 250]);
        assert_eq!(p_rgb[19], xor19(&p_rgb));

        let p_seg = build_color_packet(sync, ProtocolMode::RgbSeg);
        assert_eq!(&p_seg[..7], &[0x33, 0x05, 0x15, 0x01, 240, 40, 250]);
        assert_eq!(&p_seg[12..14], &[0xFF, 0x7F]);
        assert_eq!(p_seg[19], xor19(&p_seg));

        let p_leg = build_color_packet(sync, ProtocolMode::RgbLegacy);
        assert_eq!(&p_leg[..6], &[0x33, 0x05, 0x0D, 240, 40, 250]);
        assert_eq!(p_leg[19], xor19(&p_leg));
    }

    #[test]
    fn calibration_and_hex_helpers() {
        assert_eq!(
            apply_calibration([240, 40, 250], [1.0, 0.5, 1.0], 0.5),
            [120, 10, 125]
        );
        assert_eq!(
            apply_calibration([240, 40, 250], [2.0, 1.0, 2.0], 1.0),
            [255, 40, 255]
        );
        assert_eq!(rgb_to_hex([240, 40, 250]), "#F028FA");
        assert_eq!(parse_hex_color("#f028fa"), Some([240, 40, 250]));
        assert_eq!(parse_hex_color("8C00FF"), Some([140, 0, 255]));
        assert_eq!(parse_hex_color("bad"), None);
    }
}
