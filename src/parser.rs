use regex::Regex;
use std::sync::OnceLock;

pub const MAX_DURATION_SECS: f64 = 30.0;

#[derive(Debug, Clone, PartialEq)]
pub enum TimeRangeInput {
    None,
    Valid {
        start: f64,
        end: f64,
        start_label: String,
        end_label: String,
    },
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedRequest {
    pub url: String,
    pub time_range: TimeRangeInput,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadDecision {
    DownloadFull {
        warning: Option<String>,
    },
    DownloadTrimmed {
        start: f64,
        end: f64,
        start_label: String,
        end_label: String,
    },
    Cancel(String),
}

fn youtube_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)https?://(?:(?:www\.|m\.)?youtube\.com/(?:watch\?[^\s)]+|shorts/[^\s)]+)|youtu\.be/[^\s)]+)",
        )
        .expect("valid youtube regex")
    })
}

/// Parses timestamps in `SS`, `MM.SS`, `MM:SS`, `HH.MM.SS`, or `HH:MM:SS` formats.
pub fn parse_timestamp(s: &str) -> Result<f64, String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err("Zaman değeri boş.".to_string());
    }
    if trimmed.starts_with('-') {
        return Err(format!("Negatif zaman değeri geçersiz: '{trimmed}'"));
    }

    let parts: Vec<&str> = if trimmed.contains(':') && trimmed.contains('.') {
        return Err(format!("Geçersiz zaman biçimi: '{trimmed}'"));
    } else if trimmed.contains(':') {
        trimmed.split(':').collect()
    } else if trimmed.contains('.') {
        trimmed.split('.').collect()
    } else {
        vec![trimmed]
    };

    if parts.len() > 3 {
        return Err(format!("Geçersiz zaman biçimi: '{trimmed}'"));
    }

    let mut nums = Vec::with_capacity(parts.len());
    for part in &parts {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("Geçersiz sayısal zaman değeri: '{trimmed}'"));
        }
        let val: u64 = part
            .parse()
            .map_err(|_| format!("Sayı okunamadı: '{trimmed}'"))?;
        nums.push(val);
    }

    match nums.as_slice() {
        [sec] => Ok(*sec as f64),
        [min, sec] => {
            if *sec >= 60 {
                return Err(format!("Saniye 60'tan küçük olmalıdır: '{trimmed}'"));
            }
            Ok((*min * 60 + *sec) as f64)
        }
        [hour, min, sec] => {
            if *min >= 60 || *sec >= 60 {
                return Err(format!(
                    "Dakika ve saniye 60'tan küçük olmalıdır: '{trimmed}'"
                ));
            }
            Ok((*hour * 3600 + *min * 60 + *sec) as f64)
        }
        _ => Err(format!("Geçersiz zaman biçimi: '{trimmed}'")),
    }
}

pub fn parse_time_range(start_str: &str, end_str: &str) -> TimeRangeInput {
    let s = start_str.trim();
    let e = end_str.trim();

    if s.is_empty() && e.is_empty() {
        return TimeRangeInput::None;
    }
    if s.is_empty() || e.is_empty() {
        return TimeRangeInput::Invalid(
            "Hem başlangıç hem bitiş süresi girilmelidir.".to_string(),
        );
    }

    let start = match parse_timestamp(s) {
        Ok(v) => v,
        Err(err) => return TimeRangeInput::Invalid(err),
    };
    let end = match parse_timestamp(e) {
        Ok(v) => v,
        Err(err) => return TimeRangeInput::Invalid(err),
    };

    if end <= start {
        return TimeRangeInput::Invalid(
            "Bitiş süresi başlangıç süresinden büyük olmalıdır.".to_string(),
        );
    }

    TimeRangeInput::Valid {
        start,
        end,
        start_label: s.to_string(),
        end_label: e.to_string(),
    }
}

