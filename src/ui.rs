use crate::config::AppConfig;
use crate::downloader::{check_tools, execute_download, open_folder, DownloadOutcome, ToolStatus};
use crate::parser::{parse_message_lines, parse_time_range, ParsedRequest, TimeRangeInput};
use crate::telegram::{format_range_label, next_job_id, start_polling, UiEvent};
use chrono::Local;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
enum JobStatus {
    Running,
    Success,
    Warning,
    Cancelled,
    Error,
}

#[derive(Debug, Clone)]
struct JobEntry {
    id: u64,
    timestamp: String,
    source: String,
    url: String,
    title: Option<String>,
    range_label: String,
    status: JobStatus,
    message: String,
}

pub struct MemeDownloaderApp {
    config: AppConfig,
    tools: ToolStatus,

    // Manual form
    manual_url: String,
    manual_start: String,
    manual_end: String,

    // Telegram UI state
    show_token: bool,
    show_telegram_panel: bool,
    bot_running: bool,
    bot_username: Option<String>,
    bot_error: Option<String>,
    last_detected_chat_id: Option<i64>,
    bot_stop_flag: Option<Arc<AtomicBool>>,

    // Status message
    notice: Option<(String, bool)>,

    // History
    jobs: Vec<JobEntry>,

    // Channel
    tx: Sender<UiEvent>,
    rx: Receiver<UiEvent>,
}

impl MemeDownloaderApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let config = AppConfig::load();
        let tools = check_tools();
        let (tx, rx) = mpsc::channel();

        let mut app = Self {
            config,
            tools,
            manual_url: String::new(),
            manual_start: String::new(),
            manual_end: String::new(),
            show_token: false,
            show_telegram_panel: true,
            bot_running: false,
            bot_username: None,
            bot_error: None,
            last_detected_chat_id: None,
            bot_stop_flag: None,
            notice: None,
            jobs: Vec::new(),
            tx,
            rx,
        };

        if app.config.auto_start_bot && !app.config.bot_token.trim().is_empty() {
            app.start_bot(&cc.egui_ctx);
        }

        app
    }

    fn start_bot(&mut self, ctx: &egui::Context) {
        if self.bot_running {
            return;
        }
        if self.config.bot_token.trim().is_empty() {
            self.bot_error = Some("Lütfen önce Telegram Bot Token girin.".to_string());
            return;
        }

        self.bot_error = None;
        self.bot_running = true;
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.bot_stop_flag = Some(Arc::clone(&stop_flag));

        start_polling(
            self.config.bot_token.clone(),
            self.config.allowed_chat_id.clone(),
            PathBuf::from(&self.config.download_dir),
            self.config.last_update_id,
            self.config.send_video_to_telegram,
            self.config.delete_after_telegram_send,
            stop_flag,
            self.tx.clone(),
            ctx.clone(),
        );
    }

    fn stop_bot(&mut self) {
        if let Some(flag) = &self.bot_stop_flag {
            flag.store(true, Ordering::Relaxed);
        }
        self.bot_running = false;
        self.bot_username = None;
    }

    fn trigger_manual_download(&mut self, ctx: &egui::Context) {
        let input = self.manual_url.trim().to_string();
        if input.is_empty() {
            self.notice = Some(("Lütfen bir YouTube veya Shorts linki girin.".to_string(), true));
            return;
        }

        let has_manual_fields =
            !self.manual_start.trim().is_empty() || !self.manual_end.trim().is_empty();

        let requests: Vec<ParsedRequest> = if has_manual_fields {
            let parsed_lines = parse_message_lines(&input);
            let url = if let Some(first) = parsed_lines.into_iter().next() {
                first.url
            } else {
                input.clone()
            };
            let range = parse_time_range(&self.manual_start, &self.manual_end);
            vec![ParsedRequest {
                url,
                time_range: range,
            }]
        } else {
            let parsed = parse_message_lines(&input);
            if parsed.is_empty() {
                vec![ParsedRequest {
                    url: input,
                    time_range: TimeRangeInput::None,
                }]
            } else {
                parsed
            }
        };

        let download_dir = PathBuf::from(&self.config.download_dir);
        self.notice = None;

        for req in requests {
            let job_id = next_job_id();
            let _ = self.tx.send(UiEvent::JobStarted {
                id: job_id,
                source: "Manuel".to_string(),
                url: req.url.clone(),
                range_label: format_range_label(&req.time_range),
            });

            let tx = self.tx.clone();
            let dir = download_dir.clone();
            let ctx_clone = ctx.clone();

            std::thread::spawn(move || {
                let outcome = execute_download(&req, &dir);
                let _ = tx.send(UiEvent::JobFinished {
                    id: job_id,
                    outcome,
                });
                ctx_clone.request_repaint();
            });
        }

        self.manual_url.clear();
        self.manual_start.clear();
        self.manual_end.clear();
    }

    fn process_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UiEvent::BotStarted(name) => {
                    self.bot_running = true;
                    self.bot_username = Some(name);
                    self.bot_error = None;
                }
                UiEvent::BotError(err) => {
                    self.bot_error = Some(err);
                }
                UiEvent::BotStopped => {
                    self.bot_running = false;
                    self.bot_username = None;
                }
                UiEvent::ChatDetected(chat_id) => {
                    self.last_detected_chat_id = Some(chat_id);
                }
                UiEvent::UpdateIdChanged(id) => {
                    if id > self.config.last_update_id {
                        self.config.last_update_id = id;
                        let _ = self.config.save();
                    }
                }
                UiEvent::JobStarted {
                    id,
                    source,
                    url,
                    range_label,
                } => {
                    self.jobs.insert(
                        0,
                        JobEntry {
                            id,
                            timestamp: Local::now().format("%H:%M:%S").to_string(),
                            source,
                            url,
                            title: None,
                            range_label,
                            status: JobStatus::Running,
                            message: "Video bilgisi alınıyor ve işleniyor...".to_string(),
                        },
                    );
                }
                UiEvent::JobFinished { id, outcome } => {
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                        match outcome {
                            DownloadOutcome::Success {
                                title,
                                message,
                                warning,
                                ..
                            } => {
                                job.title = Some(title);
                                if let Some(w) = warning {
                                    job.status = JobStatus::Warning;
                                    job.message = format!("{w} {message}");
                                } else {
                                    job.status = JobStatus::Success;
                                    job.message = message;
                                }
                            }
                            DownloadOutcome::Cancelled { title, reason } => {
                                job.title = title;
                                job.status = JobStatus::Cancelled;
                                job.message = reason;
                            }
                            DownloadOutcome::Error { message } => {
                                job.status = JobStatus::Error;
                                job.message = message;
                            }
                        }
                    }
                }
            }
        }
    }
}

