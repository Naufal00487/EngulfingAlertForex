use crate::config::*;
use crate::data::{build_candles, Fetcher};
use crate::detect::{body_filter, body_ratio, detect_engulfing, Signal};
use crate::message::{self, AlertData};
use crate::model::{decimals, now_epoch, pip_size, Candle};
use crate::seasonality::Seasonality;
use crate::snr::{self, Setup};
use crate::state::SharedState;
use crate::store::{span_days, Store};
use crate::telegram::Notifier;
use chrono::{DateTime, Datelike, Timelike};
use chrono_tz::America::New_York;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckResult {
    Done,
    Retry,
}

pub struct Bot {
    pub settings: Settings,
    pub fetcher: Fetcher,
    pub notifier: Arc<dyn Notifier>,
    pub store: Store,
    pub seasonality: Seasonality,
    pub state: SharedState,
    pub pause: Duration,
    pub retry_delay: Duration,
}

impl Bot {
    pub fn new(settings: Settings, fetcher: Fetcher, notifier: Arc<dyn Notifier>) -> Bot {
        let store = Store::new(settings.cache_file.clone());
        let seasonality = Seasonality::from_file(settings.seasonality_file.clone());
        let state = SharedState::new(settings.state_file.clone(), settings.chat_ids.clone());
        Bot {
            settings,
            fetcher,
            notifier,
            store,
            seasonality,
            state,
            pause: Duration::from_millis(300),
            retry_delay: Duration::from_secs(RETRY_DELAY),
        }
    }

    pub fn status_text(&self, chat_id: &str) -> String {
        let (on, off) = self.state.status_lists(chat_id);
        message::status(&on, &off)
    }

    pub fn check_pair(&self, pair: &str, boundary: i64, now: i64) -> CheckResult {
        if self.state.subscribers(pair).is_empty() {
            return CheckResult::Done;
        }

        let bars = match self.fetcher.fetch_hourly(pair, FETCH_RANGE, now) {
            Ok(b) if !b.is_empty() => b,
            Ok(_) => return CheckResult::Retry,
            Err(e) => {
                log::warn!("{pair} error: {e}");
                return CheckResult::Retry;
            }
        };
        let candles = build_candles(&bars);
        let Some(cur) = candles.iter().find(|c| c.end == boundary).cloned() else {
            return CheckResult::Retry;
        };

        let confirmed = bars.last().map(|b| b.t >= boundary).unwrap_or(false);
        let fallback = now > boundary + CONFIRM_TIMEOUT && cur.last_bar >= cur.end - 3600;
        if !(confirmed || fallback) {
            return CheckResult::Retry;
        }

        // gabungkan ke riwayat di cache supaya SNR punya data sampai ~60 hari
        let history_all = self.store.update(pair, &candles, now);
        let Some(h_idx) = history_all.iter().position(|c| c.end == boundary) else {
            return CheckResult::Retry;
        };
        let history = &history_all[..=h_idx];

        let month = DateTime::from_timestamp(cur.end, 0)
            .expect("epoch valid")
            .with_timezone(&wib())
            .month();
        let method = if self.settings.require_snr {
            let Some(m) = self.seasonality.method_for(pair, month) else {
                log::warn!("{pair}: bulan ini tidak ada di seasonality.csv, alert dilewati");
                return CheckResult::Done;
            };
            Some(m)
        } else {
            None
        };

        let mut sig: Option<Signal> = None;
        let mut setup: Option<Setup> = None;
        if method == Some(snr::Method::Trend) {
            // TREND: cukup SNR tersentuh, engulfing tidak dipakai
            match snr::evaluate_touch(pair, history) {
                Ok(s) => setup = Some(s),
                Err(reason) => {
                    log::info!("{pair}: TREND, tidak ada alert ({reason})");
                    return CheckResult::Done;
                }
            }
        } else {
            let Some(found) = detect_engulfing(history) else {
                log::info!("{pair}: tidak ada engulfing");
                return CheckResult::Done;
            };
            let (passed, net, limit) = body_filter(pair, &cur);
            if !passed {
                log::info!(
                    "{pair}: engulfing {} tapi sisa body {net:.2} pips < batas {limit}, alert tidak dikirim",
                    found.kind.as_str()
                );
                return CheckResult::Done;
            }
            if let Some(m) = method {
                match snr::evaluate(pair, history, found.kind, m) {
                    Ok(s) => setup = Some(s),
                    Err(reason) => {
                        log::info!(
                            "{pair}: engulfing {} lolos filter body tapi SNR tidak terkonfirmasi ({}: {reason})",
                            found.kind.as_str(),
                            m.as_str()
                        );
                        return CheckResult::Done;
                    }
                }
            }
            sig = Some(found);
        }

        let recipients = self.state.subscribers(pair);
        if recipients.is_empty() {
            return CheckResult::Done;
        }
        if !self.state.claim_alert(pair, cur.start) {
            return CheckResult::Done;
        }
        let text = build_alert(pair, sig.as_ref(), &cur, setup.as_ref());
        let mut failed = self.notifier.send_failed(&text, &recipients);
        if failed.len() == recipients.len() {
            self.state.release_alert(pair, cur.start);
            log::warn!("{pair}: alert gagal terkirim ke semua penerima, dicoba lagi");
            return CheckResult::Retry;
        }
        for _ in 0..3 {
            if failed.is_empty() {
                break;
            }
            std::thread::sleep(self.retry_delay);
            failed = self.notifier.send_failed(&text, &failed);
        }
        if !failed.is_empty() {
            log::error!("{pair}: alert tidak sampai ke {}", failed.join(", "));
        }
        log::info!(
            "ALERT {pair} {}{} -> {} penerima",
            setup
                .as_ref()
                .map(|s| s.direction.as_str())
                .or(sig.as_ref().map(|g| g.kind.as_str()))
                .unwrap_or(""),
            setup
                .as_ref()
                .map(|s| format!(" {} @ {}", s.order_name, s.entry))
                .unwrap_or_default(),
            recipients.len()
        );
        CheckResult::Done
    }

