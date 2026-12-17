use crate::model::{decimals, pip_size, round_to, Candle, Direction};
use std::cmp::Ordering;

pub const LOOKBACK_DAYS: i64 = 60;
pub const FAKEOUT_CANDLES: usize = 6; // 1 hari = 6 candle 4H
pub const MIN_INSIDE_RATIO: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Resistance,
    Support,
}

impl Kind {
    pub fn lower(self) -> &'static str {
        match self {
            Kind::Resistance => "resistance",
            Kind::Support => "support",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Kind::Resistance => "Resistance",
            Kind::Support => "Support",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Trend,
    Konsolidasi,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Trend => "TREND",
            Method::Konsolidasi => "KONSOLIDASI",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefLabel {
    Close,
    Snr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderType {
    Stop,
    Limit,
}

pub fn distance_pips(pair: &str) -> Option<u32> {
    match pair {
        "EURGBP" | "AUDUSD" | "NZDUSD" | "USDCHF" => Some(10),
        "AUDJPY" | "CADJPY" | "GBPUSD" | "NZDJPY" | "USDCAD" | "EURUSD" => Some(15),
        "CHFJPY" | "EURJPY" | "EURNZD" | "GBPJPY" | "USDJPY" => Some(20),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub kind: Kind,
    pub price: f64,
    pub touches: usize,
    pub index: usize,
    pub time: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub method: Method,
    pub direction: Direction,
    pub kind: Kind,
    pub level: f64,
    pub touches: usize,
    pub level_time: i64,
    pub inside_pct: f64,
    pub close_outside: bool,
    pub ref_label: RefLabel,
    pub ref_price: f64,
    pub order_type: OrderType,
    pub order_name: &'static str,
    pub distance_pips: u32,
    pub entry: f64,
    pub order_valid: bool,
    pub touch_only: bool,
}

fn eps(pair: &str) -> f64 {
    pip_size(pair) * 0.001
}

fn outside(kind: Kind, price: f64, level: f64, eps: f64) -> bool {
    match kind {
        Kind::Resistance => price > level + eps,
        Kind::Support => price < level - eps,
    }
}

fn forms_level(kind: Kind, c: &Candle) -> bool {
    match kind {
        Kind::Resistance => c.close > c.open,
        Kind::Support => c.close < c.open,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn is_broken(
    candles: &[Candle],
    kind: Kind,
    price: f64,
    formed_at: usize,
    break_end: usize,
    return_end: usize,
    eps: f64,
    pending_ok: bool,
) -> bool {
    for k in (formed_at + 1)..=break_end {
        if !outside(kind, candles[k].close, price, eps) {
            continue;
        }
        let window_end = (k + FAKEOUT_CANDLES).min(return_end);
        let returned = ((k + 1)..=window_end).any(|j| !outside(kind, candles[j].close, price, eps));
        if returned {
            continue;
        }
        if pending_ok && k + FAKEOUT_CANDLES > return_end {
            continue;
        }
        return true;
    }
    false
}

pub fn find_level(
    pair: &str,
    candles: &[Candle],
    kind: Kind,
    form_end: i64,
    break_end: i64,
    return_end: i64,
    pending_ok: bool,
) -> Option<Level> {
    let dist = distance_pips(pair)?;
    if form_end < 0 || return_end < 0 || break_end < 0 {
        return None;
    }
    let (form_end, break_end, return_end) = (form_end as usize, break_end as usize, return_end as usize);
    let tol = dist as f64 * pip_size(pair);
    let eps = eps(pair);
    let since = candles[return_end].end - LOOKBACK_DAYS * 86400;
    let pool: Vec<usize> = (0..=form_end)
        .filter(|&k| candles[k].end >= since && forms_level(kind, &candles[k]))
        .collect();

    let mut best: Option<(Level, (usize, i64, f64))> = None;
    for &f in &pool {
        let price = candles[f].close;
        let touches = pool
            .iter()
            .filter(|&&g| (candles[g].close - price).abs() <= tol + eps)
            .count();
        let outer = if kind == Kind::Resistance { price } else { -price };
        let key = (touches, candles[f].end, outer); // sentuhan, paling baru, paling luar
        if let Some((_, best_key)) = &best {
            if key_cmp(&key, best_key) != Ordering::Greater {
                continue;
            }
        }
        if is_broken(candles, kind, price, f, break_end, return_end, eps, pending_ok) {
            continue;
        }
        best = Some((
            Level {
                kind,
                price,
                touches,
                index: f,
                time: candles[f].end,
            },
            key,
        ));
    }
    best.map(|(l, _)| l)
}

fn key_cmp(a: &(usize, i64, f64), b: &(usize, i64, f64)) -> Ordering {
    a.0.cmp(&b.0)
        .then(a.1.cmp(&b.1))
        .then(a.2.partial_cmp(&b.2).unwrap_or(Ordering::Equal))
}

pub fn current_levels(pair: &str, candles: &[Candle]) -> (Option<Level>, Option<Level>) {
    if candles.is_empty() {
        return (None, None);
    }
    let last = candles.len() as i64 - 1;
    (
        find_level(pair, candles, Kind::Resistance, last, last, last, true),
        find_level(pair, candles, Kind::Support, last, last, last, true),
    )
}

pub fn touches_level(list: &[Candle], level: f64, eps: f64) -> bool {
    list.iter().any(|c| c.low - eps <= level && level <= c.high + eps)
}

pub fn inside_ratio(candle: &Candle, kind: Kind, level: f64) -> f64 {
    let top = candle.open.max(candle.close);
    let bottom = candle.open.min(candle.close);
    let size = top - bottom;
    if size <= 0.0 {
        return 0.0;
    }
    let inside = match kind {
        Kind::Resistance => (top.min(level) - bottom).max(0.0),
        Kind::Support => (top - bottom.max(level)).max(0.0),
    };
    inside / size
}

pub fn order(direction: Direction, method: Method, reference: f64, dist: f64) -> (OrderType, &'static str, f64) {
    let bullish = direction == Direction::Bullish;
    let stop = method == Method::Trend;
    let sign = (if bullish { 1.0 } else { -1.0 }) * (if stop { 1.0 } else { -1.0 });
    let name = match (bullish, stop) {
        (true, true) => "BUY STOP",
        (true, false) => "BUY LIMIT",
        (false, true) => "SELL STOP",
        (false, false) => "SELL LIMIT",
    };
    (
        if stop { OrderType::Stop } else { OrderType::Limit },
        name,
        reference + sign * dist,
    )
}

pub fn order_is_valid(order_name: &str, entry: f64, close: f64, eps: f64) -> bool {
    if order_name == "BUY STOP" || order_name == "SELL LIMIT" {
        entry > close + eps
    } else {
        entry < close - eps
    }
}

pub fn evaluate(pair: &str, candles: &[Candle], direction: Direction, method: Method) -> Result<Setup, String> {
    if distance_pips(pair).is_none() {
        return Err("pair tidak ada di tabel jarak".into());
    }
    if candles.len() < 4 {
        return Err("history candle kurang".into());
    }
    let i = candles.len() - 1;
    let kinds: &[Kind] = match (method, direction) {
        (Method::Konsolidasi, Direction::Bullish) => &[Kind::Support],
        (Method::Konsolidasi, Direction::Bearish) => &[Kind::Resistance],
        (Method::Trend, _) => &[Kind::Support, Kind::Resistance],
    };

    let cur = &candles[i];
    let trio = &candles[i - 2..=i];
    let eps = eps(pair);
    let dec = decimals(pair);
    let mut notes: Vec<String> = Vec::new();
    let mut passed: Vec<(f64, Kind, Level, f64)> = Vec::new();
    for &kind in kinds {
        let name = kind.lower();
        let ii = i as i64;
        let Some(lvl) = find_level(pair, candles, kind, ii - 3, ii - 1, ii, false) else {
            notes.push(format!("tidak ada {name} yang berlaku"));
            continue;
        };
        if !touches_level(trio, lvl.price, eps) {
            notes.push(format!("3 candle tidak menyentuh {name} {:.*}", dec, lvl.price));
            continue;
        }
        let ratio = inside_ratio(cur, kind, lvl.price);
        if ratio + 1e-9 < MIN_INSIDE_RATIO {
            notes.push(format!(
                "body {:.0}% di sisi range {name} {:.*} (minimal 50%)",
                ratio * 100.0,
                dec,
                lvl.price
            ));
            continue;
        }
        passed.push(((cur.close - lvl.price).abs(), kind, lvl, ratio));
    }

    if passed.is_empty() {
        return Err(notes.join("; "));
    }

    // kalau dua garis lolos, ambil yang paling dekat ke close
    passed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    let (_, kind, lvl, ratio) = passed.swap_remove(0);
    Ok(make_setup(pair, method, direction, kind, &lvl, ratio, cur, false))
}

#[allow(clippy::too_many_arguments)]
fn make_setup(
    pair: &str,
    method: Method,
    direction: Direction,
    kind: Kind,
    lvl: &Level,
    ratio: f64,
    cur: &Candle,
    touch_only: bool,
) -> Setup {
    let dist_pips = distance_pips(pair).unwrap_or(0);
    let eps = eps(pair);
    let dec = decimals(pair);
    let is_outside = outside(kind, cur.close, lvl.price, eps);
    let reference = if is_outside { cur.close } else { lvl.price };
    let (order_type, order_name, entry) = order(direction, method, reference, dist_pips as f64 * pip_size(pair));
    let entry = round_to(entry, dec);
    Setup {
        method,
        direction,
        kind,
        level: lvl.price,
        touches: lvl.touches,
        level_time: lvl.time,
        inside_pct: ratio * 100.0,
        close_outside: is_outside,
        ref_label: if is_outside { RefLabel::Close } else { RefLabel::Snr },
        ref_price: reference,
        order_type,
        order_name,
        distance_pips: dist_pips,
        entry,
        order_valid: order_is_valid(order_name, entry, cur.close, eps),
        touch_only,
    }
}

pub fn candle_direction(c: &Candle) -> Option<Direction> {
    if c.close > c.open {
        Some(Direction::Bullish)
    } else if c.close < c.open {
        Some(Direction::Bearish)
    } else {
        None
    }
}

pub fn evaluate_touch(pair: &str, candles: &[Candle]) -> Result<Setup, String> {
    if distance_pips(pair).is_none() {
        return Err("pair tidak ada di tabel jarak".into());
    }
    if candles.len() < 4 {
        return Err("history candle kurang".into());
    }
    let i = candles.len() - 1;
    let cur = &candles[i];
    let Some(direction) = candle_direction(cur) else {
        return Err("candle doji, arah tidak jelas".into());
    };
    let eps = eps(pair);
    let dec = decimals(pair);
    let ii = i as i64;
    let mut notes: Vec<String> = Vec::new();
    let mut passed: Vec<(f64, Kind, Level, f64)> = Vec::new();
    for kind in [Kind::Support, Kind::Resistance] {
        let name = kind.lower();
        let Some(lvl) = find_level(pair, candles, kind, ii - 3, ii - 1, ii, false) else {
            notes.push(format!("tidak ada {name} yang berlaku"));
            continue;
        };
        if !touches_level(&candles[i..=i], lvl.price, eps) {
            notes.push(format!("candle tidak menyentuh {name} {:.*}", dec, lvl.price));
            continue;
        }
        if touches_level(&candles[i - 1..i], lvl.price, eps) {
            notes.push(format!(
                "{name} {:.*} sudah tersentuh candle sebelumnya",
                dec, lvl.price
            ));
            continue;
        }
        let ratio = inside_ratio(cur, kind, lvl.price);
        let was_broken = candles[lvl.index + 1..i]
            .iter()
            .any(|c| outside(kind, c.close, lvl.price, eps));
        if was_broken && ratio + 1e-9 < MIN_INSIDE_RATIO {
            notes.push(format!(
                "{name} {:.*} bekas fake out, body {:.0}% di sisi range (minimal 50%)",
                dec,
                lvl.price,
                ratio * 100.0
            ));
            continue;
        }
        passed.push(((cur.close - lvl.price).abs(), kind, lvl, ratio));
    }
    if passed.is_empty() {
        return Err(notes.join("; "));
    }
    passed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    let (_, kind, lvl, ratio) = passed.swap_remove(0);
    Ok(make_setup(pair, Method::Trend, direction, kind, &lvl, ratio, cur, true))
}

#[cfg(test)]
pub(crate) mod testutil {
    use crate::model::Candle;

    pub const H4: i64 = 4 * 3600;
    pub const BASE: i64 = 1_760_000_000;
    pub const PAIR: &str = "EURUSD";

    pub fn candle(i: i64, o: f64, h: f64, l: f64, c: f64) -> Candle {
        let s = BASE + i * H4;
        Candle::new(s, s + H4, o, h, l, c)
    }
    pub fn bull(i: i64, close: f64) -> Candle {
        let o = close - 0.0020;
        candle(i, o, close + 0.0003, o - 0.0003, close)
    }
    pub fn bear(i: i64, close: f64) -> Candle {
        let o = close + 0.0020;
        candle(i, o, o + 0.0003, close - 0.0003, close)
    }
    pub fn doji(i: i64, price: f64) -> Candle {
        candle(i, price, price + 0.0002, price - 0.0002, price)
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    fn level_of(candles: &[Candle], kind: Kind) -> Option<Level> {
        let n = candles.len() as i64 - 1;
        find_level(PAIR, candles, kind, n, n, n, false)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // ---- pemilihan level ----

    #[test]
    fn touches_then_newest_inside_cluster() {
        let candles = vec![
            bull(0, 1.1260),
            bear(1, 1.1200),
            bull(2, 1.1262),
            bear(3, 1.1210),
            bull(4, 1.1258),
            bull(5, 1.1300),
            doji(6, 1.1230),
            doji(7, 1.1230),
            doji(8, 1.1230),
        ];
        let lvl = level_of(&candles, Kind::Resistance).unwrap();
        assert_eq!(lvl.touches, 3);
        assert!(close(lvl.price, 1.1258)); // close terbaru di cluster 3 sentuhan
        assert_eq!(lvl.index, 4);
    }

    #[test]
    fn most_touches_beats_newest() {
        let candles = vec![
            bull(0, 1.1300),
            bull(1, 1.1302),
            bull(2, 1.1250),
            doji(3, 1.1230),
            doji(4, 1.1230),
        ];
        let lvl = level_of(&candles, Kind::Resistance).unwrap();
        assert_eq!(lvl.touches, 2);
        assert!(close(lvl.price, 1.1302));
    }

    #[test]
    fn newest_beats_outermost() {
        let candles = vec![bull(0, 1.1300), bull(1, 1.1250), doji(2, 1.1230), doji(3, 1.1230)];
        assert!(close(level_of(&candles, Kind::Resistance).unwrap().price, 1.1250));
    }

    #[test]
    fn support_uses_bearish_closes() {
        let candles = vec![bear(0, 1.1200), bull(1, 1.1300), doji(2, 1.1250), doji(3, 1.1250)];
        assert!(close(level_of(&candles, Kind::Support).unwrap().price, 1.1200));
        assert!(level_of(&[bear(0, 1.1200), doji(1, 1.1250)], Kind::Resistance).is_none());
    }

    // ---- ketembus dan fake out ----

    fn broken(candles: &[Candle], pending_ok: bool) -> bool {
        let n = candles.len() - 1;
        is_broken(candles, Kind::Resistance, 1.1260, 0, n, n, 1e-9, pending_ok)
    }

    #[test]
    fn break_without_return_kills_level() {
        let mut v = vec![bull(0, 1.1260)];
        v.extend((1..9).map(|k| doji(k, 1.1300)));
        assert!(broken(&v, false));
    }

    #[test]
    fn fakeout_return_keeps_level() {
        let v = vec![bull(0, 1.1260), doji(1, 1.1300), doji(2, 1.1250), doji(3, 1.1250)];
        assert!(!broken(&v, false));
    }

    #[test]
    fn return_after_one_day_is_too_late() {
        let mut v = vec![bull(0, 1.1260)];
        v.extend((1..8).map(|k| doji(k, 1.1300)));
        v.push(doji(8, 1.1250));
        assert!(broken(&v, false));
    }

    #[test]
    fn wick_only_does_not_break() {
        let c = candle(1, 1.1250, 1.1300, 1.1245, 1.1255); // wick tembus, close di dalam
        assert!(!broken(&[bull(0, 1.1260), c, doji(2, 1.1250)], false));
    }

    #[test]
    fn pending_break_is_not_final_for_live_view() {
        let v = vec![bull(0, 1.1260), doji(1, 1.1300), doji(2, 1.1300)];
        assert!(broken(&v, false));
        assert!(!broken(&v, true)); // jendela fake out 6 candle belum habis
    }

    #[test]
    fn broken_level_is_replaced_by_remaining_one() {
        let mut v = vec![bull(0, 1.1260), bull(1, 1.1100)];
        v.extend((2..10).map(|k| doji(k, 1.1300)));
        assert!(level_of(&v, Kind::Resistance).is_none()); // 1.1100 juga ketembus close 1.1300 tanpa balik
    }

    // ---- rasio body di sisi range ----

    #[test]
    fn inside_ratio_cases() {
        let c = candle(0, 1.15950, 1.0, 1.0, 1.16700);
        assert!((inside_ratio(&c, Kind::Resistance, 1.16192) - 0.3227).abs() < 1e-3);
        let c = candle(0, 1.16100, 1.0, 1.0, 1.15872);
        assert!((inside_ratio(&c, Kind::Support, 1.15887) - 0.934).abs() < 1e-3);
        assert_eq!(inside_ratio(&doji(0, 1.1), Kind::Support, 1.0), 0.0);
    }

    // ---- setup lengkap (angka meniru screenshot EURUSD) ----

    fn reversal_candles() -> Vec<Candle> {
        vec![
            bull(0, 1.16229),
            doji(1, 1.1590),
            doji(2, 1.1590),
            doji(3, 1.1590),
            doji(4, 1.1590),
            candle(5, 1.15950, 1.16235, 1.15930, 1.16000),
            candle(6, 1.15990, 1.16100, 1.15980, 1.16020),
            candle(7, 1.16100, 1.16120, 1.15780, 1.15800),
        ]
    }

    #[test]
    fn consolidation_sell_limit_from_snr_line() {
        let s = evaluate(PAIR, &reversal_candles(), Direction::Bearish, Method::Konsolidasi).unwrap();
        assert_eq!(s.kind, Kind::Resistance);
        assert!(close(s.level, 1.16229));
        assert_eq!(s.order_name, "SELL LIMIT");
        assert_eq!(s.ref_label, RefLabel::Snr);
        assert!(!s.close_outside);
        assert!(close(s.entry, 1.16379)); // garis + 15 pips
        assert!((s.inside_pct - 100.0).abs() < 1e-9);
        assert!(s.order_valid);
    }

    #[test]
    fn consolidation_only_pairs_reversal_side() {
        let e = evaluate(PAIR, &reversal_candles(), Direction::Bullish, Method::Konsolidasi).unwrap_err();
        assert!(e.contains("support"), "{e}");
    }

    #[test]
    fn trend_sell_stop_from_close_outside() {
        let candles = vec![
            bear(0, 1.15887),
            doji(1, 1.1610),
            doji(2, 1.1610),
            doji(3, 1.1610),
            doji(4, 1.1610),
            candle(5, 1.16050, 1.16200, 1.16000, 1.16150),
            candle(6, 1.16140, 1.16190, 1.16100, 1.16160),
            candle(7, 1.16100, 1.16150, 1.15850, 1.15872),
        ];
        let s = evaluate(PAIR, &candles, Direction::Bearish, Method::Trend).unwrap();
        assert_eq!(s.kind, Kind::Support);
        assert_eq!(s.order_name, "SELL STOP");
        assert_eq!(s.ref_label, RefLabel::Close);
        assert!(s.close_outside);
        assert!(close(s.entry, 1.15722)); // close - 15 pips
        assert!(s.order_valid);
    }

    #[test]
    fn trend_bullish_over_50pct_outside_is_invalid() {
        let candles = vec![
            bull(0, 1.16192),
            doji(1, 1.1570),
            doji(2, 1.1570),
            doji(3, 1.1570),
            doji(4, 1.1570),
            candle(5, 1.15700, 1.15900, 1.15650, 1.15800),
            candle(6, 1.15790, 1.16000, 1.15750, 1.15950),
            candle(7, 1.15950, 1.16720, 1.15900, 1.16700),
        ];
        let e = evaluate(PAIR, &candles, Direction::Bullish, Method::Trend).unwrap_err();
        assert!(e.contains("32%"), "{e}");
    }

    #[test]
    fn wick_must_actually_reach_the_line() {
        let mut candles = reversal_candles();
        candles[5] = candle(5, 1.15950, 1.16200, 1.15930, 1.16000); // wick berhenti 2.9 pips di bawah garis
        let e = evaluate(PAIR, &candles, Direction::Bearish, Method::Konsolidasi).unwrap_err();
        assert!(e.contains("tidak menyentuh"), "{e}");
    }

    #[test]
    fn level_already_broken_before_signal_is_not_valid() {
        // close di atas resistance sejak candle 1 dan baru balik di candle sinyal (lebih dari 6 candle kemudian)
        let mut candles = vec![bull(0, 1.16229)];
        candles.extend((1..9).map(|k| doji(k, 1.1640)));
        candles.push(candle(9, 1.16400, 1.16420, 1.16380, 1.16410));
        candles.push(candle(10, 1.16400, 1.16420, 1.16000, 1.16300));
        candles.push(candle(11, 1.16350, 1.16380, 1.15780, 1.15800));
        let e = evaluate(PAIR, &candles, Direction::Bearish, Method::Konsolidasi).unwrap_err();
        assert!(e.contains("tidak ada resistance"), "{e}");
    }

    #[test]
    fn fakeout_candle_then_return_still_valid() {
        let mut candles = reversal_candles();
        candles[6] = candle(6, 1.16100, 1.16400, 1.16080, 1.16300); // fake out, lalu candle sinyal close balik ke dalam
        let s = evaluate(PAIR, &candles, Direction::Bearish, Method::Konsolidasi).unwrap();
        assert!(close(s.level, 1.16229));
    }

    #[test]
    fn order_signs() {
        let d = 0.0015;
        assert!(close(order(Direction::Bullish, Method::Trend, 1.1000, d).2, 1.1015));
        assert!(close(
            order(Direction::Bullish, Method::Konsolidasi, 1.1000, d).2,
            1.0985
        ));
        assert!(close(order(Direction::Bearish, Method::Trend, 1.1000, d).2, 1.0985));
        assert!(close(
            order(Direction::Bearish, Method::Konsolidasi, 1.1000, d).2,
            1.1015
        ));
    }

    #[test]
    fn jpy_distance_uses_jpy_pips() {
        assert_eq!(pip_size("USDJPY"), 0.01);
        let entry = order(
            Direction::Bullish,
            Method::Trend,
            150.000,
            distance_pips("USDJPY").unwrap() as f64 * pip_size("USDJPY"),
        )
        .2;
        assert!(close(entry, 150.200)); // 20 pips JPY = 0.20
    }

    #[test]
    fn unknown_pair_and_short_history() {
        assert!(evaluate("XAUUSD", &reversal_candles(), Direction::Bearish, Method::Trend).is_err());
        assert!(evaluate(PAIR, &reversal_candles()[..3], Direction::Bearish, Method::Trend).is_err());
    }

    // ---- sisi order ----

    #[test]
    fn order_is_valid_rules() {
        assert!(order_is_valid("BUY STOP", 1.1015, 1.1000, 0.0));
        assert!(!order_is_valid("BUY STOP", 1.0990, 1.1000, 0.0));
        assert!(order_is_valid("SELL STOP", 1.0985, 1.1000, 0.0));
        assert!(!order_is_valid("SELL STOP", 1.1010, 1.1000, 0.0));
        assert!(order_is_valid("SELL LIMIT", 1.1015, 1.1000, 0.0));
        assert!(order_is_valid("BUY LIMIT", 1.0985, 1.1000, 0.0));
    }

    #[test]
    fn trend_close_far_inside_snr_is_flagged() {
        let s = evaluate(PAIR, &reversal_candles(), Direction::Bearish, Method::Trend).unwrap();
        assert_eq!(s.order_name, "SELL STOP");
        assert!(close(s.entry, 1.16079));
        assert!(!s.order_valid);
    }

    // ---- metode TREND: SNR tersentuh = alert ----

    fn touch_pair_of_levels() -> Vec<Candle> {
        vec![
            bear(0, 1.1250),
            doji(1, 1.1300),
            doji(2, 1.1300),
            doji(3, 1.1300),
            doji(4, 1.1300),
        ]
    }

    #[test]
    fn trend_touch_bearish_through_support_sells_stop_below_close() {
        let mut c = touch_pair_of_levels();
        c.push(candle(5, 1.1262, 1.1270, 1.1230, 1.1236)); 
        let s = evaluate_touch(PAIR, &c).unwrap();
        assert_eq!(
            (s.direction, s.kind, s.method),
            (Direction::Bearish, Kind::Support, Method::Trend)
        );
        assert!(s.touch_only && s.close_outside && s.order_valid);
        assert_eq!(s.order_name, "SELL STOP");
        assert!(close(s.entry, 1.1221)); 
    }

    #[test]
    fn trend_touch_inside_uses_line_and_flags_wrong_side() {
        let mut c = touch_pair_of_levels();
        c.push(candle(5, 1.1290, 1.1295, 1.1248, 1.1255)); 
        let s = evaluate_touch(PAIR, &c).unwrap();
        assert_eq!(s.order_name, "SELL STOP");
        assert!(close(s.entry, 1.1235));
        assert!(s.order_valid && !s.close_outside);

        let mut c = touch_pair_of_levels();
        c.push(candle(5, 1.1252, 1.1330, 1.1248, 1.1320));
        let s = evaluate_touch(PAIR, &c).unwrap();
        assert_eq!(s.order_name, "BUY STOP");
        assert!(close(s.entry, 1.1265));
        assert!(!s.order_valid);
    }

    #[test]
    fn trend_touch_needs_real_touch_and_first_touch_only() {
        let mut c = touch_pair_of_levels();
        c.push(candle(5, 1.1290, 1.1295, 1.1251, 1.1260)); 
        let e = evaluate_touch(PAIR, &c).unwrap_err();
        assert!(e.contains("tidak menyentuh support"), "{e}");

        let mut c = touch_pair_of_levels();
        c.push(candle(5, 1.1290, 1.1295, 1.1248, 1.1255));
        c.push(candle(6, 1.1256, 1.1260, 1.1249, 1.1252));
        let e = evaluate_touch(PAIR, &c).unwrap_err();
        assert!(e.contains("sudah tersentuh candle sebelumnya"), "{e}");
    }

    #[test]
    fn trend_touch_doji_and_short_history() {
        let mut c = touch_pair_of_levels();
        c.push(candle(5, 1.1250, 1.1260, 1.1240, 1.1250));
        assert!(evaluate_touch(PAIR, &c).unwrap_err().contains("doji"));
        assert_eq!(evaluate_touch(PAIR, &c[..3]).unwrap_err(), "history candle kurang");
        assert_eq!(
            evaluate_touch("XAUUSD", &c).unwrap_err(),
            "pair tidak ada di tabel jarak"
        );
    }

    #[test]
    fn trend_touch_ignores_broken_level() {
        let mut c = vec![bear(0, 1.1250)];
        for i in 1..=8 {
            c.push(doji(i, 1.1200));
        }
        c.push(candle(9, 1.1190, 1.1260, 1.1185, 1.1250));
        assert!(evaluate_touch(PAIR, &c)
            .unwrap_err()
            .contains("tidak ada support yang berlaku"));
    }

    #[test]
    fn trend_touch_after_fake_out_needs_half_the_body_on_range_side() {
        let base = || {
            vec![
                bull(0, 1.1250),
                doji(1, 1.1200),
                doji(2, 1.1200),
                doji(3, 1.1200),
                doji(4, 1.1200),
                candle(5, 1.1245, 1.1275, 1.1240, 1.1270),
                candle(6, 1.1270, 1.1280, 1.1268, 1.1275),
            ]
        };
        let mut c = base();
        c.push(candle(7, 1.1290, 1.1292, 1.1235, 1.1245));
        let e = evaluate_touch(PAIR, &c).unwrap_err();
        assert!(e.contains("bekas fake out") && e.contains("11%"), "{e}");
        // body 47 pips, 35 pips di bawah garis (74%): lolos
        let mut c = base();
        c.push(candle(7, 1.1262, 1.1264, 1.1210, 1.1215));
        let s = evaluate_touch(PAIR, &c).unwrap();
        assert_eq!((s.direction, s.kind), (Direction::Bearish, Kind::Resistance));
        assert!(s.inside_pct > 70.0);
    }
}
