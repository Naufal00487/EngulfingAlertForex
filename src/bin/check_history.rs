use engulfing::commands::parse_targets;
use engulfing::config::*;
use engulfing::data::{BarSource, Biquote, Fetcher};
use engulfing::history::{closed_candles, print_candles, print_levels, print_signals, Ctx};
use engulfing::logger;
use engulfing::model::{now_epoch, Bar};
use engulfing::seasonality::Seasonality;
use engulfing::snr;
use engulfing::store::Store;
use std::time::Duration;

const USAGE: &str = "\
Cek riwayat sinyal engulfing 4H + SNR dari data asli (tidak mengirim ke Telegram).

Pemakaian: check-history [PAIR...] [opsi]

  PAIR              eurusd gbpjpy jpy all (kosong = semua pair)
  --range 5d|7d|60d berapa hari ke belakang sinyal ditampilkan (default 7d)
  --candles N       tampilkan N candle 4H terakhir untuk dicocokkan dengan chart
  --snr             tampilkan resistance dan support yang berlaku sekarang
  --offline         jangan ambil data baru, pakai cache saja (berguna kalau biquote lagi tidak bisa dihubungi)
  -v, --verbose     tampilkan juga engulfing yang tidak terkonfirmasi SNR beserta alasannya
  -h, --help        bantuan ini";

struct Args {
    pairs: Vec<String>,
    range: String,
    candles: Option<usize>,
    snr: bool,
    verbose: bool,
    offline: bool,
}

fn parse_args(argv: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args {
        pairs: vec![],
        range: "7d".into(),
        candles: None,
        snr: false,
        verbose: false,
        offline: false,
    };
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        match flag {
            "-h" | "--help" => return Ok(None),
            "-v" | "--verbose" => a.verbose = true,
            "--offline" => a.offline = true,
            "--snr" => a.snr = true,
            "--range" => {
                let v = inline
                    .or_else(|| it.next().cloned())
                    .ok_or("--range butuh nilai (5d, 7d, atau 60d)")?;
                if !RANGES.contains(&v.as_str()) {
                    return Err(format!("--range tidak valid: {v} (pilihan: {})", RANGES.join(", ")));
                }
                a.range = v;
            }
            "--candles" => {
                let v = inline.or_else(|| it.next().cloned()).ok_or("--candles butuh angka")?;
                a.candles = Some(v.parse().map_err(|_| format!("--candles harus angka: {v}"))?);
            }
            f if f.starts_with('-') && f.len() > 1 => return Err(format!("opsi tidak dikenal: {f}")),
            _ => a.pairs.push(arg.clone()),
        }
    }
    Ok(Some(a))
}

struct Offline;

impl BarSource for Offline {
    fn request(&self, _pair: &str, _limit: usize) -> Result<Vec<Bar>, String> {
        Err("mode offline".into())
    }
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    logger::init();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(Some(a)) => a,
        Ok(None) => {
            println!("{USAGE}");
            return 0;
        }
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return 2;
        }
    };

    let settings = Settings::from_env();
    let targets: Vec<String> = if args.pairs.is_empty() {
        PAIRS.iter().map(|p| p.to_string()).collect()
    } else {
        let tokens: Vec<&str> = args.pairs.iter().map(String::as_str).collect();
        let (targets, unknown) = parse_targets(&tokens);
        if !unknown.is_empty() {
            println!("Pair tidak dikenal: {}", unknown.join(", "));
        }
        if targets.is_empty() {
            return 1;
        }
        targets
    };

    let fetcher = if args.offline {
        Fetcher::new(Box::new(Offline))
    } else {
        Fetcher::new(Box::new(Biquote::new()))
    };
    let store = Store::new(settings.cache_file.clone());
    let seasonality = Seasonality::from_file(settings.seasonality_file.clone());
    let ctx = Ctx {
        seasonality: &seasonality,
        require_snr: settings.require_snr,
    };

    println!(
        "Pengaturan: candle 4H anchor jam {CANDLE_ANCHOR_HOUR}:00 America/New_York | MIN_BODY_RATIO={MIN_BODY_RATIO:?} | \
         sisa body = body x {BODY_FACTOR:?} (harus >= batas pair) | \
         SNR: lookback {} hari, fake out {} candle, body minimal {:.0}% di sisi range, wajib SNR={} | \
         sinyal {} terakhir",
        snr::LOOKBACK_DAYS,
        snr::FAKEOUT_CANDLES,
        snr::MIN_INSIDE_RATIO * 100.0,
        settings.require_snr,
        args.range,
    );

    let mut summary: Vec<(String, usize)> = Vec::new();
    let mut failed = 0usize;
    for (k, pair) in targets.iter().enumerate() {
        if k > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        let now = now_epoch();
        match closed_candles(pair, &fetcher, &store, now) {
            Err(e) => {
                println!("\n=== {pair}: GAGAL ambil data ({e}) ===");
                failed += 1;
            }
            Ok(candles) if candles.len() < 3 => {
                println!("\n=== {pair}: data candle kurang ({} candle) ===", candles.len());
                failed += 1;
            }
            Ok(candles) => {
                if args.snr {
                    print_levels(&ctx, pair, &candles);
                } else if let Some(n) = args.candles {
                    print_candles(&ctx, pair, &candles, n);
                } else {
                    let n = print_signals(&ctx, pair, &candles, range_days(&args.range), args.verbose, now);
                    summary.push((pair.clone(), n));
                }
            }
        }
    }

    if summary.len() > 1 {
        println!("\n--- Ringkasan ---");
        for (pair, n) in &summary {
            println!("  {pair}: {n} sinyal");
        }
        println!(
            "  TOTAL: {} sinyal dari {} pair",
            summary.iter().map(|(_, n)| n).sum::<usize>(),
            summary.len()
        );
    }

    if args.candles.is_some() && !args.snr {
        println!("\nCocokkan Open/High/Low/Close dan jam close di atas dengan chart 4H lu (zona waktu WIB).");
        println!("Kalau jamnya meleset, ubah CANDLE_ANCHOR_HOUR di src/config.rs lalu build ulang.");
    }

    if failed == targets.len() {
        println!("\nSemua pair gagal. Cek koneksi internet lu, lalu coba lagi.");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Option<Args>, String> {
        parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parses_flags_and_pairs() {
        let a = p(&["eurusd", "jpy", "--range", "60d", "--candles=12", "--snr", "-v"])
            .unwrap()
            .unwrap();
        assert_eq!(a.pairs, vec!["eurusd", "jpy"]);
        assert_eq!(
            (a.range.as_str(), a.candles, a.snr, a.verbose),
            ("60d", Some(12), true, true)
        );
        let d = p(&[]).unwrap().unwrap();
        assert_eq!((d.range.as_str(), d.candles, d.snr), ("7d", None, false));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&["--range", "30d"]).is_err());
        assert!(p(&["--range"]).is_err());
        assert!(p(&["--candles", "abc"]).is_err());
        assert!(p(&["--nope"]).is_err());
        assert!(p(&["-h"]).unwrap().is_none());
        assert!(p(&["--offline", "eurusd"]).unwrap().unwrap().offline);
    }
}
