use crate::bot::Bot;
use crate::config::PAIRS;
use crate::message;
use crate::telegram::Telegram;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, IsTerminal};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const TERMINAL_HELP: &str = "Balas dari terminal:\n  /r teks          -> balas ke orang yang terakhir kirim pesan\n  /reply ID teks   -> kirim ke ID Telegram tertentu";

#[derive(Default)]
pub struct Chatter {
    names: Mutex<HashMap<String, String>>,
    last_sender: Mutex<Option<String>>,
}

pub fn parse_targets(tokens: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut targets: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for tok in tokens {
        let name: String = tok
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .collect::<String>()
            .to_uppercase();
        if name.is_empty() {
            continue;
        }
        if name == "ALL" {
            targets.extend(PAIRS.iter().map(|p| p.to_string()));
        } else if PAIRS.contains(&name.as_str()) {
            targets.push(name);
        } else if name.len() == 3
            && PAIRS
                .iter()
                .any(|p| p.starts_with(name.as_str()) || p.ends_with(name.as_str()))
        {
            targets.extend(
                PAIRS
                    .iter()
                    .filter(|p| p.starts_with(name.as_str()) || p.ends_with(name.as_str()))
                    .map(|p| p.to_string()),
            ); // mata uang, misal JPY
        } else {
            unknown.push(tok.to_string());
        }
    }
    let mut seen = std::collections::HashSet::new();
    targets.retain(|t| seen.insert(t.clone()));
    (targets, unknown)
}

fn log_incoming(chatter: &Chatter, bot: &Bot, msg: &Value, chat_id: &str, text: &str) {
    let sender = msg.get("from").cloned().unwrap_or(Value::Null);
    let chat = msg.get("chat").cloned().unwrap_or(Value::Null);
    let part = |k: &str| sender.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut name = [part("first_name"), part("last_name")]
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        name = chat.get("title").and_then(Value::as_str).unwrap_or("?").to_string();
    }
    let username = sender
        .get("username")
        .and_then(Value::as_str)
        .map(|u| format!(" (@{u})"))
        .unwrap_or_default();
    chatter
        .names
        .lock()
        .unwrap()
        .insert(chat_id.to_string(), format!("{name}{username}"));
    let status = if bot.state.chat_ids().iter().any(|c| c == chat_id) {
        "terdaftar"
    } else {
        "BELUM TERDAFTAR"
    };
    // buang karakter kontrol supaya isi pesan tidak bisa mengacaukan terminal
    let shown = if text.is_empty() {
        "<bukan teks: foto/stiker/file>"
    } else {
        text
    };
    let clean: String = shown
        .chars()
        .map(|c| if (c as u32) < 0x20 || c as u32 == 0x7f { ' ' } else { c })
        .take(300)
        .collect();
    log::info!("PESAN | {name}{username} [ID {chat_id}] {status}: {clean}");
}

pub fn handle_message(bot: &Bot, chatter: &Chatter, msg: &Value) {
    let chat_id = msg
        .get("chat")
        .and_then(|c| c.get("id"))
        .and_then(Value::as_i64)
        .map(|i| i.to_string())
        .unwrap_or_default();
    let text = msg.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if !chat_id.is_empty() {
        log_incoming(chatter, bot, msg, &chat_id, &text);
        if bot.state.chat_ids().first() != Some(&chat_id) {
            *chatter.last_sender.lock().unwrap() = Some(chat_id.clone());
        }
    }
    if chat_id.is_empty() || text.is_empty() {
        return;
    }

    let replaced = text.replace(',', " ");
    let parts: Vec<&str> = replaced.split_whitespace().collect();
    let Some(first) = parts.first() else { return };
    let cmd = first
        .trim_start_matches('/')
        .split('@')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let args = &parts[1..];
    let reply = |t: String| {
        bot.notifier.send(&t, std::slice::from_ref(&chat_id));
    };

    if !bot.state.chat_ids().iter().any(|c| c == &chat_id) {
        if cmd == "start" || cmd == "id" {
            reply(message::private(&chat_id));
        }
        return;
    }

    match cmd.as_str() {
        "on" | "off" => {
            if args.is_empty() {
                reply(message::usage(&cmd));
                return;
            }
            let (targets, unknown) = parse_targets(args);
            bot.state.set_enabled(&chat_id, &targets, cmd == "on");
            reply(message::toggle_reply(
                &cmd,
                &targets,
                &unknown,
                &bot.status_text(&chat_id),
            ));
        }
        "status" | "list" => reply(bot.status_text(&chat_id)),
        "id" => reply(message::my_id(&chat_id)),
        "help" | "start" => reply(message::help_message(&bot.status_text(&chat_id))),
        _ => {}
    }
}

