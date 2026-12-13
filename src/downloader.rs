use crate::parser::{decide_download, DownloadDecision, ParsedRequest};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn create_hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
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
        file_path: Option<PathBuf>,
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

fn extract_printed_path(stdout: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(stdout);
    let last_line = text.lines().rev().find(|l| !l.trim().is_empty())?.trim();
    let path = PathBuf::from(last_line);
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

fn find_downloaded_file(
    download_dir: &Path,
    video_id: &str,
    range_suffix: Option<&str>,
) -> Option<PathBuf> {
    if video_id.trim().is_empty() {
        return None;
    }
    let id_tag = format!("[{video_id}]");
    let entries = fs::read_dir(download_dir).ok()?;

    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut fallback: Option<PathBuf> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "part" | "ytdl" | "temp") {
            continue;
        }

        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.contains(&id_tag) {
            continue;
        }
        if let Some(suffix) = range_suffix {
            if !name.contains(suffix) {
                continue;
            }
        }

        if fallback.is_none() {
            fallback = Some(path.clone());
        }

        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if best.as_ref().is_none_or(|(t, _)| modified > *t) {
                    best = Some((modified, path));
                }
            }
        }
    }

    best.map(|(_, p)| p).or(fallback)
}

fn ensure_ios_compatible_mp4(path: &Path) -> Result<(), String> {
    let input = path.to_string_lossy().to_string();

    let v_out = create_hidden_command("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,pix_fmt",
            "-of",
            "csv=p=0",
            &input,
        ])
        .output()
        .map_err(|e| format!("ffprobe çalıştırılamadı: {e}"))?;

    let v_line = String::from_utf8_lossy(&v_out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let mut v_parts = v_line.split(',');
    let vcodec = v_parts.next().unwrap_or("").trim();
    let pix_fmt = v_parts.next().unwrap_or("").trim();

    let a_out = create_hidden_command("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
            &input,
        ])
        .output()
        .map_err(|e| format!("ffprobe ses kontrolü çalıştırılamadı: {e}"))?;

    let acodec = String::from_utf8_lossy(&a_out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();

    let video_ok = vcodec == "h264" && pix_fmt == "yuv420p";
    let audio_ok = acodec.is_empty() || acodec == "aac";
    if video_ok && audio_ok {
        return Ok(());
    }

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let tmp_path = path.with_file_name(format!("{stem}_ios_tmp.mp4"));
    let tmp_str = tmp_path.to_string_lossy().to_string();

    let ff_out = create_hidden_command("ffmpeg")
        .args([
            "-y",
            "-i",
            &input,
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-movflags",
            "+faststart",
            &tmp_str,
        ])
        .output()
        .map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("ffmpeg çalıştırılamadı: {e}")
        })?;

    if !ff_out.status.success() {
        let stderr = String::from_utf8_lossy(&ff_out.stderr);
        let summary = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("H.264 dönüştürme başarısız");
        let _ = fs::remove_file(&tmp_path);
        return Err(summary.to_string());
    }

    fs::remove_file(path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Eski dosya değiştirilemedi: {e}")
    })?;
    fs::rename(&tmp_path, path).map_err(|e| format!("Yeni dosya taşınamadı: {e}"))?;

    Ok(())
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
                    "--no-simulate",
                    "--print",
                    "after_move:filepath",
                    "-f",
                    "bv*[vcodec^=avc1][ext=mp4]+ba[acodec^=mp4a][ext=m4a]/b[vcodec^=avc1][ext=mp4]/bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
                    "-S",
                    "vcodec:h264,acodec:aac,ext:mp4:m4a",
                    "--merge-output-format",
                    "mp4",
                    "--no-playlist",
                    "-o",
                    &template,
                    &req.url,
                ])
                .output();

            match output {
                Ok(o) if o.status.success() => {
                    let file_path = extract_printed_path(&o.stdout)
                        .or_else(|| find_downloaded_file(download_dir, &meta.id, None));
                    let mut message =
                        format!("Videonun tamamı indirildi ({:.1} sn).", meta.duration);
                    if let Some(ref path) = file_path {
                        if let Err(err) = ensure_ios_compatible_mp4(path) {
                            message.push_str(&format!(" (iOS H.264 uyarısı: {err})"));
                        }
                    }
                    DownloadOutcome::Success {
                        title: meta.title,
                        message,
                        warning,
                        file_path,
                    }
                }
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
                    "--no-simulate",
                    "--print",
                    "after_move:filepath",
                    "--download-sections",
                    &section,
                    "--force-keyframes-at-cuts",
                    "-f",
                    "bv*[vcodec^=avc1][ext=mp4]+ba[acodec^=mp4a][ext=m4a]/b[vcodec^=avc1][ext=mp4]/bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
                    "-S",
                    "vcodec:h264,acodec:aac,ext:mp4:m4a",
                    "--merge-output-format",
                    "mp4",
                    "--no-playlist",
                    "-o",
                    &template,
                    &req.url,
                ])
                .output();

            match output {
                Ok(o) if o.status.success() => {
                    let file_path = extract_printed_path(&o.stdout).or_else(|| {
                        find_downloaded_file(download_dir, &meta.id, Some(&safe_range))
                    });
                    let mut message = format!("{start_label} - {end_label} aralığı indirildi.");
                    if let Some(ref path) = file_path {
                        if let Err(err) = ensure_ios_compatible_mp4(path) {
                            message.push_str(&format!(" (iOS H.264 uyarısı: {err})"));
                        }
                    }
                    DownloadOutcome::Success {
                        title: meta.title,
                        message,
                        warning: None,
                        file_path,
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_downloaded_file_unicode_and_ignores_part() {
        let dir = std::env::temp_dir().join(format!(
            "meme_dl_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        let part_file = dir.join("Elraenn [VTeGKCytUcM].mp4.part");
        let mp4_file = dir.join("Elraenn Masumca Patates Soyuyor ｜ Potato Please [VTeGKCytUcM].mp4");
        fs::write(&part_file, b"partial").unwrap();
        fs::write(&mp4_file, b"video").unwrap();

        let found = find_downloaded_file(&dir, "VTeGKCytUcM", None);
        assert_eq!(found.as_deref(), Some(mp4_file.as_path()));

        let _ = fs::remove_dir_all(&dir);
    }
}
