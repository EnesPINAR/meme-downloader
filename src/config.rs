use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub bot_token: String,
    pub allowed_chat_id: String,
    pub download_dir: String,
    pub last_update_id: i64,
    pub auto_start_bot: bool,
    pub send_video_to_telegram: bool,
    pub delete_after_telegram_send: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bot_token: String::new(),
            allowed_chat_id: String::new(),
            download_dir: r"C:\Users\Enes\Desktop\meme-downloader\downloads".to_string(),
            last_update_id: 0,
            auto_start_bot: false,
            send_video_to_telegram: true,
            delete_after_telegram_send: false,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        PathBuf::from("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&content) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Ayarlar serileştirilemedi: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("Ayarlar kaydedilemedi: {e}"))
    }
}
