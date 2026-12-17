use crate::config::*;
use crate::data::{build_candles, Fetcher};
use crate::detect::{body_filter, body_ratio, detect_engulfing, Signal};
use crate::model::{decimals, pip_size, Candle, Direction};
use crate::seasonality::Seasonality;
use crate::snr::{self, Kind, Method, Setup};
use crate::store::{span_days, Store};
use chrono::{DateTime, Datelike};

pub struct Ctx<'a> {
    pub seasonality: &'a Seasonality,
    pub require_snr: bool,
}

#[derive(Debug)]
pub struct SignalRes {
    pub sig: Option<Signal>,
    pub body_ok: bool,
    pub net: f64,
    pub limit: u32,
    pub method: Option<Method>,
    pub setup: Option<Setup>,
    pub reason: String,
    pub touch: bool,
}

impl SignalRes {
    pub fn direction(&self) -> Option<Direction> {
        self.setup.as_ref().map(|s| s.direction).or(self.sig.map(|g| g.kind))
    }
}

pub fn wib_fmt(epoch: i64, fmt: &str) -> String {
    DateTime::from_timestamp(epoch, 0)
        .expect("epoch valid")
        .with_timezone(&wib())
        .format(fmt)
        .to_string()
}

pub fn method_at(ctx: &Ctx, pair: &str, candle: &Candle) -> Option<Method> {
    let month = DateTime::from_timestamp(candle.end, 0)
        .expect("epoch valid")
        .with_timezone(&wib())
        .month();
    ctx.seasonality.method_for(pair, month)
}

pub fn closed_candles(pair: &str, fetcher: &Fetcher, store: &Store, now: i64) -> Result<Vec<Candle>, String> {
    match fetcher.fetch_hourly(pair, FETCH_RANGE, now) {
        Ok(bars) => Ok(store.update(pair, &build_candles(&bars), now)),
        Err(e) => {
            let cached = store.get(pair);
            if cached.is_empty() {
                Err(e)
            } else {
                Ok(cached)
            }
        }
    }
}

pub fn signal_at(ctx: &Ctx, pair: &str, candles: &[Candle], i: usize) -> SignalRes {
    let mut res = SignalRes {
        sig: None,
        body_ok: false,
        net: 0.0,
        limit: 0,
        method: None,
        setup: None,
        reason: String::new(),
        touch: false,
    };
    if i < 2 {
        return res;
    }
    if ctx.require_snr {
        let method = method_at(ctx, pair, &candles[i]);
        res.method = method;
        if method.is_none() {
            res.sig = detect_engulfing(&candles[i - 2..=i]);
            res.reason = "bulan ini tidak ada di seasonality.csv".into();
            return res;
        }
        if method == Some(Method::Trend) {
            // TREND: cukup SNR tersentuh, engulfing tidak dipakai
            res.touch = true;
            match snr::evaluate_touch(pair, &candles[..=i]) {
                Ok(s) => res.setup = Some(s),
                Err(reason) => res.reason = reason,
            }
            return res;
        }
    }
    let Some(sig) = detect_engulfing(&candles[i - 2..=i]) else {
        return res;
    };
    res.sig = Some(sig);
    let (passed, net, limit) = body_filter(pair, &candles[i]);
    res.body_ok = passed;
    res.net = net;
    res.limit = limit;
    if !passed || !ctx.require_snr {
        return res;
    }
    let method = res.method.expect("method sudah dicek");
    match snr::evaluate(pair, &candles[..=i], sig.kind, method) {
        Ok(s) => res.setup = Some(s),
        Err(reason) => res.reason = reason,
    }
    res
}

pub fn is_signal(res: &SignalRes, require_snr: bool) -> bool {
    if res.touch {
        return res.setup.is_some();
    }
    res.sig.is_some() && res.body_ok && (res.setup.is_some() || !require_snr)
}

pub fn order_text(setup: Option<&Setup>, dec: usize) -> String {
    match setup {
        None => "-".into(),
        Some(s) => {
            let text = format!("{} @ {:.*}", s.order_name, dec, s.entry);
            if s.order_valid {
                text
            } else {
                format!("{text}  [!] sisi salah dari close")
            }
        }
    }
}

