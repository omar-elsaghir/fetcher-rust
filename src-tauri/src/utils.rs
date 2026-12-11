use std::path::{Path, PathBuf};

pub fn is_valid_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && trimmed.len() > 10
        && !trimmed.chars().any(char::is_whitespace)
}

pub fn parse_time_to_seconds(raw: &str) -> Result<Option<f64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() > 3 {
        return Err(format!("Invalid time format: {trimmed}"));
    }
    let mut total = 0.0_f64;
    for part in parts {
        let val: f64 = part
            .trim()
            .parse()
            .map_err(|_| format!("Invalid time component: {part}"))?;
        if !val.is_finite() || val < 0.0 {
            return Err("Time values cannot be negative".to_string());
        }
        total = total * 60.0 + val;
    }
    Ok(Some(total))
}

#[cfg(test)]
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "00:00".to_string();
    }
    let total = seconds.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_seconds_for_ffmpeg(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0".to_string();
    }
    if (seconds - seconds.round()).abs() < 1e-6 {
        format!("{}", seconds.round() as u64)
    } else {
        format!("{seconds:.3}")
    }
}

pub fn format_bytes(bytes: i64) -> String {
    if bytes <= 0 {
        return "Unknown".to_string();
    }
    let units = ["B", "KiB", "MiB", "GiB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < units.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    format!("{val:.2} {}", units[idx])
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\r' | '\n' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    let limited: String = trimmed.chars().take(100).collect();
    if limited.trim().is_empty() {
        "media".to_string()
    } else {
        limited.trim().to_string()
    }
}

pub fn build_unique_output_file(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let safe_base = sanitize_filename(base);
    let clean_ext = ext.trim().trim_start_matches('.');
    let mk_name = |suffix: Option<usize>| -> String {
        let stem = match suffix {
            Some(n) => format!("{safe_base} ({n})"),
            None => safe_base.clone(),
        };
        if clean_ext.is_empty() {
            stem
        } else {
            format!("{stem}.{clean_ext}")
        }
    };
    let first = dir.join(mk_name(None));
    if !first.exists() {
        return first;
    }
    let mut i = 1;
    loop {
        let candidate = dir.join(mk_name(Some(i)));
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}

pub fn default_output_dir() -> PathBuf {
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let dl = PathBuf::from(&home).join("Downloads");
        if dl.is_dir() {
            return dl;
        }
        let h = PathBuf::from(home);
        if h.is_dir() {
            return h;
        }
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_validation() {
        assert!(is_valid_http_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_valid_http_url("http://youtu.be/dQw4w9WgXcQ"));
        assert!(!is_valid_http_url("ftp://example.com/a.mp4"));
        assert!(!is_valid_http_url("not a url"));
        assert!(!is_valid_http_url(""));
    }

    #[test]
    fn test_time_parsing_and_formatting() {
        assert_eq!(parse_time_to_seconds("").unwrap(), None);
        assert_eq!(parse_time_to_seconds("45").unwrap(), Some(45.0));
        assert_eq!(parse_time_to_seconds("1:30").unwrap(), Some(90.0));
        assert_eq!(parse_time_to_seconds("01:02:03.5").unwrap(), Some(3723.5));
        assert!(parse_time_to_seconds("-5").is_err());
        assert_eq!(format_duration(90.0), "01:30");
        assert_eq!(format_duration(f64::NAN), "00:00");
        assert_eq!(format_seconds_for_ffmpeg(12.0), "12");
    }

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(-1), "Unknown");
        assert_eq!(format_bytes(1024), "1.00 KiB");
    }
}
