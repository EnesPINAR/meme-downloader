use crate::downloader::{execute_download, DownloadOutcome};
use crate::parser::{parse_message_lines, TimeRangeInput};
use reqwest::blocking::{multipart, Client};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_job_id() -> u64 {
    NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    BotStarted(String),
    BotError(String),
    BotStopped,
    ChatDetected(i64),
    UpdateIdChanged(i64),
    JobStarted {
        id: u64,
        source: String,
        url: String,
        range_label: String,
    },
    JobFinished {
        id: u64,
        outcome: DownloadOutcome,
    },
}

#[derive(Debug, Deserialize)]
struct TgResponse<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TgUser {
    username: Option<String>,
    first_name: String,
}

#[derive(Debug, Deserialize)]
struct TgUpdate {
    update_id: i64,
    message: Option<TgMessage>,
}

#[derive(Debug, Deserialize)]
struct TgMessage {
    chat: TgChat,
    text: Option<String>,
    caption: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TgChat {
    id: i64,
}

fn build_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {e}"))
}

pub fn verify_token(token: &str) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Bot Token boş olamaz.".to_string());
    }
    let client = build_client()?;
    let url = format!("https://api.telegram.org/bot{token}/getMe");
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| format!("Telegram bağlantı hatası: {e}"))?;

    let body: TgResponse<TgUser> = resp
        .json()
        .map_err(|e| format!("Telegram yanıtı okunamadı: {e}"))?;

    if !body.ok {
        return Err(body
            .description
            .unwrap_or_else(|| "Geçersiz Bot Token.".to_string()));
    }

    let user = body.result.ok_or("Bot bilgisi alınamadı.")?;
    Ok(user
        .username
        .map(|u| format!("@{u}"))
        .unwrap_or(user.first_name))
}

fn send_telegram_message(client: &Client, token: &str, chat_id: i64, text: &str) {
    let url = format!("https://api.telegram.org/bot{token}/sendMessage");
    let payload = serde_json::json!({
        "chat_id": chat_id,
        "text": text,
        "disable_web_page_preview": true
    });
    let _ = client.post(&url).json(&payload).send();
}

const MAX_TELEGRAM_FILE_BYTES: u64 = 50 * 1024 * 1024;

fn build_upload_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("Yükleme istemcisi oluşturulamadı: {e}"))
}

fn send_telegram_video(
    client: &Client,
    token: &str,
    chat_id: i64,
    file_path: &Path,
    caption: &str,
) -> Result<(), String> {
    let meta = std::fs::metadata(file_path)
        .map_err(|e| format!("Video dosyası okunamadı: {e}"))?;
    let size = meta.len();
    if size > MAX_TELEGRAM_FILE_BYTES {
        return Err(format!(
            "Dosya 50 MB Telegram sınırını aşıyor ({:.1} MB). Video yalnızca bilgisayarda saklandı.",
            size as f64 / (1024.0 * 1024.0)
        ));
    }

    let safe_caption: String = caption.chars().take(1000).collect();
    let form = multipart::Form::new()
        .text("chat_id", chat_id.to_string())
        .text("caption", safe_caption)
        .text("supports_streaming", "true")
        .file("video", file_path)
        .map_err(|e| format!("Video dosyası eklenemedi: {e}"))?;

    let url = format!("https://api.telegram.org/bot{token}/sendVideo");
    let resp = client
        .post(&url)
        .multipart(form)
        .send()
        .map_err(|e| format!("Telegram video yükleme hatası: {e}"))?;

    let body: TgResponse<serde_json::Value> = resp
        .json()
        .map_err(|e| format!("Telegram video yanıtı okunamadı: {e}"))?;

    if !body.ok {
        return Err(body
            .description
            .unwrap_or_else(|| "Video Telegram'a gönderilemedi.".to_string()));
    }

    Ok(())
}

pub fn format_range_label(range: &TimeRangeInput) -> String {
    match range {
        TimeRangeInput::None => "Tamamı (≤40 sn)".to_string(),
        TimeRangeInput::Valid {
            start_label,
            end_label,
            ..
        } => format!("{start_label} - {end_label}"),
        TimeRangeInput::Invalid(reason) => format!("Hatalı parametre: {reason}"),
    }
}