    pub fn scan_round(&self, boundary: i64) {
        if market_closed(boundary) {
            log::info!("Market tutup, scan dilewati");
            return;
        }
        let mut pending: Vec<&str> = PAIRS
            .iter()
            .copied()
            .filter(|p| !self.state.subscribers(p).is_empty())
            .collect();
        for _ in 0..MAX_RETRY {
            let mut retry = Vec::new();
            for pair in &pending {
                let res = catch_unwind(AssertUnwindSafe(|| self.check_pair(pair, boundary, now_epoch())))
                    .unwrap_or_else(|_| {
                        log::warn!("{pair} error: panic saat memeriksa pair");
                        CheckResult::Retry
                    });
                if res == CheckResult::Retry {
                    retry.push(*pair);
                }
                std::thread::sleep(self.pause);
            }
            pending = retry;
            if pending.is_empty() {
                return;
            }
            std::thread::sleep(self.retry_delay);
        }
        log::warn!("Data candle final belum tersedia untuk: {}", pending.join(", "));
    }

    pub fn warmup(&self) -> String {
        let mut shortest: Option<f64> = None;
        for pair in PAIRS {
            let now = now_epoch();
            let history = match self.fetcher.fetch_hourly(pair, FETCH_RANGE, now) {
                Ok(bars) => self.store.update(pair, &build_candles(&bars), now),
                Err(e) => {
                    log::warn!("{pair}: gagal isi riwayat candle ({e})");
                    self.store.get(pair)
                }
            };
            let days = span_days(&history);
            log::info!("{pair}: riwayat SNR {} candle ({days:.1} hari)", history.len());
            shortest = Some(shortest.map_or(days, |s| s.min(days)));
            std::thread::sleep(self.pause);
        }
        match shortest {
            Some(d) if d < (snr::LOOKBACK_DAYS - 1) as f64 => message::history_note(d, snr::LOOKBACK_DAYS),
            _ => String::new(),
        }
    }
}

pub fn build_alert(pair: &str, sig: Option<&Signal>, candle: &Candle, setup: Option<&Setup>) -> String {
    let direction = sig
        .map(|g| g.kind)
        .or(setup.map(|s| s.direction))
        .expect("alert butuh sinyal engulfing atau setup SNR");
    message::alert(&AlertData {
        pair,
        direction,
        open: candle.open,
        high: candle.high,
        low: candle.low,
        close: candle.close,
        dec: decimals(pair),
        body_pips: candle.body() / pip_size(pair),
        ratio: sig.map(body_ratio).unwrap_or(0.0),
        close_time: DateTime::from_timestamp(candle.end, 0)
            .expect("epoch valid")
            .with_timezone(&wib()),
        setup,
    })
}

pub fn market_closed(boundary: i64) -> bool {
    let ny = DateTime::from_timestamp(boundary - CANDLE_SEC, 0)
        .expect("epoch valid")
        .with_timezone(&New_York);
    let wd = ny.weekday().num_days_from_monday(); // Senin=0 ... Minggu=6
    (wd == 4 && ny.hour() >= 17) || wd == 5 || (wd == 6 && ny.hour() < 17)
}

