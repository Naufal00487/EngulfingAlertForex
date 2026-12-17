use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_N: u32 = 4;

fn default_n() -> u32 {
    DEFAULT_N
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Candle {
    pub start: i64,
    pub end: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    #[serde(default = "default_n")]
    pub n: u32,
    #[serde(skip)]
    pub last_bar: i64,
}

impl Candle {
    pub fn new(start: i64, end: i64, open: f64, high: f64, low: f64, close: f64) -> Candle {
        Candle {
            start,
            end,
            open,
            high,
            low,
            close,
            n: DEFAULT_N,
            last_bar: 0,
        }
    }

    pub fn body(&self) -> f64 {
        (self.close - self.open).abs()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Bullish,
    Bearish,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Bullish => "BULLISH",
            Direction::Bearish => "BEARISH",
        }
    }
}

pub fn is_jpy(pair: &str) -> bool {
    pair.ends_with("JPY")
}

pub fn pip_size(pair: &str) -> f64 {
    if is_jpy(pair) {
        0.01
    } else {
        0.0001
    }
}

pub fn decimals(pair: &str) -> usize {
    if is_jpy(pair) {
        3
    } else {
        5
    }
}

pub fn round_to(x: f64, dec: usize) -> f64 {
    format!("{:.*}", dec, x).parse().unwrap_or(x)
}

pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_epoch_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