impl eframe::App for MemeDownloaderApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events();

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("Meme Downloader");
                ui.add_space(12.0);

                let ytdlp_color = if self.tools.ytdlp {
                    egui::Color32::from_rgb(80, 200, 120)
                } else {
                    egui::Color32::from_rgb(235, 90, 90)
                };
                ui.colored_label(
                    ytdlp_color,
                    if self.tools.ytdlp {
                        "● yt-dlp hazır"
                    } else {
                        "● yt-dlp eksik"
                    },
                );

                let ffmpeg_color = if self.tools.ffmpeg {
                    egui::Color32::from_rgb(80, 200, 120)
                } else {
                    egui::Color32::from_rgb(235, 90, 90)
                };
                ui.colored_label(
                    ffmpeg_color,
                    if self.tools.ffmpeg {
                        "● ffmpeg hazır"
                    } else {
                        "● ffmpeg eksik"
                    },
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.bot_running {
                        let label = self
                            .bot_username
                            .as_deref()
                            .map(|u| format!("● Bot Aktif ({u})"))
                            .unwrap_or_else(|| "● Bot Aktif".to_string());
                        ui.colored_label(egui::Color32::from_rgb(80, 200, 120), label);
                    } else {
                        ui.colored_label(egui::Color32::GRAY, "● Bot Durduruldu");
                    }
                });
            });
            ui.add_space(6.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            // Manual Download Card
            egui::Frame::group(ui.style())
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.strong("Manuel Video İndirme");
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        ui.label("Video Linki:");
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.manual_url)
                                .desired_width(ui.available_width() - 10.0)
                                .hint_text("https://youtu.be/... veya Shorts linki (isterseniz yanına (12.30 - 13.00) yazabilirsiniz)"),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            self.trigger_manual_download(ctx);
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Başlangıç (opsiyonel):");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.manual_start)
                                .desired_width(90.0)
                                .hint_text("12.30"),
                        );
                        ui.add_space(10.0);
                        ui.label("Bitiş (opsiyonel):");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.manual_end)
                                .desired_width(90.0)
                                .hint_text("13.00"),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("  İndir  ").clicked() {
                                self.trigger_manual_download(ctx);
                            }
                        });
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("İndirme Klasörü:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.download_dir)
                                .desired_width(ui.available_width() - 185.0),
                        );
                        if ui.button("Klasör Seç").clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                self.config.download_dir = folder.to_string_lossy().to_string();
                                let _ = self.config.save();
                            }
                        }
                        if ui.button("Klasörü Aç").clicked() {
                            open_folder(&PathBuf::from(&self.config.download_dir));
                        }
                    });

                    if let Some((msg, is_err)) = &self.notice {
                        ui.add_space(4.0);
                        let color = if *is_err {
                            egui::Color32::from_rgb(235, 100, 100)
                        } else {
                            egui::Color32::from_rgb(100, 210, 140)
                        };
                        ui.colored_label(color, msg);
                    }
                });

            ui.add_space(8.0);

            // Telegram Bot Card
            egui::Frame::group(ui.style())
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let toggle_label = if self.show_telegram_panel {
                            "▼ Telegram Botu Ayarları"
                        } else {
                            "▶ Telegram Botu Ayarları"
                        };
                        if ui.button(toggle_label).clicked() {
                            self.show_telegram_panel = !self.show_telegram_panel;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.bot_running {
                                if ui.button("Botu Durdur").clicked() {
                                    self.stop_bot();
                                }
                            } else if ui.button("Botu Başlat").clicked() {
                                let _ = self.config.save();
                                self.start_bot(ctx);
                            }

                            if ui.button("Ayarları Kaydet").clicked() {
                                match self.config.save() {
                                    Ok(()) => {
                                        self.notice = Some((
                                            "Ayarlar kaydedildi.".to_string(),
                                            false,
                                        ));
                                    }
                                    Err(e) => {
                                        self.notice = Some((e, true));
                                    }
                                }
                            }
                        });
                    });

                    if self.show_telegram_panel {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label("Bot Token:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.config.bot_token)
                                    .password(!self.show_token)
                                    .desired_width(ui.available_width() - 100.0)
                                    .hint_text("@BotFather'dan alınan token"),
                            );
                            if ui
                                .button(if self.show_token { "Gizle" } else { "Göster" })
                                .clicked()
                            {
                                self.show_token = !self.show_token;
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("İzinli Chat ID (opsiyonel):");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.config.allowed_chat_id)
                                    .desired_width(150.0)
                                    .hint_text("Boş = herkes"),
                            );
                            if let Some(cid) = self.last_detected_chat_id {
                                ui.label(format!("Son algılanan ID: {cid}"));
                                if ui.button("Kullan").clicked() {
                                    self.config.allowed_chat_id = cid.to_string();
                                    let _ = self.config.save();
                                }
                            }
                            ui.checkbox(&mut self.config.auto_start_bot, "Açılışta başlat");
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.checkbox(
                                &mut self.config.send_video_to_telegram,
                                "Videoyu Telegram'a geri gönder",
                            );
                            ui.add_enabled(
                                self.config.send_video_to_telegram,
                                egui::Checkbox::new(
                                    &mut self.config.delete_after_telegram_send,
                                    "Gönderdikten sonra bilgisayardan sil",
                                ),
                            );
                        });

                        if let Some(err) = &self.bot_error {
                            ui.add_space(4.0);
                            ui.colored_label(
                                egui::Color32::from_rgb(235, 100, 100),
                                format!("Bot hatası: {err}"),
                            );
                        }

                        ui.add_space(4.0);
                        ui.small("İpucu: Telegram'da @BotFather ile /newbot oluşturup token'ı yapıştırın. Telefondan YouTube -> Paylaş -> Telegram ile bota link (+ varsa (12.30 - 13.00)) gönderebilirsiniz.");
                    }
                });

            ui.add_space(8.0);

            // History Header
            ui.horizontal(|ui| {
                ui.strong(format!("İşlem Geçmişi ({})", self.jobs.len()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Geçmişi Temizle").clicked() {
                        self.jobs.clear();
                    }
                });
            });
            ui.separator();

            // History List
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.jobs.is_empty() {
                        ui.add_space(20.0);
                        ui.centered_and_justified(|ui| {
                            ui.weak("Henüz bir indirme işlemi yok. Yukarıdan manuel link ekleyin veya Telegram botunu başlatın.");
                        });
                        return;
                    }

                    for job in &self.jobs {
                        egui::Frame::group(ui.style())
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (badge, color) = match job.status {
                                        JobStatus::Running => (
                                            "⏳ İndiriliyor",
                                            egui::Color32::from_rgb(100, 180, 255),
                                        ),
                                        JobStatus::Success => (
                                            "✅ İndirildi",
                                            egui::Color32::from_rgb(80, 200, 120),
                                        ),
                                        JobStatus::Warning => (
                                            "⚠ Uyarı",
                                            egui::Color32::from_rgb(240, 190, 70),
                                        ),
                                        JobStatus::Cancelled => (
                                            "❌ İptal",
                                            egui::Color32::from_rgb(235, 120, 90),
                                        ),
                                        JobStatus::Error => (
                                            "❌ Hata",
                                            egui::Color32::from_rgb(235, 80, 80),
                                        ),
                                    };

                                    ui.colored_label(color, badge);
                                    ui.weak(format!("[{}] [{}]", job.timestamp, job.source));
                                    ui.weak(format!("Aralık: {}", job.range_label));
                                });

                                if let Some(title) = &job.title {
                                    ui.strong(title);
                                }
                                ui.small(&job.url);
                                ui.label(&job.message);
                            });
                        ui.add_space(4.0);
                    }
                });
        });
    }
}