pub fn poll_commands(bot: Arc<Bot>, chatter: Arc<Chatter>, tg: Arc<Telegram>) {
    loop {
        match tg.get_updates(bot.state.offset()) {
            Err(e) => {
                log::warn!("Polling error: {e}");
                std::thread::sleep(Duration::from_secs(5));
            }
            Ok(data) => {
                if data.get("ok").and_then(Value::as_bool) != Some(true) {
                    log::warn!("getUpdates error: {data}");
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                }
                let results = data
                    .get("result")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for upd in &results {
                    if let Some(id) = upd.get("update_id").and_then(Value::as_i64) {
                        bot.state.set_offset(id + 1);
                    }
                    let msg = upd.get("message").cloned().unwrap_or(Value::Null);
                    if catch_unwind(AssertUnwindSafe(|| handle_message(&bot, &chatter, &msg))).is_err() {
                        log::warn!("Gagal proses perintah: panic");
                    }
                }
                if !results.is_empty() {
                    bot.state.save();
                }
            }
        }
    }
}

// ------------------- BALAS DARI TERMINAL -------------------

fn split_max(line: &str, n: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while out.len() + 1 < n {
        match rest.find(char::is_whitespace) {
            Some(i) => {
                out.push(&rest[..i]);
                rest = rest[i..].trim_start();
            }
            None => break,
        }
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

fn send_owner_reply(bot: &Bot, chatter: &Chatter, target: &str, text: &str) {
    let who = chatter
        .names
        .lock()
        .unwrap()
        .get(target)
        .cloned()
        .unwrap_or_else(|| "?".into());
    if bot.notifier.send(&message::owner_reply(text), &[target.to_string()]) {
        log::info!(
            "BALAS | ke {who} [ID {target}]: {}",
            text.chars().take(300).collect::<String>()
        );
    } else {
        log::warn!("BALAS GAGAL | ke {who} [ID {target}] (dia belum /start bot, atau sudah memblokir bot)");
    }
}

pub fn handle_terminal_command(bot: &Bot, chatter: &Chatter, line: &str) {
    let line = line.trim();
    let Some(first) = line.split_whitespace().next() else {
        return;
    };
    let cmd = first.trim_start_matches('/').to_lowercase();
    match cmd.as_str() {
        "r" => {
            let parts = split_max(line, 2);
            let last = chatter.last_sender.lock().unwrap().clone();
            if parts.len() < 2 {
                log::info!("{TERMINAL_HELP}");
            } else if let Some(target) = last {
                send_owner_reply(bot, chatter, &target, parts[1]);
            } else {
                log::info!("Belum ada yang kirim pesan. Pakai: /reply ID teks");
            }
        }
        "reply" => {
            let parts = split_max(line, 3);
            if parts.len() < 3
                || !parts[1].trim_start_matches('-').chars().all(|c| c.is_ascii_digit())
                || parts[1].trim_start_matches('-').is_empty()
            {
                log::info!("{TERMINAL_HELP}");
            } else {
                send_owner_reply(bot, chatter, parts[1], parts[2]);
            }
        }
        _ => log::info!("{TERMINAL_HELP}"),
    }
}

pub fn terminal_input_loop(bot: Arc<Bot>, chatter: Arc<Chatter>) {
    if !std::io::stdin().is_terminal() {
        log::info!("Terminal tidak interaktif, fitur balas dari terminal dimatikan");
        return;
    }
    log::info!("{TERMINAL_HELP}");
    for line in std::io::stdin().lock().lines() {
        match line {
            Ok(l) => {
                if catch_unwind(AssertUnwindSafe(|| handle_terminal_command(&bot, &chatter, &l))).is_err() {
                    log::warn!("Gagal proses input terminal: panic");
                }
            }
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Settings;
    use crate::data::{BarSource, Fetcher};
    use crate::model::Bar;
    use crate::telegram::Notifier;
    use serde_json::json;

    struct NoData;
    impl BarSource for NoData {
        fn request(&self, _: &str, _: usize) -> Result<Vec<Bar>, String> {
            Ok(vec![])
        }
    }

    #[derive(Default)]
    struct Collect(Mutex<Vec<(String, Vec<String>)>>);
    impl Notifier for Collect {
        fn send(&self, text: &str, chat_ids: &[String]) -> bool {
            self.0.lock().unwrap().push((text.to_string(), chat_ids.to_vec()));
            true
        }
    }

    fn setup() -> (Bot, Arc<Collect>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let out = Arc::new(Collect::default());
        let settings = Settings {
            token: String::new(),
            chat_ids: vec!["100".into(), "200".into()],
            require_snr: true,
            state_file: dir.path().join("state.json"),
            cache_file: dir.path().join("cache.json"),
            seasonality_file: dir.path().join("s.csv"),
        };
        let bot = Bot::new(settings, Fetcher::new(Box::new(NoData)), out.clone());
        (bot, out, dir)
    }

    fn msg(chat: i64, text: &str) -> Value {
        json!({"chat": {"id": chat}, "from": {"first_name": "Budi", "username": "budi"}, "text": text})
    }

    #[test]
    fn parse_targets_cases() {
        let (t, u) = parse_targets(&["eurusd", "GBPUSD,", "xyz", "eurusd"]);
        assert_eq!(t, vec!["EURUSD", "GBPUSD"]);
        assert_eq!(u, vec!["xyz"]);
        let (t, _) = parse_targets(&["jpy"]);
        assert_eq!(t.len(), 7);
        assert!(t.iter().all(|p| p.contains("JPY")));
        let (t, u) = parse_targets(&["dch", "eur"]);
        assert_eq!(u, vec!["dch"]); // potongan nama pair bukan mata uang
        assert!(t.iter().all(|p| p.contains("EUR")) && t.len() == 4);
        let (t, _) = parse_targets(&["all"]);
        assert_eq!(t.len(), 15);
        let (t, u) = parse_targets(&["123", "---"]);
        assert!(t.is_empty() && u.is_empty());
    }

    #[test]
    fn off_and_on_update_state_and_reply() {
        let (bot, out, _d) = setup();
        let chatter = Chatter::default();
        handle_message(&bot, &chatter, &msg(100, "/off eurusd,gbpusd"));
        assert!(!bot.state.is_enabled("100", "EURUSD") && bot.state.is_enabled("200", "EURUSD"));
        let sent = out.0.lock().unwrap().clone();
        assert!(sent[0].0.starts_with("🔴 OFF: EURUSD, GBPUSD"));
        assert_eq!(sent[0].1, vec!["100"]);
        handle_message(&bot, &chatter, &msg(100, "/on all"));
        assert!(bot.state.is_enabled("100", "EURUSD"));
    }

    #[test]
    fn unknown_tokens_are_html_escaped_in_reply() {
        let (bot, out, _d) = setup();
        handle_message(&bot, &Chatter::default(), &msg(100, "/on <b"));
        let sent = out.0.lock().unwrap().clone();
        assert!(sent[0].0.contains("tidak dikenal: &lt;b"), "{}", sent[0].0);
    }

    #[test]
    fn commands_with_bot_suffix_and_usage() {
        let (bot, out, _d) = setup();
        let chatter = Chatter::default();
        handle_message(&bot, &chatter, &msg(100, "/off@MyBot"));
        assert!(out.0.lock().unwrap()[0].0.starts_with("Contoh: /off eurusd"));
        handle_message(&bot, &chatter, &msg(100, "/status"));
        assert!(out.0.lock().unwrap()[1].0.contains("Status alert kamu"));
        handle_message(&bot, &chatter, &msg(100, "/id"));
        assert!(out.0.lock().unwrap()[2].0.contains("<code>100</code>"));
        handle_message(&bot, &chatter, &msg(100, "/help"));
        assert!(out.0.lock().unwrap()[3].0.contains("Perintah"));
    }

    #[test]
    fn unregistered_user_only_gets_id() {
        let (bot, out, _d) = setup();
        let chatter = Chatter::default();
        handle_message(&bot, &chatter, &msg(999, "/off eurusd"));
        assert!(out.0.lock().unwrap().is_empty());
        handle_message(&bot, &chatter, &msg(999, "/start"));
        let sent = out.0.lock().unwrap().clone();
        assert!(sent[0].0.contains("<code>999</code>") && sent[0].1 == vec!["999"]);
        assert_eq!(chatter.last_sender.lock().unwrap().as_deref(), Some("999"));
    }

    #[test]
    fn non_text_and_malformed_messages_are_ignored() {
        let (bot, out, _d) = setup();
        let chatter = Chatter::default();
        handle_message(&bot, &chatter, &json!({"chat": {"id": 100}, "photo": []}));
        handle_message(&bot, &chatter, &json!({}));
        handle_message(&bot, &chatter, &Value::Null);
        assert!(out.0.lock().unwrap().is_empty());
    }

    #[test]
    fn terminal_reply_commands() {
        let (bot, out, _d) = setup();
        let chatter = Chatter::default();
        handle_terminal_command(&bot, &chatter, "/r halo"); // belum ada pengirim
        assert!(out.0.lock().unwrap().is_empty());
        handle_message(&bot, &chatter, &msg(999, "/start"));
        out.0.lock().unwrap().clear();
        handle_terminal_command(&bot, &chatter, "/r  halo   dunia ");
        handle_terminal_command(&bot, &chatter, "/reply -100123 test <b>");
        handle_terminal_command(&bot, &chatter, "/reply abc test"); // ID bukan angka: tampilkan bantuan
        let sent = out.0.lock().unwrap().clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent[0],
            (
                "💬 <b>Atmin say:</b>\nhalo   dunia".to_string(),
                vec!["999".to_string()]
            )
        );
        assert_eq!(sent[1].1, vec!["-100123"]);
        assert!(sent[1].0.contains("test &lt;b&gt;"));
    }

    #[test]
    fn split_max_keeps_remainder() {
        assert_eq!(split_max("r  a b  c", 2), vec!["r", "a b  c"]);
        assert_eq!(split_max("reply 12 a b", 3), vec!["reply", "12", "a b"]);
        assert_eq!(split_max("r", 2), vec!["r"]);
    }
}
