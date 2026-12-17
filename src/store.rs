use crate::model::{Candle, DEFAULT_N};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

pub const KEEP_DAYS: i64 = 75;

type Data = HashMap<String, BTreeMap<i64, Candle>>;

pub struct Store {
    path: PathBuf,
    data: Mutex<Data>,
}

impl Store {
    pub fn new(path: PathBuf) -> Store {
        let data = load(&path);
        Store {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self, pair: &str) -> Vec<Candle> {
        self.data
            .lock()
            .unwrap()
            .get(pair)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn update(&self, pair: &str, fetched: &[Candle], now: i64) -> Vec<Candle> {
        let mut data = self.data.lock().unwrap();
        {
            let store = data.entry(pair.to_string()).or_default();
            let mut ordered: Vec<&Candle> = fetched.iter().collect();
            ordered.sort_by_key(|c| c.start);
            for (idx, c) in ordered.iter().enumerate() {
                if c.end > now {
                    continue;
                }
                if idx == 0 && c.n < DEFAULT_N && !store.contains_key(&c.start) {
                    continue;
                }
                if store.get(&c.start).map(|old| old.n > c.n).unwrap_or(false) {
                    continue;
                }
                let mut stored = (*c).clone();
                stored.last_bar = 0;
                store.insert(c.start, stored);
            }
            let cutoff = now - KEEP_DAYS * 86400;
            store.retain(|_, c| c.end >= cutoff);
        }
        if let Err(e) = save(&self.path, &data) {
            log::warn!("Cache candle gagal disimpan ({}): {e}", self.path.display());
            // tidak boleh mematikan bot
        }
        data.get(pair)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }
}

fn load(path: &PathBuf) -> Data {
    let mut out = Data::new();
    let Some(raw) = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    else {
        return out;
    };
    let Some(obj) = raw.as_object() else {
        return out;
    };
    for (pair, rows) in obj {
        let Some(rows) = rows.as_array() else {
            continue;
        };
        let m: BTreeMap<i64, Candle> = rows
            .iter()
            .filter_map(|r| serde_json::from_value::<Candle>(r.clone()).ok())
            .map(|c| (c.start, c))
            .collect();
        out.insert(pair.clone(), m);
    }
    out
}

fn save(path: &PathBuf, data: &Data) -> io::Result<()> {
    let sorted: BTreeMap<&String, Vec<&Candle>> = data.iter().map(|(k, m)| (k, m.values().collect())).collect();
    let tmp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
    fs::write(&tmp, serde_json::to_vec(&sorted).map_err(io::Error::other)?)?;
    fs::rename(&tmp, path)
}

pub fn span_days(candles: &[Candle]) -> f64 {
    match (candles.first(), candles.last()) {
        (Some(a), Some(b)) => (b.end - a.start) as f64 / 86400.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: i64 = 1_760_000_000;
    const H4: i64 = 14400;

    fn c(i: i64, n: u32) -> Candle {
        let mut d = Candle::new(BASE + i * H4, BASE + (i + 1) * H4, 1.1, 1.1002, 1.0998, 1.1);
        d.n = n;
        d
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("cache.json"));
        (dir, s)
    }

    #[test]
    fn partial_first_and_unclosed_candles_are_skipped() {
        let (_d, s) = store();
        let now = BASE + 10 * H4;
        let hist = s.update("EURUSD", &[c(0, 2), c(1, 4), c(20, 4)], now);
        assert_eq!(hist.iter().map(|x| x.start).collect::<Vec<_>>(), vec![BASE + H4]);
    }

    #[test]
    fn complete_candle_not_overwritten_by_partial() {
        let (_d, s) = store();
        let now = BASE + 10 * H4;
        s.update("EURUSD", &[c(1, 4)], now);
        let mut partial = c(1, 3);
        partial.close = 9.9;
        let hist = s.update("EURUSD", &[partial], now);
        assert_eq!(hist[0].close, 1.1);
    }

    #[test]
    fn old_candles_pruned_and_persisted_across_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.json");
        Store::new(path.clone()).update("EURUSD", &[c(1, 4)], BASE + 10 * H4);
        let reopened = Store::new(path); // simulasi bot restart
        assert_eq!(reopened.get("EURUSD").len(), 1);
        assert!(reopened.update("EURUSD", &[], BASE + 100 * 86400).is_empty());
    }

    #[test]
    fn corrupted_file_and_rows_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.json");
        std::fs::write(&path, "bukan json").unwrap();
        assert!(Store::new(path.clone()).get("EURUSD").is_empty());
        std::fs::write(
            &path,
            r#"{"EURUSD":[{"start":1,"end":2,"open":1,"high":1,"low":1,"close":1},{"rusak":true}],"X":5}"#,
        )
        .unwrap();
        let s = Store::new(path);
        let got = s.get("EURUSD");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].n, 4); // n default kalau tidak ada di file
    }

    #[test]
    fn span_days_counts_whole_range() {
        assert_eq!(span_days(&[]), 0.0);
        let v = vec![c(0, 4), c(5, 4)];
        assert!((span_days(&v) - 6.0 * 4.0 / 24.0).abs() < 1e-9);
    }
}
