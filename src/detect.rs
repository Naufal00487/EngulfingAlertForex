use crate::config::{min_net_body_pips, BODY_FACTOR, MIN_BODY_RATIO};
use crate::model::{pip_size, round_to, Candle, Direction};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    pub kind: Direction,
    pub cur_body: f64,
    pub prev_body: f64,
    pub prev2_body: f64,
}

pub fn detect_engulfing(candles: &[Candle]) -> Option<Signal> {
    let n = candles.len();
    if n < 3 {
        return None;
    }
    let (prev2, prev, cur) = (&candles[n - 3], &candles[n - 2], &candles[n - 1]);
    let cur_body = cur.body();
    if cur_body == 0.0 {
        return None;
    }
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(cur_body > prev.body().max(prev2.body()) * MIN_BODY_RATIO) {
        return None;
    }
    let edges = [prev.open, prev.close, prev2.open, prev2.close];
    let body_top = edges.iter().cloned().fold(f64::MIN, f64::max);
    let body_bottom = edges.iter().cloned().fold(f64::MAX, f64::min);
    let bullish = cur.close > cur.open && cur.close > body_top;
    let bearish = cur.close < cur.open && cur.close < body_bottom;
    let kind = if bullish {
        Direction::Bullish
    } else if bearish {
        Direction::Bearish
    } else {
        return None;
    };
    Some(Signal {
        kind,
        cur_body,
        prev_body: prev.body(),
        prev2_body: prev2.body(),
    })
}

pub fn net_body_pips(candle: &Candle, pair: &str) -> f64 {
    round_to(candle.body() / pip_size(pair) * BODY_FACTOR, 2)
}

pub fn body_filter(pair: &str, candle: &Candle) -> (bool, f64, u32) {
    let net = net_body_pips(candle, pair);
    let limit = min_net_body_pips(pair);
    (net >= limit as f64, net, limit)
}

pub fn body_ratio(sig: &Signal) -> f64 {
    let base = sig.prev_body.max(sig.prev2_body);
    if base > 0.0 {
        (sig.cur_body / base).min(99.99)
    } else {
        99.99
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(o: f64, h: f64, l: f64, cl: f64) -> Candle {
        Candle::new(0, 14400, o, h, l, cl)
    }

    #[test]
    fn bullish_engulfing_basic() {
        let v = [
            c(1.1000, 1.1010, 1.0990, 1.1005),
            c(1.1005, 1.1012, 1.0995, 1.1000),
            c(1.0990, 1.1060, 1.0985, 1.1050),
        ];
        let s = detect_engulfing(&v).unwrap();
        assert_eq!(s.kind, Direction::Bullish);
        assert!(s.cur_body > s.prev_body);
    }

    #[test]
    fn bearish_engulfing_basic() {
        let v = [
            c(1.1000, 1.1010, 1.0990, 1.0995),
            c(1.0995, 1.1005, 1.0985, 1.1000),
            c(1.1010, 1.1015, 1.0940, 1.0950),
        ];
        assert_eq!(detect_engulfing(&v).unwrap().kind, Direction::Bearish);
    }

    #[test]
    fn close_must_pass_body_edge() {
        // body lebih besar, tapi close belum melewati body tertinggi 2 candle sebelumnya
        let v = [
            c(1.1000, 1.1100, 1.0990, 1.1090),
            c(1.1090, 1.1100, 1.1000, 1.1010),
            c(1.1000, 1.1085, 1.0995, 1.1080),
        ];
        assert!(detect_engulfing(&v).is_none());
    }

    #[test]
    fn needs_three_candles_and_nonzero_body() {
        assert!(detect_engulfing(&[c(1.0, 1.0, 1.0, 1.0)]).is_none());
        let v = [c(1.0, 1.0, 1.0, 1.0), c(1.0, 1.0, 1.0, 1.0), c(1.0, 1.1, 0.9, 1.0)];
        assert!(detect_engulfing(&v).is_none());
    }

    #[test]
    fn body_filter_matches_readme_examples() {
        // USDJPY: body 40 pips -> sisa 20 -> lolos (sama dengan batas tetap lolos)
        let pass = c(150.000, 150.5, 149.9, 150.400);
        let (ok, net, limit) = body_filter("USDJPY", &pass);
        assert!(ok && net == 20.0 && limit == 20, "{ok} {net} {limit}");
        // body 39,9 pips -> sisa 19,95 -> tidak lolos
        let fail = c(150.000, 150.5, 149.9, 150.399);
        let (ok, net, _) = body_filter("USDJPY", &fail);
        assert!(!ok && (net - 19.95).abs() < 1e-9);
    }

    #[test]
    fn exact_limit_is_not_lost_to_float_error() {
        // EURUSD batas 15: body 30 pips = 0.0030 -> sisa persis 15
        let cd = c(1.10000, 1.1040, 1.0990, 1.10300);
        assert!(body_filter("EURUSD", &cd).0);
    }

    #[test]
    fn ratio_is_capped_for_doji_neighbours() {
        let s = Signal {
            kind: Direction::Bullish,
            cur_body: 0.003,
            prev_body: 0.0,
            prev2_body: 0.0,
        };
        assert_eq!(body_ratio(&s), 99.99);
        let s = Signal {
            kind: Direction::Bullish,
            cur_body: 0.003,
            prev_body: 0.001,
            prev2_body: 0.0005,
        };
        assert!((body_ratio(&s) - 3.0).abs() < 1e-9);
    }
}
