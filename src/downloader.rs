use crate::parser::{decide_download, DownloadDecision, ParsedRequest};
use serde::Deserialize;
use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn create_hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ToolStatus {
    pub ytdlp: bool,
    pub ffmpeg: bool,
}

pub fn check_tools() -> ToolStatus {
    let ytdlp = create_hidden_command("yt-dlp")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let ffmpeg = create_hidden_command("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    ToolStatus { ytdlp, ffmpeg }
}

#[derive(Debug, Deserialize)]
struct YtDlpJson {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    duration: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct VideoMetadata {
    pub id: String,
    pub title: String,
    pub duration: f64,
}

#[derive(Debug, Clone)]
pub enum DownloadOutcome {
    Success {
        title: String,
        message: String,
        warning: Option<String>,
    },
    Cancelled {
        title: Option<String>,
        reason: String,
    },
    Error {
        message: String,
    },
}

pub fn fetch_metadata(url: &str) -> Result<VideoMetadata, String> {
    let output = create_hidden_command("yt-dlp")
        .args(["--dump-single-json", "--no-download", "--no-playlist", url])
        .output()
        .map_err(|e| format!("yt-dlp çalıştırılamadı: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let summary = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("Bilinmeyen yt-dlp hatası");
        return Err(format!("Video bilgisi alınamadı: {summary}"));
    }

    let parsed: YtDlpJson = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Video JSON verisi okunamadı: {e}"))?;

    let duration = parsed
        .duration
        .ok_or_else(|| "Video süresi bilgisi alınamadı (canlı yayın olabilir).".to_string())?;

    let title = if parsed.title.trim().is_empty() {
        parsed.id.clone()
    } else {
        parsed.title
    };

    Ok(VideoMetadata {
        id: parsed.id,
        title,
        duration,
    })
}

fn sanitize_range_label(start_label: &str, end_label: &str) -> String {
    let s = start_label.replace(':', ".");
    let e = end_label.replace(':', ".");
    format!("{s}-{e}")
}

pub fn execute_download(req: &ParsedRequest, download_dir: &Path) -> DownloadOutcome {
    if let Err(e) = fs::create_dir_all(download_dir) {
        return DownloadOutcome::Error {
            message: format!("İndirme klasörü oluşturulamadı: {e}"),
        };
    }

    let meta = match fetch_metadata(&req.url) {
        Ok(m) => m,
        Err(err) => return DownloadOutcome::Error { message: err },
    };

    match decide_download(meta.duration, &req.time_range) {
        DownloadDecision::Cancel(reason) => DownloadOutcome::Cancelled {
            title: Some(meta.title),
            reason,
        },
        DownloadDecision::DownloadFull { warning } => {
            let template = download_dir
                .join("%(title).80s [%(id)s].%(ext)s")
                .to_string_lossy()
                .to_string();

            let output = create_hidden_command("yt-dlp")
                .args([
                    "-f",
                    "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
                    "--merge-output-format",
                    "mp4",
                    "--no-playlist",
                    "-o",
                    &template,
                    &req.url,
                ])
                .output();

            match output {
                Ok(o) if o.status.success() => DownloadOutcome::Success {
                    title: meta.title,
                    message: format!("Videonun tamamı indirildi ({:.1} sn).", meta.duration),
                    warning,
                },
                Ok(o) => {
                    let stderr = String::from_utf8_lossy(&o.stderr);
                    let summary = stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("İndirme başarısız");
                    DownloadOutcome::Error {
                        message: format!("İndirme hatası: {summary}"),
                    }
                }
                Err(e) => DownloadOutcome::Error {
                    message: format!("yt-dlp çalıştırılamadı: {e}"),
                },
            }
        }
        DownloadDecision::DownloadTrimmed {
            start,
            end,
            start_label,
            end_label,
        } => {
            let safe_range = sanitize_range_label(&start_label, &end_label);
            let section = format!("*{start:.3}-{end:.3}");
            let template = download_dir
                .join(format!("%(title).60s [%(id)s]_{safe_range}.%(ext)s"))
                .to_string_lossy()
                .to_string();

            let output = create_hidden_command("yt-dlp")
                .args([
                    "--download-sections",
                    &section,
                    "--force-keyframes-at-cuts",
                    "-f",
                    "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
                    "--merge-output-format",
                    "mp4",
                    "--no-playlist",
                    "-o",
                    &template,
                    &req.url,
                ])
                .output();

            match output {
                Ok(o) if o.status.success() => DownloadOutcome::Success {
                    title: meta.title,
                    message: format!("{start_label} - {end_label} aralığı indirildi."),
                    warning: None,
                },
                Ok(o) => {
                    let stderr = String::from_utf8_lossy(&o.stderr);
                    let summary = stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("Kırpılmış indirme başarısız");
                    DownloadOutcome::Error {
                        message: format!("İndirme hatası: {summary}"),
                    }
                }
                Err(e) => DownloadOutcome::Error {
                    message: format!("yt-dlp çalıştırılamadı: {e}"),
                },
            }
        }
    }
}

pub fn open_folder(dir: &Path) {
    let _ = fs::create_dir_all(dir);
    #[cfg(windows)]
    {
        let _ = Command::new("explorer").arg(dir).spawn();
    }
}
