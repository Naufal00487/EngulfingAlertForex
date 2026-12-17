use chrono::FixedOffset;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const PAIRS: [&str; 15] = [
    "AUDUSD", "EURGBP", "NZDUSD", "USDCHF", "AUDJPY", "CADJPY", "EURUSD", "GBPUSD", "NZDJPY", "USDCAD", "CHFJPY",
    "EURJPY", "EURNZD", "GBPJPY", "USDJPY",
];

// data source: biquote.io
pub const BIQUOTE_API: &str = "https://biquote.io/api";
pub const RANGES: [&str; 3] = ["5d", "7d", "60d"];
pub const FETCH_RANGE: &str = "60d";

pub fn range_bars(range: &str) -> usize {
    match range {
        "5d" => 120,
        "60d" => 1500,
        _ => 168,
    }
}

pub fn range_days(range: &str) -> i64 {
    match range {
        "5d" => 5,
        "60d" => 60,
        _ => 7,
    }
}

pub const CANDLE_ANCHOR_HOUR: i64 = 17;
pub const CANDLE_HOURS: i64 = 4;
pub const CANDLE_SEC: i64 = CANDLE_HOURS * 3600;

pub const MIN_BODY_RATIO: f64 = 1.0;
pub const BODY_FACTOR: f64 = 0.5;

pub fn min_net_body_pips(pair: &str) -> u32 {
    match pair {
        "EURGBP" | "AUDUSD" | "NZDUSD" | "USDCHF" => 10,
        "AUDJPY" | "CADJPY" | "GBPUSD" | "NZDJPY" | "USDCAD" | "EURUSD" => 15,
        "CHFJPY" | "EURJPY" | "EURNZD" | "GBPJPY" | "USDJPY" => 20,
        _ => 0,
    }
}

pub const SCAN_DELAY: i64 = 10;
pub const RETRY_DELAY: u64 = 10;
pub const MAX_RETRY: usize = 12;
pub const CONFIRM_TIMEOUT: i64 = 60;
pub const BIG_RETRY_SEC: i64 = 6 * 3600;

pub fn wib() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("offset WIB valid")
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub token: String,
    pub chat_ids: Vec<String>,
    pub require_snr: bool,
    pub state_file: PathBuf,
    pub cache_file: PathBuf,
    pub seasonality_file: PathBuf,
}

impl Settings {
    pub fn from_env() -> Settings {
        let dot = read_dotenv(Path::new(".env"));
        let get = |k: &str| env::var(k).ok().or_else(|| dot.get(k).cloned());
        let path = |k: &str, default: &str| PathBuf::from(get(k).unwrap_or_else(|| default.to_string()));
        Settings {
            token: get("TELEGRAM_TOKEN").unwrap_or_default().trim().to_string(),
            chat_ids: get("CHAT_IDS")
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            require_snr: get("REQUIRE_SNR")
                .map(|v| !matches!(v.trim().to_lowercase().as_str(), "0" | "false" | "no" | "off"))
                .unwrap_or(true),
            state_file: path("STATE_FILE", "bot_state.json"),
            cache_file: path("CACHE_FILE", "candles_cache.json"),
            seasonality_file: path("SEASONALITY_FILE", "seasonality.csv"),
        }
    }
}

pub fn read_dotenv(path: &Path) -> HashMap<String, String> {
    fs::read_to_string(path).map(|t| parse_dotenv(&t)).unwrap_or_default()
}

pub fn parse_dotenv(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        if let Some((k, v)) = line.split_once('=') {
            out.insert(k.trim().to_string(), dotenv_value(v.trim()));
        }
    }
    out
}

fn dotenv_value(v: &str) -> String {
    for q in ['"', '\''] {
        if let Some(rest) = v.strip_prefix(q) {
            if let Some(end) = rest.find(q) {
                return rest[..end].to_string();
            }
        }
    }
    let end = v.find(" #").or_else(|| v.find("\t#")).unwrap_or(v.len());
    v[..end].trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotenv_parsing() {
        let m =
            parse_dotenv("# komentar\nTELEGRAM_TOKEN=\"123:ABC\"\nCHAT_IDS='1, 2'\nexport REQUIRE_SNR=0\n\nBROKEN\n");
        assert_eq!(m["TELEGRAM_TOKEN"], "123:ABC");
        assert_eq!(m["CHAT_IDS"], "1, 2");
        assert_eq!(m["REQUIRE_SNR"], "0");
        assert!(!m.contains_key("BROKEN"));
    }

    #[test]
    fn body_limits_match_readme_table() {
        assert_eq!(min_net_body_pips("EURUSD"), 15);
        assert_eq!(min_net_body_pips("USDJPY"), 20);
        assert_eq!(min_net_body_pips("AUDUSD"), 10);
        assert_eq!(min_net_body_pips("XAUUSD"), 0);
        assert_eq!(PAIRS.len(), 15);
    }

    #[test]
    fn dotenv_handles_bom_and_inline_comments() {
        let m = parse_dotenv(
            "\u{feff}TELEGRAM_TOKEN=123:ABC # token bot\nCHAT_IDS=\"1, 2\" # dua chat\nX='a # b'\nY=a#b\n",
        );
        assert_eq!(m["TELEGRAM_TOKEN"], "123:ABC");
        assert_eq!(m["CHAT_IDS"], "1, 2");
        assert_eq!(m["X"], "a # b");
        assert_eq!(m["Y"], "a#b");
    }
}
