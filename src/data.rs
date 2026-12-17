use crate::config::*;
use crate::model::{Bar, Candle};
use chrono::{DateTime, LocalResult, NaiveDateTime, TimeDelta, TimeZone, Timelike};
use chrono_tz::America::New_York;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};

pub trait BarSource: Send + Sync {
    fn request(&self, pair: &str, limit: usize) -> Result<Vec<Bar>, String>;
}

pub struct Biquote {
    agent: ureq::Agent,
}

impl Biquote {
    pub fn new() -> Biquote {
        Biquote {
            agent: crate::net::agent(20),
        }
    }
}

impl Default for Biquote {
    fn default() -> Self {
        Self::new()
    }
}

impl BarSource for Biquote {
    fn request(&self, pair: &str, limit: usize) -> Result<Vec<Bar>, String> {
        let url = format!("{BIQUOTE_API}/{pair}/ohlc");
        let resp = self
            .agent
            .get(&url)
            .query("interval", "1h")
            .query("limit", &limit.to_string())
            .set("User-Agent", "engulfing-bot/1.0")
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => format!("HTTP {code}"),
                other => other.to_string(),
            })?;
        let v: Value = resp.into_json().map_err(|e| format!("JSON tidak valid: {e}"))?;
        Ok(parse_bars(&v))
    }
}

pub fn parse_open_time(s: &str) -> Option<i64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp());
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(n.and_utc().timestamp());
        }
    }
    None
}

pub fn parse_bars(v: &Value) -> Vec<Bar> {
    let mut bars: BTreeMap<i64, Bar> = BTreeMap::new();
    for b in v.get("bars").and_then(Value::as_array).into_iter().flatten() {
        let num = |k: &str| b.get(k).and_then(Value::as_f64);
        let (Some(o), Some(h), Some(l), Some(c)) = (num("open"), num("high"), num("low"), num("close")) else {
            continue;
        };
        let Some(t) = b.get("openTime").and_then(Value::as_str).and_then(parse_open_time) else {
            continue;
        };
        bars.insert(t, Bar { t, o, h, l, c });
    }
    bars.into_values().collect()
}

pub struct Fetcher {
    source: Box<dyn BarSource>,
    skip_big_until: AtomicI64,
}

impl Fetcher {
    pub fn new(source: Box<dyn BarSource>) -> Fetcher {
        Fetcher {
            source,
            skip_big_until: AtomicI64::new(0),
        }
    }

    pub fn fetch_hourly(&self, pair: &str, range: &str, now: i64) -> Result<Vec<Bar>, String> {
        let mut limit = range_bars(range);
        let safe = range_bars("7d");
        if limit > safe && now < self.skip_big_until.load(Ordering::Relaxed) {
            limit = safe; // permintaan besar baru saja gagal, pakai batas aman dulu
        }
        match self.request_nonempty(pair, limit) {
            Ok(bars) => Ok(bars),
            Err(e) => {
                if limit <= safe {
                    return Err(e);
                }
                self.skip_big_until.store(now + BIG_RETRY_SEC, Ordering::Relaxed);
                log::warn!("Permintaan {limit} bar ke biquote gagal ({e}), pakai {safe} bar dulu");
                self.request_nonempty(pair, safe)
            }
        }
    }

    fn request_nonempty(&self, pair: &str, limit: usize) -> Result<Vec<Bar>, String> {
        let bars = self.source.request(pair, limit)?;
        if bars.is_empty() {
            return Err("biquote tidak mengembalikan bar".into());
        }
        Ok(bars)
    }
}

pub fn bucket_start_epoch(epoch: i64) -> i64 {
    let utc = DateTime::from_timestamp(epoch, 0).expect("epoch valid");
    let local = utc.with_timezone(&New_York).naive_local();
    let local = local
        .with_minute(0)
        .and_then(|d| d.with_second(0))
        .and_then(|d| d.with_nanosecond(0))
        .unwrap();
    let offset = CANDLE_ANCHOR_HOUR.rem_euclid(CANDLE_HOURS);
    let back = (local.hour() as i64 - offset).rem_euclid(CANDLE_HOURS);
    let start = local - TimeDelta::hours(back);
    match New_York.from_local_datetime(&start) {
        LocalResult::Single(d) => d.timestamp(),
        LocalResult::Ambiguous(first, _) => first.timestamp(),
        // jam yang tidak ada (lompatan DST); pasar tutup di jam itu, jadi cukup perkiraan aman
        LocalResult::None => New_York
            .from_local_datetime(&(start + TimeDelta::hours(1)))
            .earliest()
            .map(|d| d.timestamp() - 3600)
            .unwrap_or(epoch),
    }
}