pub fn next_boundary(now: i64) -> i64 {
    // zona NY punya offset jam penuh, jadi lantai ke jam di UTC sama dengan di NY
    let base = now - now.rem_euclid(3600);
    for add in 0..10 {
        let cand = base + add * 3600;
        let hour = DateTime::from_timestamp(cand, 0)
            .expect("epoch valid")
            .with_timezone(&New_York)
            .hour() as i64;
        if hour % CANDLE_HOURS == CANDLE_ANCHOR_HOUR % CANDLE_HOURS && cand > now {
            return cand;
        }
    }
    unreachable!("selalu ada close candle 4H dalam 10 jam ke depan")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::bucket_start_epoch;
    use crate::data::BarSource;
    use crate::model::Bar;
    use crate::snr::Method;
    use std::collections::HashMap;
    use std::sync::Mutex;

    const H4: i64 = 14400;

    struct FakeSource(Vec<Bar>);
    impl BarSource for FakeSource {
        fn request(&self, _pair: &str, _limit: usize) -> Result<Vec<Bar>, String> {
            Ok(self.0.clone())
        }
    }

    struct Failing;
    impl BarSource for Failing {
        fn request(&self, _pair: &str, _limit: usize) -> Result<Vec<Bar>, String> {
            Err("offline".into())
        }
    }

    #[derive(Default)]
    struct Collect(Mutex<Vec<String>>);
    impl Notifier for Collect {
        fn send(&self, text: &str, _chat_ids: &[String]) -> bool {
            self.0.lock().unwrap().push(text.to_string());
            true
        }
    }

    fn hourly_bars(specs: &[(f64, f64, f64, f64)], last_start: i64, with_next_bar: bool) -> Vec<Bar> {
        let n = specs.len();
        let mut bars = Vec::new();
        for (k, &(o, h, l, c)) in specs.iter().enumerate() {
            let start = last_start - (n - 1 - k) as i64 * H4;
            bars.push(Bar {
                t: start,
                o,
                h,
                l,
                c: o,
            });
            bars.push(Bar {
                t: start + 3600,
                o,
                h: o,
                l: o,
                c: o,
            });
            bars.push(Bar {
                t: start + 7200,
                o,
                h: o,
                l: o,
                c: o,
            });
            bars.push(Bar {
                t: start + 10800,
                o,
                h: o,
                l: o,
                c,
            });
        }
        if with_next_bar {
            let c = specs[n - 1].3;
            bars.push(Bar {
                t: last_start + H4,
                o: c,
                h: c,
                l: c,
                c,
            });
        }
        bars
    }

    fn reversal_specs() -> Vec<(f64, f64, f64, f64)> {
        vec![
            (1.16029, 1.16232, 1.16026, 1.16229),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.15950, 1.16235, 1.15930, 1.16000),
            (1.15990, 1.16100, 1.15980, 1.16020),
            (1.16100, 1.16120, 1.15780, 1.15800),
        ]
    }

    struct Harness {
        bot: Bot,
        out: Arc<Collect>,
        boundary: i64,
        _dir: tempfile::TempDir,
    }

    fn harness(method: Option<Method>, require_snr: bool, with_next_bar: bool) -> Harness {
        harness_with(&reversal_specs(), method, require_snr, with_next_bar)
    }

    fn harness_with(
        specs: &[(f64, f64, f64, f64)],
        method: Option<Method>,
        require_snr: bool,
        with_next_bar: bool,
    ) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let last_start = bucket_start_epoch(now_epoch() - 8 * 3600);
        let boundary = last_start + H4;
        let bars = hourly_bars(specs, last_start, with_next_bar);
        let mut table = HashMap::new();
        if let Some(m) = method {
            for month in 1..=12 {
                table.insert(("EURUSD".to_string(), month), m);
            }
        }
        let out = Arc::new(Collect::default());
        let settings = Settings {
            token: String::new(),
            chat_ids: vec!["1".into()],
            require_snr,
            state_file: dir.path().join("state.json"),
            cache_file: dir.path().join("cache.json"),
            seasonality_file: dir.path().join("s.csv"),
        };
        let bot = Bot {
            store: Store::new(settings.cache_file.clone()),
            state: SharedState::new(settings.state_file.clone(), settings.chat_ids.clone()),
            settings,
            fetcher: Fetcher::new(Box::new(FakeSource(bars))),
            notifier: out.clone(),
            seasonality: Seasonality::from_table(table),
            pause: Duration::ZERO,
            retry_delay: Duration::ZERO,
        };
        Harness {
            bot,
            out,
            boundary,
            _dir: dir,
        }
    }

    use crate::store::Store;

    fn sent(h: &Harness) -> Vec<String> {
        h.out.0.lock().unwrap().clone()
    }

    #[test]
    fn consolidation_sends_sell_limit() {
        let h = harness(Some(Method::Konsolidasi), true, true);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20),
            CheckResult::Done
        );
        let s = sent(&h);
        assert_eq!(s.len(), 1);
        assert!(s[0].contains("SELL LIMIT @ 1.16379"), "{}", s[0]);
        assert!(s[0].contains("Resistance 1.16229"));
        assert!(s[0].contains("KONSOLIDASI"));
        assert!(!s[0].contains("sisi yang salah"));
    }

    fn touch_specs() -> Vec<(f64, f64, f64, f64)> {
        vec![
            (1.1210, 1.1232, 1.1208, 1.1230),
            (1.1200, 1.1202, 1.1198, 1.1200),
            (1.1200, 1.1202, 1.1198, 1.1200),
            (1.1200, 1.1202, 1.1198, 1.1200),
            (1.1200, 1.1202, 1.1198, 1.1200),
            (1.1225, 1.1235, 1.1190, 1.1195),
        ]
    }

    #[test]
    fn trend_month_alerts_on_snr_touch_without_engulfing() {
        let h = harness_with(&touch_specs(), Some(Method::Trend), true, true);
        h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20);
        let s = sent(&h);
        assert_eq!(s.len(), 1);
        assert!(s[0].contains("SELL | SNR TERSENTUH 4H"), "{}", s[0]);
        assert!(!s[0].contains("ENGULFING"));
        assert!(s[0].contains("Resistance 1.12300"));
        // close di dalam SNR -> garis - 15 pips = 1.12150, tapi itu di atas close 1.1195: harus diperingatkan
        assert!(s[0].contains("SELL STOP @ 1.12150"), "{}", s[0]);
        assert!(s[0].contains("sisi yang salah"));
    }

    #[test]
    fn trend_month_without_touch_sends_nothing_even_if_engulfing() {
        let h = harness(Some(Method::Trend), true, true); // candle terakhir engulfing, tapi tidak menyentuh garis
        h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20);
        assert!(sent(&h).is_empty());
    }

    #[test]
    fn legacy_mode_without_snr() {
        let h = harness(Some(Method::Konsolidasi), false, true);
        h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20);
        let s = sent(&h);
        assert_eq!(s.len(), 1);
        assert!(!s[0].contains("LIMIT"));
        assert!(s[0].contains("BEARISH ENGULFING 4H"));
    }

    #[test]
    fn missing_seasonality_means_no_alert() {
        let h = harness(None, true, true);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20),
            CheckResult::Done
        );
        assert!(sent(&h).is_empty());
    }

    #[test]
    fn same_candle_never_alerts_twice() {
        let h = harness(Some(Method::Konsolidasi), true, true);
        h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20);
        h.bot.check_pair("EURUSD", h.boundary, h.boundary + 30);
        assert_eq!(sent(&h).len(), 1);
    }

    #[test]
    fn disabled_pair_is_skipped() {
        let h = harness(Some(Method::Konsolidasi), true, true);
        h.bot.state.set_enabled("1", &["EURUSD".to_string()], false);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20),
            CheckResult::Done
        );
        assert!(sent(&h).is_empty());
    }

    #[test]
    fn waits_for_confirmation_then_uses_timeout_fallback() {
        // tanpa bar setelah close: belum terkonfirmasi, tunggu
        let h = harness(Some(Method::Konsolidasi), true, false);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 5),
            CheckResult::Retry
        );
        assert!(sent(&h).is_empty());
        // lewat CONFIRM_TIMEOUT dan bar terakhir candle sudah masuk: lanjut
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + CONFIRM_TIMEOUT + 1),
            CheckResult::Done
        );
        assert_eq!(sent(&h).len(), 1);
    }

    #[test]
    fn unknown_boundary_and_fetch_failure_retry() {
        let h = harness(Some(Method::Konsolidasi), true, true);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary + H4, h.boundary + H4 + 20),
            CheckResult::Retry
        );
        let mut bot = harness(Some(Method::Konsolidasi), true, true).bot;
        bot.fetcher = Fetcher::new(Box::new(Failing));
        assert_eq!(
            bot.check_pair("EURUSD", h.boundary, h.boundary + 20),
            CheckResult::Retry
        );
    }

    #[test]
    fn warmup_survives_offline_and_reports_short_history() {
        let mut bot = harness(None, true, true).bot;
        bot.fetcher = Fetcher::new(Box::new(Failing));
        let note = bot.warmup();
        assert!(note.contains("baru 0 hari"), "{note}");
    }

    fn ts(s: &str) -> i64 {
        DateTime::parse_from_rfc3339(s).unwrap().timestamp()
    }

    #[test]
    fn market_hours() {
        assert!(market_closed(ts("2026-12-12T02:00:00Z"))); // candle Jumat 17:00 NY
        assert!(!market_closed(ts("2026-12-11T22:00:00Z"))); // candle Jumat 13:00 NY
        assert!(market_closed(ts("2026-12-13T12:00:00Z"))); // Sabtu
        assert!(market_closed(ts("2026-12-13T22:00:00Z"))); // candle Minggu 13:00 NY
        assert!(!market_closed(ts("2026-12-14T02:00:00Z"))); // candle Minggu 17:00 NY: pasar buka
    }

    #[test]
    fn next_boundary_is_17_ny_grid() {
        assert_eq!(next_boundary(ts("2026-12-14T22:00:01Z")), ts("2026-12-15T02:00:00Z"));
        assert_eq!(next_boundary(ts("2026-12-14T22:00:00Z")), ts("2026-12-15T02:00:00Z")); // tepat di close: yang berikutnya
        assert_eq!(next_boundary(ts("2026-12-14T21:59:59Z")), ts("2026-12-14T22:00:00Z"));
        assert_eq!(next_boundary(ts("2026-07-14T20:30:00Z")), ts("2026-07-14T21:00:00Z"));
        // EDT
    }

    #[test]
    fn candle_span_helper_is_exposed() {
        assert_eq!(span_days(&[]), 0.0);
    }

    struct Flaky {
        fail: Mutex<std::collections::HashMap<String, u32>>,
        delivered: Mutex<Vec<String>>,
    }
    impl Notifier for Flaky {
        fn send(&self, text: &str, chat_ids: &[String]) -> bool {
            self.send_failed(text, chat_ids).is_empty()
        }
        fn send_failed(&self, _text: &str, chat_ids: &[String]) -> Vec<String> {
            let mut failed = Vec::new();
            for id in chat_ids {
                let mut f = self.fail.lock().unwrap();
                match f.get_mut(id) {
                    Some(n) if *n > 0 => {
                        *n -= 1;
                        failed.push(id.clone());
                    }
                    _ => self.delivered.lock().unwrap().push(id.clone()),
                }
            }
            failed
        }
    }

    fn flaky_harness(fail: &[(&str, u32)], chats: &[&str]) -> (Harness, Arc<Flaky>) {
        let mut h = harness(Some(Method::Konsolidasi), true, true);
        let flaky = Arc::new(Flaky {
            fail: Mutex::new(fail.iter().map(|(k, v)| (k.to_string(), *v)).collect()),
            delivered: Mutex::default(),
        });
        h.bot.notifier = flaky.clone();
        h.bot.settings.chat_ids = chats.iter().map(|c| c.to_string()).collect();
        h.bot.state = SharedState::new(h.bot.settings.state_file.clone(), h.bot.settings.chat_ids.clone());
        (h, flaky)
    }

    #[test]
    fn alert_is_retried_when_nobody_received_it() {
        let (h, flaky) = flaky_harness(&[("1", 1)], &["1"]);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20),
            CheckResult::Retry
        );
        assert!(flaky.delivered.lock().unwrap().is_empty());
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 30),
            CheckResult::Done
        );
        assert_eq!(flaky.delivered.lock().unwrap().clone(), vec!["1"]);
        // sudah terkirim, tidak boleh dobel
        h.bot.check_pair("EURUSD", h.boundary, h.boundary + 40);
        assert_eq!(flaky.delivered.lock().unwrap().len(), 1);
    }

    #[test]
    fn partial_failure_resends_only_to_failed_chats() {
        let (h, flaky) = flaky_harness(&[("2", 2)], &["1", "2"]);
        assert_eq!(
            h.bot.check_pair("EURUSD", h.boundary, h.boundary + 20),
            CheckResult::Done
        );
        let mut got = flaky.delivered.lock().unwrap().clone();
        got.sort();
        assert_eq!(got, vec!["1", "2"]); // chat 1 sekali, chat 2 berhasil setelah 2 kali gagal
    }
}