fn parse_trailing_range(trailing: &str) -> TimeRangeInput {
    let trimmed = trailing.trim();
    if trimmed.is_empty() {
        return TimeRangeInput::None;
    }

    let inner = if trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.len() >= 2 {
        trimmed[1..trimmed.len() - 1].trim()
    } else if trimmed.starts_with('(') || trimmed.ends_with(')') {
        return TimeRangeInput::Invalid(format!("Parantez biçimi hatalı: '{trimmed}'"));
    } else {
        trimmed
    };

    if inner.is_empty() {
        return TimeRangeInput::Invalid("Zaman aralığı parantezi boş.".to_string());
    }

    // Split on '-' or en-dash '–'
    let sep_pos = inner.find('-').or_else(|| inner.find('–'));
    let Some(idx) = sep_pos else {
        return TimeRangeInput::Invalid(format!(
            "Zaman aralığı 'başlangıç - bitiş' biçiminde olmalıdır: '{inner}'"
        ));
    };

    let sep_len = if inner[idx..].starts_with('–') {
        '–'.len_utf8()
    } else {
        1
    };
    let left = inner[..idx].trim();
    let right = inner[idx + sep_len..].trim();

    if right.contains('-') || right.contains('–') {
        return TimeRangeInput::Invalid(format!("Birden fazla '-' karakteri var: '{inner}'"));
    }

    parse_time_range(left, right)
}

pub fn parse_message_lines(text: &str) -> Vec<ParsedRequest> {
    let re = youtube_url_regex();
    let mut results = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(m) = re.find(line) {
            let url = m.as_str().to_string();
            let trailing = line[m.end()..].trim();
            let time_range = parse_trailing_range(trailing);
            results.push(ParsedRequest { url, time_range });
        }
    }

    results
}