pub fn build_candles(bars: &[Bar]) -> Vec<Candle> {
    let mut sorted: Vec<Bar> = bars.to_vec();
    sorted.sort_by_key(|b| b.t);
    let mut buckets: BTreeMap<i64, Candle> = BTreeMap::new();
    for b in sorted {
        let k = bucket_start_epoch(b.t);
        match buckets.get_mut(&k) {
            None => {
                let mut c = Candle::new(k, k + CANDLE_SEC, b.o, b.h, b.l, b.c);
                c.n = 1;
                c.last_bar = b.t;
                buckets.insert(k, c);
            }
            Some(c) => {
                c.high = c.high.max(b.h);
                c.low = c.low.min(b.l);
                c.close = b.c;
                c.last_bar = b.t;
                c.n += 1;
            }
        }
    }
    buckets.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn open_time_formats() {
        assert_eq!(parse_open_time("2026-12-14T00:00:00Z"), Some(1_797_206_400));
        assert_eq!(parse_open_time("2026-12-14T00:00:00+00:00"), Some(1_797_206_400));
        assert_eq!(parse_open_time("2026-12-14T00:00:00"), Some(1_797_206_400));
        assert_eq!(parse_open_time("2026-12-14 07:00:00+07:00"), Some(1_797_206_400)); // offset dihitung
        assert_eq!(parse_open_time("bukan waktu"), None);
    }

    #[test]
    fn parse_bars_skips_bad_rows_and_dedups() {
        let v: Value = serde_json::from_str(
            r#"{"bars":[
                {"openTime":"2026-12-14T01:00:00Z","open":1.0,"high":2.0,"low":0.5,"close":1.5},
                {"openTime":"2026-12-14T00:00:00Z","open":1.0,"high":2.0,"low":0.5,"close":null},
                {"openTime":"2026-12-14T00:00:00Z","open":1.0,"high":2.0,"low":0.5,"close":1.2},
                {"openTime":"2026-12-14T00:00:00Z","open":9.0,"high":9.0,"low":9.0,"close":9.0},
                {"open":1.0,"high":2.0,"low":0.5,"close":1.2}
            ]}"#,
        )
        .unwrap();
        let bars = parse_bars(&v);
        assert_eq!(bars.len(), 2);
        assert!(bars[0].t < bars[1].t);
        assert_eq!(bars[0].o, 9.0); // duplikat: yang terakhir menang, sama seperti versi Python
    }

    #[test]
    fn bucket_anchor_is_17_ny() {
        // 2026-12-14 22:00 UTC = 17:00 NY (EST): candle baru mulai tepat di jam itu
        let t = DateTime::parse_from_rfc3339("2026-12-14T22:00:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(bucket_start_epoch(t), t);
        assert_eq!(bucket_start_epoch(t + 3 * 3600 + 59 * 60), t);
        assert_eq!(bucket_start_epoch(t + 4 * 3600), t + 4 * 3600);
        assert_eq!(bucket_start_epoch(t - 1), t - 4 * 3600);
    }

    #[test]
    fn bucket_follows_dst() {
        // 2026-07-14 21:00 UTC = 17:00 NY (EDT)
        let t = DateTime::parse_from_rfc3339("2026-07-14T21:00:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(bucket_start_epoch(t + 2 * 3600), t);
    }

    #[test]
    fn build_candles_resamples_four_bars() {
        let t0 = DateTime::parse_from_rfc3339("2026-12-14T22:00:00Z")
            .unwrap()
            .timestamp();
        let bars: Vec<Bar> = (0..5)
            .map(|k| Bar {
                t: t0 + k * 3600,
                o: 1.0 + k as f64,
                h: 10.0 + k as f64,
                l: 0.5 + k as f64,
                c: 2.0 + k as f64,
            })
            .collect();
        let c = build_candles(&bars);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].start, c[0].end, c[0].n), (t0, t0 + 14400, 4));
        assert_eq!((c[0].open, c[0].close, c[0].high, c[0].low), (1.0, 5.0, 13.0, 0.5));
        assert_eq!((c[1].n, c[1].last_bar), (1, t0 + 4 * 3600));
    }

    struct Fake {
        calls: Mutex<Vec<usize>>,
        fail_big_with: Option<String>,
        fail_all: bool,
    }

    impl BarSource for Fake {
        fn request(&self, _pair: &str, limit: usize) -> Result<Vec<Bar>, String> {
            self.calls.lock().unwrap().push(limit);
            if self.fail_all {
                return Err("offline".into());
            }
            if limit > 168 {
                if let Some(e) = &self.fail_big_with {
                    return Err(e.clone());
                }
            }
            Ok(vec![Bar {
                t: 1,
                o: 1.0,
                h: 1.0,
                l: 1.0,
                c: 1.0,
            }])
        }
    }

    fn fetcher(fail_big: Option<&str>, fail_all: bool) -> (Fetcher, std::sync::Arc<Fake>) {
        // Fetcher memegang Box<dyn BarSource>; bungkus Arc supaya panggilan bisa diperiksa dari tes
        struct Shared(std::sync::Arc<Fake>);
        impl BarSource for Shared {
            fn request(&self, pair: &str, limit: usize) -> Result<Vec<Bar>, String> {
                self.0.request(pair, limit)
            }
        }
        let fake = std::sync::Arc::new(Fake {
            calls: Mutex::new(vec![]),
            fail_big_with: fail_big.map(String::from),
            fail_all,
        });
        (Fetcher::new(Box::new(Shared(fake.clone()))), fake)
    }

    #[test]
    fn timeout_on_big_request_falls_back_and_remembers() {
        let (f, fake) = fetcher(Some("timeout"), false);
        assert_eq!(f.fetch_hourly("EURUSD", "60d", 1000).unwrap().len(), 1);
        assert_eq!(*fake.calls.lock().unwrap(), vec![1500, 168]);
        fake.calls.lock().unwrap().clear();
        f.fetch_hourly("EURUSD", "60d", 1100).unwrap(); // permintaan besar dilewati sementara
        assert_eq!(*fake.calls.lock().unwrap(), vec![168]);
        fake.calls.lock().unwrap().clear();
        f.fetch_hourly("EURUSD", "60d", 1000 + BIG_RETRY_SEC + 1).unwrap(); // sudah lewat 6 jam: coba lagi
        assert_eq!(fake.calls.lock().unwrap()[0], 1500);
    }

    #[test]
    fn http_5xx_also_falls_back() {
        let (f, fake) = fetcher(Some("HTTP 503"), false);
        assert!(f.fetch_hourly("EURUSD", "60d", 0).is_ok());
        assert_eq!(*fake.calls.lock().unwrap(), vec![1500, 168]);
    }

    #[test]
    fn small_request_failure_still_errors() {
        let (f, _) = fetcher(None, true);
        assert!(f.fetch_hourly("EURUSD", "7d", 0).is_err());
    }

    #[test]
    fn big_request_ok_is_used_directly() {
        let (f, fake) = fetcher(None, false);
        f.fetch_hourly("EURUSD", "60d", 0).unwrap();
        assert_eq!(*fake.calls.lock().unwrap(), vec![1500]);
    }

    #[test]
    fn empty_big_response_falls_back_to_small_request() {
        struct EmptyBig;
        impl BarSource for EmptyBig {
            fn request(&self, _pair: &str, limit: usize) -> Result<Vec<Bar>, String> {
                if limit > 168 {
                    Ok(Vec::new())
                } else {
                    Ok(vec![Bar {
                        t: 0,
                        o: 1.0,
                        h: 1.0,
                        l: 1.0,
                        c: 1.0,
                    }])
                }
            }
        }
        let f = Fetcher::new(Box::new(EmptyBig));
        assert_eq!(f.fetch_hourly("EURUSD", "60d", 1_000).unwrap().len(), 1);
        struct AlwaysEmpty;
        impl BarSource for AlwaysEmpty {
            fn request(&self, _: &str, _: usize) -> Result<Vec<Bar>, String> {
                Ok(Vec::new())
            }
        }
        let f = Fetcher::new(Box::new(AlwaysEmpty));
        assert!(f.fetch_hourly("EURUSD", "7d", 1_000).is_err());
    }
}