fn arrow(d: Direction) -> &'static str {
    match d {
        Direction::Bullish => "BULLISH ▲",
        Direction::Bearish => "BEARISH ▼",
    }
}

pub fn print_signals(ctx: &Ctx, pair: &str, candles: &[Candle], days: i64, verbose: bool, now: i64) -> usize {
    let pip = pip_size(pair);
    let dec = decimals(pair);
    let since = now - days * 86400;
    let mut found: Vec<(&Candle, SignalRes)> = Vec::new();
    let mut body_filtered = 0usize;
    let mut snr_filtered: Vec<(&Candle, SignalRes)> = Vec::new();
    for (i, c) in candles.iter().enumerate() {
        if c.end < since {
            continue;
        }
        let res = signal_at(ctx, pair, candles, i);
        if res.touch {
            if is_signal(&res, ctx.require_snr) {
                found.push((c, res));
            }
            continue;
        }
        if res.sig.is_none() {
            continue;
        }
        if !res.body_ok {
            body_filtered += 1;
        } else if is_signal(&res, ctx.require_snr) {
            found.push((c, res));
        } else {
            snr_filtered.push((c, res));
        }
    }

    let mut extra = String::new();
    if body_filtered > 0 {
        extra += &format!(" (+{body_filtered} engulfing tersaring batas pips)");
    }
    if !snr_filtered.is_empty() {
        extra += &format!(" (+{} lolos body tapi SNR tidak terkonfirmasi)", snr_filtered.len());
    }
    println!(
        "\n=== {pair}  |  {} candle 4H closed ({} - {} WIB, {:.1} hari)  |  {} sinyal{extra}  |  batas sisa body >= {} pips ===",
        candles.len(),
        wib_fmt(candles[0].start, "%d %b %H:%M"),
        wib_fmt(candles[candles.len() - 1].end, "%d %b %H:%M"),
        span_days(candles),
        found.len(),
        min_net_body_pips(pair),
    );

    if verbose && !snr_filtered.is_empty() {
        println!("  Tidak terkonfirmasi SNR:");
        for (c, res) in &snr_filtered {
            println!(
                "    {}  {:<8} {:<12} {}",
                wib_fmt(c.end, "%d %b %H:%M"),
                res.sig.map(|s| s.kind.as_str()).unwrap_or(""),
                res.method.map(|m| m.as_str()).unwrap_or("-"),
                res.reason
            );
        }
    }

    if found.is_empty() {
        println!("  (tidak ada sinyal yang lolos di periode ini)");
        return 0;
    }

    println!(
        "  {:<14}{:<11}{:<13}{:>11}{:>12}{:>8}  {:<26}Order",
        "Close (WIB)", "Arah", "Metode", "Close", "Body(pips)", "Rasio", "SNR"
    );
    for (c, res) in &found {
        let direction = res.direction().expect("sinyal punya arah");
        let ratio_text = res
            .sig
            .map(|g| format!("{:.2}x", body_ratio(&g)))
            .unwrap_or_else(|| "-".into());
        let snr_text = res
            .setup
            .as_ref()
            .map(|s| format!("{} {:.*} ({}x)", s.kind.title(), dec, s.level, s.touches))
            .unwrap_or_else(|| "-".into());
        println!(
            "  {:<14}{:<11}{:<13}{:>11.dec$}{:>12.1}{:>8}  {:<26}{}",
            wib_fmt(c.end, "%d %b %H:%M"),
            arrow(direction),
            res.method.map(|m| m.as_str()).unwrap_or("-"),
            c.close,
            c.body() / pip,
            ratio_text,
            snr_text,
            order_text(res.setup.as_ref(), dec),
            dec = dec,
        );
    }
    found.len()
}