pub fn start_polling(
    token: String,
    allowed_chat_id: String,
    download_dir: PathBuf,
    initial_offset: i64,
    send_video_to_telegram: bool,
    delete_after_telegram_send: bool,
    stop_flag: Arc<AtomicBool>,
    tx: Sender<UiEvent>,
    ctx: eframe::egui::Context,
) {
    std::thread::spawn(move || {
        let bot_name = match verify_token(&token) {
            Ok(name) => name,
            Err(err) => {
                let _ = tx.send(UiEvent::BotError(err));
                let _ = tx.send(UiEvent::BotStopped);
                ctx.request_repaint();
                return;
            }
        };

        let _ = tx.send(UiEvent::BotStarted(bot_name));
        ctx.request_repaint();

        let client = match build_client() {
            Ok(c) => c,
            Err(err) => {
                let _ = tx.send(UiEvent::BotError(err));
                let _ = tx.send(UiEvent::BotStopped);
                ctx.request_repaint();
                return;
            }
        };
        let upload_client = build_upload_client().unwrap_or_else(|_| client.clone());

        let allowed_id: Option<i64> = allowed_chat_id.trim().parse::<i64>().ok();
        let mut offset = if initial_offset > 0 {
            initial_offset + 1
        } else {
            0
        };

        while !stop_flag.load(Ordering::Relaxed) {
            let url = format!(
                "https://api.telegram.org/bot{}/getUpdates?offset={}&timeout=15",
                token.trim(),
                offset
            );

            let resp = match client.get(&url).send() {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(UiEvent::BotError(format!("Bağlantı hatası: {e}")));
                    ctx.request_repaint();
                    std::thread::sleep(Duration::from_secs(3));
                    continue;
                }
            };

            let parsed: TgResponse<Vec<TgUpdate>> = match resp.json() {
                Ok(p) => p,
                Err(e) => {
                    let _ = tx.send(UiEvent::BotError(format!("Yanıt okunamadı: {e}")));
                    ctx.request_repaint();
                    std::thread::sleep(Duration::from_secs(3));
                    continue;
                }
            };

            if !parsed.ok {
                let desc = parsed
                    .description
                    .unwrap_or_else(|| "Telegram API hatası".to_string());
                let _ = tx.send(UiEvent::BotError(desc));
                ctx.request_repaint();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }

            if let Some(updates) = parsed.result {
                for update in updates {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }

                    offset = update.update_id + 1;
                    let _ = tx.send(UiEvent::UpdateIdChanged(update.update_id));

                    let Some(msg) = update.message else {
                        continue;
                    };

                    let chat_id = msg.chat.id;
                    let _ = tx.send(UiEvent::ChatDetected(chat_id));

                    if let Some(allowed) = allowed_id {
                        if chat_id != allowed {
                            send_telegram_message(
                                &client,
                                token.trim(),
                                chat_id,
                                "Bu bot yalnızca yetkili sohbet ID'si için ayarlanmıştır.",
                            );
                            continue;
                        }
                    }

                    let text = msg.text.or(msg.caption).unwrap_or_default();
                    let requests = parse_message_lines(&text);
                    if requests.is_empty() {
                        continue;
                    }

                    for req in requests {
                        if stop_flag.load(Ordering::Relaxed) {
                            break;
                        }

                        let job_id = next_job_id();
                        let _ = tx.send(UiEvent::JobStarted {
                            id: job_id,
                            source: "Telegram".to_string(),
                            url: req.url.clone(),
                            range_label: format_range_label(&req.time_range),
                        });
                        ctx.request_repaint();

                        let mut outcome = execute_download(&req, &download_dir);
                        let mut sent_as_video = false;

                        if let DownloadOutcome::Success {
                            title,
                            message,
                            warning,
                            file_path,
                        } = &mut outcome
                        {
                            let caption = if let Some(w) = warning {
                                format!("⚠️ {title}\n{w}\n{message}")
                            } else {
                                format!("✅ {title}\n{message}")
                            };

                            if send_video_to_telegram {
                                if let Some(path) = file_path.as_ref() {
                                    match send_telegram_video(
                                        &upload_client,
                                        token.trim(),
                                        chat_id,
                                        path,
                                        &caption,
                                    ) {
                                        Ok(()) => {
                                            sent_as_video = true;
                                            if delete_after_telegram_send {
                                                let _ = std::fs::remove_file(path);
                                                message.push_str(
                                                    " Telegram'a gönderildi ve bilgisayardan silindi.",
                                                );
                                            } else {
                                                message.push_str(" Telegram'a gönderildi.");
                                            }
                                        }
                                        Err(err) => {
                                            let fallback = format!(
                                                "{caption}\n⚠️ Video gönderilemedi: {err}"
                                            );
                                            send_telegram_message(
                                                &client,
                                                token.trim(),
                                                chat_id,
                                                &fallback,
                                            );
                                            sent_as_video = true;
                                            message.push_str(&format!(
                                                " (Telegram'a gönderilemedi: {err})"
                                            ));
                                        }
                                    }
                                } else {
                                    message.push_str(
                                        " (Video dosyası diskte bulunamadı, Telegram'a gönderilemedi.)",
                                    );
                                }
                            }
                        }

                        if !sent_as_video {
                            let reply = match &outcome {
                                DownloadOutcome::Success {
                                    title,
                                    message,
                                    warning,
                                    ..
                                } => {
                                    if let Some(w) = warning {
                                        format!("⚠️ {title}\n{w}\n{message}")
                                    } else {
                                        format!("✅ {title}\n{message}")
                                    }
                                }
                                DownloadOutcome::Cancelled { title, reason } => {
                                    if let Some(t) = title {
                                        format!("❌ İptal edildi: {t}\nSebep: {reason}")
                                    } else {
                                        format!("❌ İptal edildi\nSebep: {reason}")
                                    }
                                }
                                DownloadOutcome::Error { message } => {
                                    format!("❌ Hata: {message}")
                                }
                            };

                            send_telegram_message(&client, token.trim(), chat_id, &reply);
                        }

                        let _ = tx.send(UiEvent::JobFinished {
                            id: job_id,
                            outcome,
                        });
                        ctx.request_repaint();
                    }
                }
            }
        }

        let _ = tx.send(UiEvent::BotStopped);
        ctx.request_repaint();
    });
}
