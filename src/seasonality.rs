use crate::snr::Method;
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

pub type Table = HashMap<(String, u32), Method>;

fn label_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(up\s*trend|down\s*trend|konsolidasi|sideways?)").unwrap())
}

fn pair_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b[A-Za-z]{6}\b").unwrap())
}

fn month_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[^A-Za-z0-9]*([A-Za-z]+|\d{1,2})").unwrap())
}

pub fn parse_label(cell: &str) -> Option<Method> {
    let lower = cell.trim().to_lowercase();
    let word = lower.split_whitespace().next()?;
    if word.starts_with("konsol") || word.starts_with("sideway") {
        Some(Method::Konsolidasi)
    } else if word.starts_with("up") || word.starts_with("down") || word.starts_with("trend") {
        Some(Method::Trend)
    } else {
        None
    }
}

fn month_number(text: &str) -> Option<u32> {
    let t = text.trim().to_lowercase();
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
        return t.parse::<u32>().ok().filter(|n| (1..=12).contains(n));
    }
    let prefix: String = t.chars().take(3).collect();
    Some(match prefix.as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "mei" | "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "agu" | "aug" => 8,
        "sep" => 9,
        "okt" | "oct" => 10,
        "nov" => 11,
        "des" | "dec" => 12,
        _ => return None,
    })
}

pub fn load_str(text: &str, problems: &mut Vec<String>) -> Table {
    let mut table = Table::new();
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(header) = lines.first() else {
        problems.push("file kosong".into());
        return table;
    };
    let pairs: Vec<String> = pair_re().find_iter(header).map(|m| m.as_str().to_uppercase()).collect();
    if pairs.is_empty() {
        problems.push("header tidak berisi nama pair".into());
        return table;
    }
    for ln in &lines[1..] {
        let m = month_re().captures(ln);
        let month = m.as_ref().and_then(|c| month_number(&c[1]));
        let (Some(m), Some(month)) = (m, month) else {
            problems.push(format!(
                "baris dilewati (bulan tidak dikenali): {}",
                ln.chars().take(40).collect::<String>()
            ));
            continue;
        };
        let rest = &ln[m.get(0).unwrap().end()..];
        let labels: Vec<Option<Method>> = label_re().find_iter(rest).map(|x| parse_label(x.as_str())).collect();
        if labels.len() != pairs.len() {
            problems.push(format!(
                "bulan {month}: {} label, header punya {} pair, baris dilewati",
                labels.len(),
                pairs.len()
            ));
            continue;
        }
        for (pair, label) in pairs.iter().zip(labels) {
            if let Some(label) = label {
                table.insert((pair.clone(), month), label);
            }
        }
    }
    table
}

struct Cache {
    mtime: Option<Option<SystemTime>>, // None = belum pernah dibaca; Some(None) = file tidak ada
    table: Table,
    problems: Vec<String>,
}

pub struct Seasonality {
    path: Option<PathBuf>,
    cache: Mutex<Cache>,
}

impl Seasonality {
    pub fn from_file(path: PathBuf) -> Seasonality {
        Seasonality {
            path: Some(path),
            cache: Mutex::new(Cache {
                mtime: None,
                table: Table::new(),
                problems: vec![],
            }),
        }
    }

    pub fn from_table(table: Table) -> Seasonality {
        Seasonality {
            path: None,
            cache: Mutex::new(Cache {
                mtime: None,
                table,
                problems: vec![],
            }),
        }
    }

