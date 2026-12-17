use chrono::{Datelike, Utc};
use engulfing::bot::{next_boundary, Bot};
use engulfing::commands::{poll_commands, terminal_input_loop, Chatter};
use engulfing::config::{wib, Settings, PAIRS, SCAN_DELAY};
use engulfing::data::{bucket_start_epoch, Biquote, Fetcher};
use engulfing::model::{now_epoch, now_epoch_f64};
use engulfing::telegram::{Notifier, Telegram};
use engulfing::{logger, message};
use std::sync::Arc;
use std::time::Duration;

const CATCHUP_SEC: i64 = 20 * 60;

fn main() {
    logger::init();
    let settings = Settings::from_env();
    if !settings.token.contains(':') || settings.chat_ids.is_empty() {
        eprintln!("TELEGRAM_TOKEN atau CHAT_IDS belum diisi. Isi lewat environment variable atau file .env (lihat .env.example).");
        std::process::exit(1);
    }

    let tg = Arc::new(Telegram::new(settings.token.clone()));
    let bot = Arc::new(Bot::new(settings, Fetcher::new(Box::new(Biquote::new())), tg.clone()));
    bot.state.load();
    if let Err(e) = tg.set_my_commands(&message::BOT_COMMANDS) {
        log::warn!("Gagal mendaftarkan daftar perintah: {e}");
    }

    let chatter = Arc::new(Chatter::default());
    {
        let (bot, chatter, tg) = (bot.clone(), chatter.clone(), tg.clone());
        std::thread::spawn(move || poll_commands(bot, chatter, tg));
    }
    {
        let (bot, chatter) = (bot.clone(), chatter.clone());
        std::thread::spawn(move || terminal_input_loop(bot, chatter));
    }

    let owner = bot.settings.chat_ids[0].clone();
    let mut notes = vec![bot.warmup()];
    if bot.settings.require_snr {
        let month = Utc::now().with_timezone(&wib()).month();
        let problems = bot.seasonality.check(&PAIRS, month);
        for p in &problems {
            log::warn!("seasonality.csv: {p}");
        }
        if !problems.is_empty() {
            notes.push(message::seasonality_note(&problems));
        }
    }
    let note = notes
        .into_iter()
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    tg.send(
        &message::startup(&bot.status_text(&owner), &note),
        std::slice::from_ref(&owner),
    );

    let last_close = bucket_start_epoch(now_epoch());
    if now_epoch() - last_close < CATCHUP_SEC {
        log::info!(
            "Restart tepat setelah close candle, memeriksa candle {} dulu",
            engulfing::history::wib_fmt(last_close, "%d %b %H:%M")
        );
        bot.scan_round(last_close);
    }

    loop {
        let boundary = next_boundary(now_epoch());
        log::info!(
            "Close candle 4H berikutnya: {} WIB",
            engulfing::history::wib_fmt(boundary, "%d %b %H:%M")
        );
        let target = (boundary + SCAN_DELAY) as f64;
        loop {
            let now = now_epoch_f64();
            if now >= target {
                break;
            }
            std::thread::sleep(Duration::from_secs_f64((target - now).clamp(0.5, 30.0)));
        }
        bot.scan_round(boundary);
    }
}