pub fn print_candles(ctx: &Ctx, pair: &str, candles: &[Candle], n: usize) {
    let pip = pip_size(pair);
    let dec = decimals(pair);
    let offset = candles.len().saturating_sub(n);
    let rows = &candles[offset..];
    println!("\n=== {pair}: {} candle 4H terakhir (waktu WIB) ===", rows.len());
    println!(
        "  {:<14}{:<8}{:>11}{:>11}{:>11}{:>11}{:>8}  Keterangan",
        "Mulai", "Close", "Open", "High", "Low", "Close", "Body"
    );
    for (j, c) in rows.iter().enumerate() {
        let res = signal_at(ctx, pair, candles, offset + j);
        let color = if c.close > c.open {
            "▲"
        } else if c.close < c.open {
            "▼"
        } else {
            "-"
        };
        let mut note = String::new();
        if res.touch {
            note = match &res.setup {
                Some(s) => format!(
                    "<< SINYAL {} TREND (SNR tersentuh): {} | {} {:.*} ({}x)",
                    s.direction.as_str(),
                    order_text(Some(s), dec),
                    s.kind.title(),
                    dec,
                    s.level,
                    s.touches
                ),
                None => format!("   TREND: {}", res.reason),
            };
        } else if let Some(sig) = res.sig {
            let ratio = body_ratio(&sig);
            let kind = sig.kind.as_str();
            if !res.body_ok {
                note = format!(
                    "   engulfing {kind} ({ratio:.2}x) TERSARING: sisa {:.2} < {}",
                    res.net, res.limit
                );
            } else if is_signal(&res, ctx.require_snr) {
                note = match &res.setup {
                    Some(s) => format!(
                        "<< SINYAL {kind} ({ratio:.2}x) {}: {} | {} {:.*} ({}x), body {:.0}% di sisi range",
                        s.method.as_str(),
                        order_text(Some(s), dec),
                        s.kind.title(),
                        dec,
                        s.level,
                        s.touches,
                        s.inside_pct
                    ),
                    None => format!("<< ENGULFING {kind} ({ratio:.2}x) sisa {:.2} >= {}", res.net, res.limit),
                };
            } else {
                note = format!(
                    "   engulfing {kind} ({ratio:.2}x) lolos body, SNR tidak terkonfirmasi [{}]: {}",
                    res.method.map(|m| m.as_str()).unwrap_or("-"),
                    res.reason
                );
            }
        }
        println!(
            "  {:<14}{:<8}{:>11.dec$}{:>11.dec$}{:>11.dec$}{:>11.dec$}{:>7.1}{}  {}",
            wib_fmt(c.start, "%d %b %H:%M"),
            wib_fmt(c.end, "%H:%M"),
            c.open,
            c.high,
            c.low,
            c.close,
            c.body() / pip,
            color,
            note,
            dec = dec,
        );
    }
}

