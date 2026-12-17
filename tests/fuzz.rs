use engulfing::config::PAIRS;
use engulfing::detect::detect_engulfing;
use engulfing::model::{decimals, pip_size, Candle, Direction};
use engulfing::snr::{self, distance_pips, Kind, Method, OrderType};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64) / ((1u64 << 31) as f64)
    }
    fn gauss(&mut self) -> f64 {
        (0..6).map(|_| self.next()).sum::<f64>() - 3.0
    }
}

fn series(pair: &str, seed: u64, n: usize) -> Vec<Candle> {
    let mut r = Rng(seed);
    let pip = pip_size(pair);
    let dec = decimals(pair);
    let round = |x: f64| {
        let m = 10f64.powi(dec as i32);
        (x * m).round() / m
    };
    let mut price = if pair.ends_with("JPY") { 150.0 } else { 1.1 };
    let start = 1_760_000_000 - (1_760_000_000 % 14400) + 3600;
    let mut out = Vec::new();
    for k in 0..n {
        let vol = [0.0, 2.0, 6.0, 15.0, 35.0, 70.0][(r.next() * 6.0) as usize % 6] * pip;
        let o = price;
        let c = round(o + r.gauss() * vol);
        let h = round(o.max(c) + r.next() * vol);
        let l = round(o.min(c) - r.next() * vol);
        let s = start + k as i64 * 14400;
        out.push(Candle::new(s, s + 14400, round(o), h, l, c));
        price = c;
        if r.next() < 0.03 {
            price = round(price + (r.next() - 0.5) * 80.0 * pip);
        }
    }
    out
}

fn idx_of(candles: &[Candle], end: i64) -> usize {
    candles
        .iter()
        .position(|c| c.end == end)
        .expect("candle pembentuk level ada")
}

fn broken_before(candles: &[Candle], kind: Kind, level: f64, formed: usize, i: usize) -> bool {
    let out = |p: f64| match kind {
        Kind::Resistance => p > level,
        Kind::Support => p < level,
    };
    for k in formed + 1..i {
        if out(candles[k].close) {
            let end = (k + 6).min(i);
            if !((k + 1)..=end).any(|j| !out(candles[j].close)) {
                return true;
            }
        }
    }
    false
}

fn check_order(pair: &str, s: &snr::Setup, close: f64) {
    let dist = distance_pips(pair).unwrap() as f64 * pip_size(pair);
    let tol = pip_size(pair) * 0.01;
    let expect_ref = if s.close_outside { close } else { s.level };
    assert!((s.ref_price - expect_ref).abs() < tol, "{pair}: referensi salah");
    let up = matches!(s.order_name, "BUY STOP" | "SELL LIMIT");
    let want = if up { s.ref_price + dist } else { s.ref_price - dist };
    assert!(
        (s.entry - want).abs() < pip_size(pair) * 0.51,
        "{pair}: entry {} != {}",
        s.entry,
        want
    );
    match s.method {
        Method::Trend => assert_eq!(s.order_type, OrderType::Stop),
        Method::Konsolidasi => assert_eq!(s.order_type, OrderType::Limit),
    }
    let buy = s.direction == Direction::Bullish;
    assert_eq!(buy, s.order_name.starts_with("BUY"), "{pair}: arah order");
}

#[test]
#[ignore]
fn snr_properties_hold_on_random_series() {
    let (mut evals, mut oks, mut touch_oks) = (0u64, 0u64, 0u64);
    let pairs: Vec<&str> = PAIRS.iter().copied().step_by(3).collect(); // 5 pair, campuran JPY dan non-JPY
    for (pi, pair) in pairs.iter().enumerate() {
        for seed in 0..3u64 {
            let cs = series(pair, seed * 7919 + pi as u64 * 131 + 1, 220);
            for i in 3..cs.len() {
                let sub = &cs[..=i];
                let cur = &cs[i];
                let eps = pip_size(pair) * 0.001;
                let _ = detect_engulfing(&sub[i - 2..]);

                for method in [Method::Trend, Method::Konsolidasi] {
                    for dir in [Direction::Bullish, Direction::Bearish] {
                        evals += 1;
                        let Ok(s) = snr::evaluate(pair, sub, dir, method) else {
                            continue;
                        };
                        oks += 1;
                        let f = idx_of(sub, s.level_time);
                        assert!(f + 3 <= i, "{pair}: level dibentuk candle {f} terlalu dekat ke {i}");
                        assert!((sub[f].close - s.level).abs() < 1e-12);
                        assert!(
                            !broken_before(sub, s.kind, s.level, f, i),
                            "{pair}@{i}: level sudah ketembus"
                        );
                        let trio = &sub[i - 2..=i];
                        assert!(trio.iter().any(|c| c.low - eps <= s.level && s.level <= c.high + eps));
                        if method == Method::Konsolidasi {
                            let want = if dir == Direction::Bullish {
                                Kind::Support
                            } else {
                                Kind::Resistance
                            };
                            assert_eq!(s.kind, want);
                        }
                        assert!(s.inside_pct + 1e-6 >= 50.0);
                        check_order(pair, &s, cur.close);
                    }
                }

                if let Ok(s) = snr::evaluate_touch(pair, sub) {
                    touch_oks += 1;
                    assert!(s.touch_only && s.method == Method::Trend);
                    let color = if cur.close > cur.open {
                        Direction::Bullish
                    } else {
                        Direction::Bearish
                    };
                    assert!(
                        cur.close != cur.open && s.direction == color,
                        "{pair}@{i}: arah bukan warna candle"
                    );
                    assert!(
                        cur.low - eps <= s.level && s.level <= cur.high + eps,
                        "{pair}@{i}: tidak menyentuh"
                    );
                    let prev = &sub[i - 1];
                    assert!(
                        !(prev.low - eps <= s.level && s.level <= prev.high + eps),
                        "{pair}@{i}: sentuhan ulang"
                    );
                    let f = idx_of(sub, s.level_time);
                    assert!(f + 3 <= i);
                    let broke = sub[f + 1..i].iter().any(|c| match s.kind {
                        Kind::Resistance => c.close > s.level,
                        Kind::Support => c.close < s.level,
                    });
                    if broke {
                        assert!(
                            s.inside_pct + 1e-6 >= 50.0,
                            "{pair}@{i}: bekas fake out tapi body {:.0}%",
                            s.inside_pct
                        );
                    }
                    assert!(
                        !broken_before(sub, s.kind, s.level, f, i),
                        "{pair}@{i}: level sudah ketembus"
                    );
                    let formed_ok = match s.kind {
                        Kind::Resistance => sub[f].close > sub[f].open,
                        Kind::Support => sub[f].close < sub[f].open,
                    };
                    assert!(formed_ok, "{pair}: garis dari candle berwarna salah");
                    check_order(pair, &s, cur.close);
                }
            }
        }
    }
    eprintln!("evaluasi={evals} lolos_konfirmasi={oks} lolos_touch={touch_oks}");
    assert!(oks > 50 && touch_oks > 50, "data uji terlalu sepi untuk bermakna");
}
