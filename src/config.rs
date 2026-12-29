//! Persistent minimalist user configuration (`%APPDATA%\GoveeMusicSync\config.json`).

use crate::modes::{
    AppMode, ColorMode, MusicStyle, NormalStyle, DEFAULT_SYNC_RGB, PRESET_PALETTES,
};
use crate::protocol::ProtocolMode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    // Device & connection (preserved cleanly from v1/v2!)
    pub address: String,
    pub protocol_mode: ProtocolMode,
    pub scale_255: bool,
    pub auto_connect: bool,
    pub audio_device: String,
    pub fps: u32,
    pub gains: [f32; 3],

    // Top-level mode: Normal (non-music) vs Music
    pub app_mode: AppMode,

    // Normal mode settings
    pub normal_style: NormalStyle,
    pub normal_color_mode: ColorMode,
    pub normal_speed: f32,

    // Music mode settings
    pub music_style: MusicStyle,
    pub music_color_mode: ColorMode,
    pub sensitivity: f32,
    pub smoothness: f32,
    pub floor_glow: f32,

    // Shared color settings
    pub base_rgb: [u8; 3],
    pub palette_id: String,
    pub custom_palette: Vec<[u8; 3]>,
    pub max_brightness: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            address: String::new(),
            protocol_mode: ProtocolMode::Rgb,
            scale_255: false,
            auto_connect: true,
            audio_device: String::new(),
            fps: 28,
            gains: [1.0, 1.0, 1.0],
            app_mode: AppMode::Music,
            normal_style: NormalStyle::Solid,
            normal_color_mode: ColorMode::Single,
            normal_speed: 0.9,
            music_style: MusicStyle::Rhythm,
            music_color_mode: ColorMode::Palette,
            sensitivity: 1.25,
            smoothness: 0.30,
            floor_glow: 0.03,
            base_rgb: DEFAULT_SYNC_RGB,
            palette_id: PRESET_PALETTES[0].id.to_string(),
            custom_palette: PRESET_PALETTES[0].colors.to_vec(),
            max_brightness: 1.0,
        }
    }
}

impl AppConfig {
    pub fn path() -> PathBuf {
        #[cfg(target_os = "windows")]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                return PathBuf::from(appdata).join("GoveeMusicSync").join("config.json");
            }
        }
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg).join("GoveeMusicSync").join("config.json");
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".config")
                .join("GoveeMusicSync")
                .join("config.json");
        }
        PathBuf::from("config.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(&path, json);
        }
    }

    pub fn active_palette(&self) -> &[[u8; 3]] {
        if self.custom_palette.is_empty() {
            PRESET_PALETTES[0].colors
        } else {
            &self.custom_palette
        }
    }

    pub fn apply_preset_palette(&mut self, id: &str) {
        if let Some(pal) = PRESET_PALETTES.iter().find(|p| p.id == id) {
            self.palette_id = pal.id.to_string();
            self.custom_palette = pal.colors.to_vec();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v3_config_round_trips_and_v1_migrates() {
        let cfg = AppConfig {
            address: "AA:BB:CC:DD:EE:FF".into(),
            protocol_mode: ProtocolMode::RgbSeg,
            app_mode: AppMode::Normal,
            normal_style: NormalStyle::Aurora,
            music_style: MusicStyle::Pulse,
            music_color_mode: ColorMode::Gradient,
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).expect("serialize");
        let back: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.app_mode, AppMode::Normal);
        assert_eq!(back.normal_style, NormalStyle::Aurora);
        assert_eq!(back.music_color_mode, ColorMode::Gradient);

        // Older v1/v2 config retains device MAC, protocol, and RGB gains cleanly
        let old = r#"{"address":"11:22:33:44:55:66","protocol_mode":"rgb_seg","gains":[1.0,0.8,0.9]}"#;
        let migrated: AppConfig = serde_json::from_str(old).expect("migrate");
        assert_eq!(migrated.address, "11:22:33:44:55:66");
        assert_eq!(migrated.protocol_mode, ProtocolMode::RgbSeg);
        assert_eq!(migrated.gains, [1.0, 0.8, 0.9]);
        assert_eq!(migrated.app_mode, AppMode::Music);
    }
}