pub fn print_levels(ctx: &Ctx, pair: &str, candles: &[Candle]) {
    let dec = decimals(pair);
    let days = span_days(candles);
    let method = method_at(ctx, pair, &candles[candles.len() - 1])
        .map(|m| m.as_str())
        .unwrap_or("-");
    let warn = if days < (snr::LOOKBACK_DAYS - 1) as f64 {
        format!("  (riwayat kurang dari {} hari)", snr::LOOKBACK_DAYS)
    } else {
        String::new()
    };
    println!("\n=== {pair}  |  SNR saat ini  |  riwayat {days:.1} hari{warn}  |  metode bulan ini: {method} ===");
    let (res, sup) = snr::current_levels(pair, candles);
    for (kind, lvl) in [(Kind::Resistance, res), (Kind::Support, sup)] {
        match lvl {
            None => println!("  {:<11}: -", kind.title()),
            Some(l) => println!(
                "  {:<11}: {:.*}  ({}x sentuh, candle pembentuk close {} WIB)",
                kind.title(),
                dec,
                l.price,
                l.touches,
                wib_fmt(l.time, "%d %b %H:%M")
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seasonality::Seasonality;
    use std::collections::HashMap;

    fn ctx_with(method: Option<Method>) -> Seasonality {
        let mut t = HashMap::new();
        if let Some(m) = method {
            for month in 1..=12 {
                t.insert(("EURUSD".to_string(), month), m);
            }
        }
        Seasonality::from_table(t)
    }

    fn series() -> Vec<Candle> {
        let base = 1_760_000_000i64;
        let specs = [
            (1.16029, 1.16232, 1.16026, 1.16229),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.1590, 1.1592, 1.1588, 1.1590),
            (1.15950, 1.16235, 1.15930, 1.16000),
            (1.15990, 1.16100, 1.15980, 1.16020),
            (1.16100, 1.16120, 1.15780, 1.15800),
        ];
        specs
            .iter()
            .enumerate()
            .map(|(i, &(o, h, l, c))| {
                let s = base + i as i64 * 14400;
                Candle::new(s, s + 14400, o, h, l, c)
            })
            .collect()
    }

    #[test]
    fn signal_at_reports_snr_confirmation() {
        let s = ctx_with(Some(Method::Konsolidasi));
        let ctx = Ctx {
            seasonality: &s,
            require_snr: true,
        };
        let v = series();
        let res = signal_at(&ctx, "EURUSD", &v, 7);
        assert!(res.sig.is_some() && res.body_ok && is_signal(&res, true));
        let setup = res.setup.unwrap();
        assert_eq!(order_text(Some(&setup), 5), "SELL LIMIT @ 1.16379");
        // candle bullish kecil di tengah: bukan engulfing yang lolos filter body
        let res5 = signal_at(&ctx, "EURUSD", &v, 5);
        assert!(!is_signal(&res5, true));
        assert_eq!(signal_at(&ctx, "EURUSD", &v, 1).sig, None);
    }

    #[test]
    fn missing_seasonality_is_explained_not_signalled() {
        let s = ctx_with(None);
        let ctx = Ctx {
            seasonality: &s,
            require_snr: true,
        };
        let res = signal_at(&ctx, "EURUSD", &series(), 7);
        assert!(!is_signal(&res, true));
        assert!(res.reason.contains("seasonality"));
        // tanpa mode SNR, engulfing + filter body cukup
        let ctx2 = Ctx {
            seasonality: &s,
            require_snr: false,
        };
        assert!(is_signal(&signal_at(&ctx2, "EURUSD", &series(), 7), false));
    }

    #[test]
    fn trend_month_needs_touch_not_engulfing() {
        let s = ctx_with(Some(Method::Trend));
        let ctx = Ctx {
            seasonality: &s,
            require_snr: true,
        };
        // candle 7 engulfing, tapi tidak menyentuh garis: bukan sinyal di bulan TREND
        let res = signal_at(&ctx, "EURUSD", &series(), 7);
        assert!(res.touch && !is_signal(&res, true));
        assert!(res.reason.contains("tidak menyentuh"), "{}", res.reason);
        // candle 5 menyentuh resistance 1.16229 (wick) walau bukan engulfing: BUY STOP dari garis + 15 pips
        let res = signal_at(&ctx, "EURUSD", &series(), 5);
        assert!(is_signal(&res, true), "{}", res.reason);
        assert_eq!(order_text(res.setup.as_ref(), 5), "BUY STOP @ 1.16379");
        assert_eq!(res.direction(), Some(Direction::Bullish));
        // candle sesudahnya tidak menyentuh lagi
        assert!(!is_signal(&signal_at(&ctx, "EURUSD", &series(), 6), true));
    }

    #[test]
    fn wrong_side_order_is_marked_in_text() {
        let s = ctx_with(Some(Method::Konsolidasi));
        let ctx = Ctx {
            seasonality: &s,
            require_snr: true,
        };
        let res = signal_at(&ctx, "EURUSD", &series(), 7);
        let mut setup = res.setup.unwrap();
        assert!(!order_text(Some(&setup), 5).contains("[!]"));
        setup.order_valid = false;
        assert!(order_text(Some(&setup), 5).ends_with("[!] sisi salah dari close"));
        assert_eq!(order_text(None, 5), "-");
    }

    #[test]
    fn closed_candles_falls_back_to_cache_when_offline() {
        use crate::data::BarSource;
        use crate::model::Bar;
        struct Down;
        impl BarSource for Down {
            fn request(&self, _: &str, _: usize) -> Result<Vec<Bar>, String> {
                Err("offline".into())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("c.json"));
        let f = Fetcher::new(Box::new(Down));
        assert!(closed_candles("EURUSD", &f, &store, 1_760_000_000 + 10 * 14400).is_err());
        store.update("EURUSD", &series(), 1_760_000_000 + 10 * 14400);
        assert_eq!(
            closed_candles("EURUSD", &f, &store, 1_760_000_000 + 10 * 14400)
                .unwrap()
                .len(),
            8
        );
    }
}