pub fn decide_download(video_duration: f64, range: &TimeRangeInput) -> DownloadDecision {
    match range {
        TimeRangeInput::None => {
            if video_duration > MAX_DURATION_SECS {
                DownloadDecision::Cancel(format!(
                    "Video 30 saniyeden uzun ({video_duration:.1} sn) ve zaman aralığı belirtilmedi."
                ))
            } else {
                DownloadDecision::DownloadFull { warning: None }
            }
        }
        TimeRangeInput::Valid {
            start,
            end,
            start_label,
            end_label,
        } => {
            let clip_len = end - start;
            if clip_len > MAX_DURATION_SECS {
                return DownloadDecision::Cancel(format!(
                    "Seçilen zaman aralığı 30 saniyeyi aşıyor ({clip_len:.1} sn)."
                ));
            }
            if *start >= video_duration || *end > video_duration + 0.5 {
                if video_duration > MAX_DURATION_SECS {
                    DownloadDecision::Cancel(format!(
                        "Hatalı zaman aralığı (video uzunluğu {video_duration:.1} sn) ve video 30 saniyeden uzun."
                    ))
                } else {
                    DownloadDecision::DownloadFull {
                        warning: Some(
                            "Zaman aralığı video süresini aşıyor; video 30 sn'den kısa olduğu için tamamı indiriliyor."
                                .to_string(),
                        ),
                    }
                }
            } else {
                DownloadDecision::DownloadTrimmed {
                    start: *start,
                    end: end.min(video_duration),
                    start_label: start_label.clone(),
                    end_label: end_label.clone(),
                }
            }
        }
        TimeRangeInput::Invalid(reason) => {
            if video_duration > MAX_DURATION_SECS {
                DownloadDecision::Cancel(format!(
                    "Hatalı parametre ({reason}) ve video 30 saniyeden uzun ({video_duration:.1} sn). İndirme iptal edildi."
                ))
            } else {
                DownloadDecision::DownloadFull {
                    warning: Some(format!(
                        "Hatalı parametre ({reason}), ancak video 30 sn'den kısa ({video_duration:.1} sn) olduğu için tamamı indiriliyor."
                    )),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_timestamp_formats() {
        assert_eq!(parse_timestamp("15").unwrap(), 15.0);
        assert_eq!(parse_timestamp("12.30").unwrap(), 750.0);
        assert_eq!(parse_timestamp("12:30").unwrap(), 750.0);
        assert_eq!(parse_timestamp("1:02:03").unwrap(), 3723.0);
        assert_eq!(parse_timestamp("01.02.03").unwrap(), 3723.0);
        assert!(parse_timestamp("12.60").is_err());
        assert!(parse_timestamp("-5").is_err());
        assert!(parse_timestamp("abc").is_err());
        assert!(parse_timestamp("").is_err());
    }

    #[test]
    fn test_parse_time_range() {
        assert_eq!(parse_time_range("", ""), TimeRangeInput::None);
        assert!(matches!(
            parse_time_range("12.30", ""),
            TimeRangeInput::Invalid(_)
        ));
        assert!(matches!(
            parse_time_range("13.00", "12.30"),
            TimeRangeInput::Invalid(_)
        ));
        assert_eq!(
            parse_time_range("12.30", "13.00"),
            TimeRangeInput::Valid {
                start: 750.0,
                end: 780.0,
                start_label: "12.30".to_string(),
                end_label: "13.00".to_string(),
            }
        );
    }

    #[test]
    fn test_parse_message_lines_and_shorts() {
        let input = "\
https://youtu.be/9SdTc-8PxRQ?si=Y1glVOrGqLNdJe0U
https://youtu.be/3ctVMC-4dvU?si=m45l2kcOdP0HTmqY (12.30 - 13.00)
https://www.youtube.com/shorts/abc123XYZ
https://m.youtube.com/watch?v=dQw4w9WgXcQ 0:10 - 0:25
https://youtu.be/badparam123 (abc - def)
";
        let parsed = parse_message_lines(input);
        assert_eq!(parsed.len(), 5);
        assert_eq!(
            parsed[0].url,
            "https://youtu.be/9SdTc-8PxRQ?si=Y1glVOrGqLNdJe0U"
        );
        assert_eq!(parsed[0].time_range, TimeRangeInput::None);

        assert_eq!(
            parsed[1].url,
            "https://youtu.be/3ctVMC-4dvU?si=m45l2kcOdP0HTmqY"
        );
        assert_eq!(
            parsed[1].time_range,
            TimeRangeInput::Valid {
                start: 750.0,
                end: 780.0,
                start_label: "12.30".to_string(),
                end_label: "13.00".to_string(),
            }
        );

        assert_eq!(parsed[2].url, "https://www.youtube.com/shorts/abc123XYZ");
        assert_eq!(parsed[2].time_range, TimeRangeInput::None);

        assert!(matches!(parsed[3].time_range, TimeRangeInput::Valid { start: 10.0, end: 25.0, .. }));
        assert!(matches!(parsed[4].time_range, TimeRangeInput::Invalid(_)));
    }

    #[test]
    fn test_decide_download_rules() {
        // No range, >30s => Cancel
        assert!(matches!(
            decide_download(45.0, &TimeRangeInput::None),
            DownloadDecision::Cancel(_)
        ));
        // No range, <=30s => DownloadFull
        assert_eq!(
            decide_download(30.0, &TimeRangeInput::None),
            DownloadDecision::DownloadFull { warning: None }
        );
        // Valid range <=30s => DownloadTrimmed
        let valid_30 = parse_time_range("12.30", "13.00");
        assert!(matches!(
            decide_download(900.0, &valid_30),
            DownloadDecision::DownloadTrimmed {
                start: 750.0,
                end: 780.0,
                ..
            }
        ));
        // Valid range >30s => Cancel
        let valid_31 = parse_time_range("12.30", "13.01");
        assert!(matches!(
            decide_download(900.0, &valid_31),
            DownloadDecision::Cancel(_)
        ));
        // Invalid range, >30s => Cancel
        let invalid = TimeRangeInput::Invalid("test".to_string());
        assert!(matches!(
            decide_download(45.0, &invalid),
            DownloadDecision::Cancel(_)
        ));
        // Invalid range, <=30s => DownloadFull with warning
        assert!(matches!(
            decide_download(20.0, &invalid),
            DownloadDecision::DownloadFull { warning: Some(_) }
        ));
        // Out of bounds range, >30s => Cancel
        let oob = parse_time_range("01.00", "01.10");
        assert!(matches!(
            decide_download(45.0, &oob),
            DownloadDecision::Cancel(_)
        ));
        // Out of bounds range, <=30s => DownloadFull with warning
        assert!(matches!(
            decide_download(25.0, &oob),
            DownloadDecision::DownloadFull { warning: Some(_) }
        ));
    }
}
