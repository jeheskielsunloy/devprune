use chrono::{DateTime, Utc};

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut idx = 0usize;
    while value >= 1024.0 && idx < UNITS.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    format!("{value:.1} {}", UNITS[idx])
}

pub fn format_age(last_active: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(dt) = last_active else {
        return "unknown".to_string();
    };
    let dur = now - dt;
    let days = dur.num_days();
    if days >= 365 {
        format!("{}y", days / 365)
    } else if days >= 1 {
        format!("{days}d")
    } else {
        let hours = dur.num_hours().max(0);
        format!("{hours}h")
    }
}
