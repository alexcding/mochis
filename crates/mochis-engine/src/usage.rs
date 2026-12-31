//! How much of each plan is used, as Claude Code and Codex report it after a turn: one limit per tool, with the
//! short window first and the long one second.
use serde_json::{Value, json};

/// A window as the app shows it.
fn window(used_percent: f64, minutes: u64, resets_at: u64) -> Value {
    json!({"usedPercent": (used_percent * 10.0).round() / 10.0, "windowDurationMins": minutes, "resetsAt": resets_at})
}

fn seconds(v: &Value) -> u64 {
    // Seconds, or milliseconds from some versions.
    v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)).map(|t| if t > 100_000_000_000 { t / 1000 } else { t }).unwrap_or(0)
}

/// What one report says, as `(tool, limit)`, if it says anything about the plan.
pub fn read(report: &Value) -> Option<(&'static str, Value)> {
    // Claude Code: utilization from 0 to 1 in each named window.
    if let Some(windows) = report["rate_limit_info"]["unifiedWindows"].as_object() {
        let one = |name: &str, minutes: u64| {
            let w = windows.get(name)?;
            Some(window(w["utilization"].as_f64()? * 100.0, minutes, seconds(&w["resetsAt"])))
        };
        let (primary, secondary) = (one("five_hour", 300), one("seven_day", 10_080));
        return (primary.is_some() || secondary.is_some()).then(|| ("claude", json!({"id": "claude", "primary": primary, "secondary": secondary})));
    }
    // Codex: percentages, with each window's length.
    let limits = report.get("rateLimits").unwrap_or(report);
    let one = |name: &str| {
        let w = limits.get(name).filter(|w| w.is_object())?;
        Some(window(w["usedPercent"].as_f64()?, w["windowDurationMins"].as_u64().unwrap_or(0), seconds(&w["resetsAt"])))
    };
    let (primary, secondary) = (one("primary"), one("secondary"));
    (primary.is_some() || secondary.is_some()).then(|| ("codex", json!({"id": "codex", "primary": primary, "secondary": secondary})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_says_how_much_of_each_window_is_used() {
        let report = json!({"provider": "claudeAgent", "rate_limit_info": {"unifiedWindows": {
            "five_hour": {"resetsAt": 1798701600, "utilization": 0.21}, "seven_day": {"resetsAt": 1798722000, "utilization": 0.87}}}});
        let (tool, limit) = read(&report).unwrap();
        assert_eq!(tool, "claude");
        assert_eq!(limit["primary"], json!({"usedPercent": 21.0, "windowDurationMins": 300, "resetsAt": 1798701600u64}));
        assert_eq!(limit["secondary"]["usedPercent"], 87.0);
    }

    #[test]
    fn codex_says_it_in_percent() {
        let report = json!({"rateLimits": {"primary": {"usedPercent": 12.5, "windowDurationMins": 300, "resetsAt": 1798701600}, "secondary": null}});
        let (tool, limit) = read(&report).unwrap();
        assert_eq!((tool, limit["primary"]["usedPercent"].as_f64(), limit["secondary"].is_null()), ("codex", Some(12.5), true));
        assert!(read(&json!({"status": "allowed"})).is_none());
    }
}