    fn refresh(&self, cache: &mut Cache) {
        let Some(path) = &self.path else { return };
        let mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
        if cache.mtime == Some(mtime) {
            return;
        }
        cache.mtime = Some(mtime);
        let mut problems = Vec::new();
        cache.table = if mtime.is_none() {
            problems.push(format!("file tidak ditemukan: {}", path.display()));
            Table::new()
        } else {
            match fs::read(path) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => load_str(&text, &mut problems),
                    Err(e) => {
                        problems.push(format!("gagal baca file: {e}"));
                        Table::new()
                    }
                },
                Err(e) => {
                    problems.push(format!("gagal baca file: {e}"));
                    Table::new()
                }
            }
        };
        cache.problems = problems;
    }

    pub fn method_for(&self, pair: &str, month: u32) -> Option<Method> {
        let mut cache = self.cache.lock().unwrap();
        self.refresh(&mut cache);
        cache.table.get(&(pair.to_string(), month)).copied()
    }

    pub fn check(&self, pairs: &[&str], month: u32) -> Vec<String> {
        let mut cache = self.cache.lock().unwrap();
        self.refresh(&mut cache);
        let mut warnings = cache.problems.clone();
        if !cache.table.is_empty() {
            let missing: Vec<&str> = pairs
                .iter()
                .copied()
                .filter(|p| !cache.table.contains_key(&((*p).to_string(), month)))
                .collect();
            if !missing.is_empty() {
                warnings.push(format!(
                    "bulan {month}: pair tidak ada di tabel: {}",
                    missing.join(", ")
                ));
            }
        }
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> (Table, Vec<String>) {
        let mut p = vec![];
        let t = load_str(text, &mut p);
        (t, p)
    }

    fn get(t: &Table, pair: &str, month: u32) -> Option<Method> {
        t.get(&(pair.to_string(), month)).copied()
    }

    #[test]
    fn parse_labels() {
        assert_eq!(parse_label("Uptrend (+0.7%)"), Some(Method::Trend));
        assert_eq!(parse_label("Downtrend"), Some(Method::Trend));
        assert_eq!(parse_label("Konsolidasi (-0.3%)"), Some(Method::Konsolidasi));
        assert_eq!(parse_label(""), None);
        assert_eq!(parse_label("lain"), None);
    }

    #[test]
    fn semicolon_and_decimal_comma() {
        let (t, p) = load("Bulan;EURUSD;GBPUSD\nDesember;Uptrend (+0,7%);Downtrend (-0,5%)\n");
        assert_eq!(get(&t, "EURUSD", 12), Some(Method::Trend));
        assert_eq!(get(&t, "GBPUSD", 12), Some(Method::Trend));
        assert!(p.is_empty());
    }

    #[test]
    fn tab_separated() {
        let (t, _) = load("Bulan\tEURUSD\tGBPUSD\nJanuari\tKonsolidasi (-0.3%)\tUptrend (+0.4%)\n");
        assert_eq!(get(&t, "EURUSD", 1), Some(Method::Konsolidasi));
        assert_eq!(get(&t, "GBPUSD", 1), Some(Method::Trend));
    }

    #[test]
    fn unquoted_decimal_comma_does_not_shift_columns() {
        let (t, _) = load("Bulan,EURUSD,GBPUSD\nDesember,Uptrend (+0,7%),Konsolidasi (-0,5%)\n");
        assert_eq!(get(&t, "EURUSD", 12), Some(Method::Trend));
        assert_eq!(get(&t, "GBPUSD", 12), Some(Method::Konsolidasi));
    }

    #[test]
    fn short_month_names_and_numbers() {
        let (t, _) = load("Bulan,EURUSD\nDes,Uptrend\nAgu,Konsolidasi\nMei,Downtrend\n3,Uptrend\n");
        assert_eq!(get(&t, "EURUSD", 12), Some(Method::Trend));
        assert_eq!(get(&t, "EURUSD", 8), Some(Method::Konsolidasi));
        assert_eq!(get(&t, "EURUSD", 5), Some(Method::Trend));
        assert_eq!(get(&t, "EURUSD", 3), Some(Method::Trend));
    }

    #[test]
    fn row_with_missing_label_is_reported_not_shifted() {
        let (t, p) = load("Bulan,EURUSD,GBPUSD\nDesember,Uptrend\nJanuari,Uptrend,Konsolidasi\n");
        assert_eq!(get(&t, "EURUSD", 12), None);
        assert_eq!(get(&t, "GBPUSD", 1), Some(Method::Konsolidasi));
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("bulan 12"));
    }

    #[test]
    fn bom_and_empty_file() {
        let (t, _) = load("\u{feff}Bulan,EURUSD\nJuni,Uptrend\n");
        assert_eq!(get(&t, "EURUSD", 6), Some(Method::Trend));
        let (t, p) = load("");
        assert!(t.is_empty() && !p.is_empty());
    }

    #[test]
    fn shipped_csv_matches_december_sheet() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/seasonality.csv")).unwrap();
        let (t, p) = load(&text);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(t.len(), 15 * 12);
        assert_eq!(get(&t, "EURUSD", 12), Some(Method::Trend));
        assert_eq!(get(&t, "USDCHF", 12), Some(Method::Trend));
        assert_eq!(get(&t, "AUDUSD", 12), Some(Method::Konsolidasi));
        assert_eq!(get(&t, "GBPJPY", 12), Some(Method::Konsolidasi));
    }

    #[test]
    fn file_backed_check_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.csv");
        let s = Seasonality::from_file(path.clone());
        assert!(s.check(&["EURUSD"], 12).iter().any(|w| w.contains("tidak ditemukan")));
        assert_eq!(s.method_for("EURUSD", 12), None);

        std::fs::write(&path, "Bulan,EURUSD,GBPUSD\nDesember,Uptrend,Konsolidasi\n").unwrap();
        assert_eq!(s.method_for("EURUSD", 12), Some(Method::Trend));
        assert!(s.check(&["EURUSD", "GBPUSD"], 12).is_empty());
        assert!(s.check(&["EURUSD", "XAUUSD"], 12).iter().any(|w| w.contains("XAUUSD")));
    }
}
