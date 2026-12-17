use crate::model::Direction;
use crate::snr::{Kind, Method, RefLabel, Setup};
use chrono::{DateTime, FixedOffset};

pub const EMPTY_LIST: &str = "-";

pub const HELP_TEXT: &str = "<b>Perintah (berlaku untuk kamu saja):</b>\n\
/off eurusd → matikan alert pair\n\
/on eurusd → hidupkan alert pair\n\
/off eurusd gbpusd → beberapa pair sekaligus\n\
/off jpy → semua pair yang ada JPY\n\
/off all | /on all → semua pair\n\
/status → lihat pair ON/OFF\n\
/id → lihat ID Telegram kamu";

pub const BOT_COMMANDS: [(&str, &str); 5] = [
    ("on", "Hidupkan alert pair, contoh: /on eurusd"),
    ("off", "Matikan alert pair, contoh: /off eurusd"),
    ("status", "Lihat pair ON/OFF"),
    ("id", "Lihat ID Telegram kamu"),
    ("help", "Bantuan"),
];

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

pub struct AlertData<'a> {
    pub pair: &'a str,
    pub direction: Direction,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub dec: usize,
    pub body_pips: f64,
    pub ratio: f64,
    pub close_time: DateTime<FixedOffset>,
    pub setup: Option<&'a Setup>,
}

fn method_label(m: Method) -> &'static str {
    match m {
        Method::Trend => "TREND (stop order)",
        Method::Konsolidasi => "KONSOLIDASI (pending order)",
    }
}

fn ref_label(r: RefLabel) -> &'static str {
    match r {
        RefLabel::Close => "Close candle",
        RefLabel::Snr => "Garis SNR",
    }
}

pub fn alert(a: &AlertData) -> String {
    let d = a.dec;
    let emoji = match a.direction {
        Direction::Bullish => "🟢",
        Direction::Bearish => "🔴",
    };
    let label = a.direction.as_str();
    let ct = a.close_time.format("%d %b %H:%M");
    match a.setup {
        None => format!(
            "{emoji} <b>{label} ENGULFING 4H</b>\n<b>{pair}</b>\n\n\
             Open  : {open:.d$}\nHigh  : {high:.d$}\nLow   : {low:.d$}\nClose : {close:.d$}\n\n\
             Body  : {bp:.1} pips ({ratio:.2}x dari 2 candle sebelumnya)\n\
             Close candle: {ct} WIB",
            pair = a.pair,
            open = a.open,
            high = a.high,
            low = a.low,
            close = a.close,
            bp = a.body_pips,
            ratio = a.ratio,
            d = d,
        ),
        Some(s) if s.touch_only => {
            let sign = if s.entry > s.ref_price { "+" } else { "-" };
            let side = match a.direction {
                Direction::Bullish => "BUY",
                Direction::Bearish => "SELL",
            };
            let warning = if s.order_valid {
                String::new()
            } else {
                format!(
                    "⚠️ <b>Entry ada di sisi yang salah dari close ({close:.d$}), \
                     order ini tidak valid kalau dipasang apa adanya. Cek manual.</b>\n",
                    close = a.close,
                    d = d,
                )
            };
            format!(
                "{emoji} <b>{side} | SNR TERSENTUH 4H</b>\n<b>{pair}</b> | Metode {method}\n\n\
                 Open  : {open:.d$}\nHigh  : {high:.d$}\nLow   : {low:.d$}\nClose : {close:.d$}\n\n\
                 SNR   : {kind} {level:.d$} ({touches}x sentuh)\n\
                 Close {close_pos} SNR\n\n\
                 📌 <b>{order} @ {entry:.d$}</b>\n\
                 {refl} {sign} {distance} pips\n\
                 {warning}Close candle: {ct} WIB",
                pair = a.pair,
                method = method_label(s.method),
                open = a.open,
                high = a.high,
                low = a.low,
                close = a.close,
                kind = match s.kind {
                    Kind::Resistance => "Resistance",
                    Kind::Support => "Support",
                },
                level = s.level,
                touches = s.touches,
                close_pos = if s.close_outside { "di luar" } else { "di dalam" },
                order = s.order_name,
                entry = s.entry,
                refl = ref_label(s.ref_label),
                distance = s.distance_pips,
                d = d,
            )
        }
        Some(s) => {
            // tanda + / - mengikuti arah rumus: harga entry = referensi (+/-) jarak
            let sign = if s.entry > s.ref_price { "+" } else { "-" };
            let warning = if s.order_valid {
                String::new()
            } else {
                format!(
                    "⚠️ <b>Entry ada di sisi yang salah dari close ({close:.d$}), \
                     order ini tidak valid kalau dipasang apa adanya. Cek manual.</b>\n",
                    close = a.close,
                    d = d,
                )
            };
            format!(
                "{emoji} <b>{label} ENGULFING 4H</b>\n<b>{pair}</b> | Metode {method}\n\n\
                 Open  : {open:.d$}\nHigh  : {high:.d$}\nLow   : {low:.d$}\nClose : {close:.d$}\n\n\
                 Body  : {bp:.1} pips ({ratio:.2}x dari 2 candle sebelumnya)\n\
                 SNR   : {kind} {level:.d$} ({touches}x sentuh)\n\
                 Body di sisi range: {inside:.0}%, close {close_pos} SNR\n\n\
                 📌 <b>{order} @ {entry:.d$}</b>\n\
                 {refl} {sign} {distance} pips\n\
                 {warning}Close candle: {ct} WIB",
                pair = a.pair,
                method = method_label(s.method),
                open = a.open,
                high = a.high,
                low = a.low,
                close = a.close,
                bp = a.body_pips,
                ratio = a.ratio,
                kind = match s.kind {
                    Kind::Resistance => "Resistance",
                    Kind::Support => "Support",
                },
                level = s.level,
                touches = s.touches,
                inside = s.inside_pct,
                close_pos = if s.close_outside { "di luar" } else { "di dalam" },
                order = s.order_name,
                entry = s.entry,
                refl = ref_label(s.ref_label),
                distance = s.distance_pips,
                d = d,
            )
        }
    }
}

pub fn status(on: &[String], off: &[String]) -> String {
    let list = |v: &[String]| {
        if v.is_empty() {
            EMPTY_LIST.to_string()
        } else {
            v.join(", ")
        }
    };
    format!(
        "📊 <b>Status alert kamu</b>\n🟢 ON ({}): {}\n🔴 OFF ({}): {}",
        on.len(),
        list(on),
        off.len(),
        list(off)
    )
}

pub fn toggle_reply(cmd: &str, targets: &[String], unknown: &[String], status_text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    if !targets.is_empty() {
        let head = if cmd == "on" { "🟢 ON" } else { "🔴 OFF" };
        lines.push(format!("{head}: {}", targets.join(", ")));
    }
    if !unknown.is_empty() {
        lines.push(format!("❓ Pair tidak dikenal: {}", html_escape(&unknown.join(", "))));
    }
    format!("{}\n\n{}", lines.join("\n"), status_text)
}

pub fn usage(cmd: &str) -> String {
    format!("Contoh: /{cmd} eurusd\n\n{HELP_TEXT}")
}

pub fn help_message(status_text: &str) -> String {
    format!("{HELP_TEXT}\n\n{status_text}")
}

pub fn startup(status_text: &str, note: &str) -> String {
    let text = format!("✅ Bot Engulfing 4H aktif\n\n{status_text}");
    if note.is_empty() {
        text
    } else {
        format!("{text}\n\n{note}")
    }
}

pub fn history_note(days: f64, need: i64) -> String {
    format!(
        "⚠️ Riwayat candle terpendek baru {days:.0} hari (SNR butuh {need} hari). \
         Riwayat bertambah sendiri tiap candle close, sinyal SNR bisa kurang akurat sampai cukup."
    )
}

pub fn seasonality_note(problems: &[String]) -> String {
    let shown: Vec<String> = problems
        .iter()
        .take(5)
        .map(|p| format!("- {}", html_escape(p)))
        .collect();
    let more = if problems.len() > 5 {
        format!("\n(+{} lagi, lihat log)", problems.len() - 5)
    } else {
        String::new()
    };
    format!(
        "⚠️ <b>seasonality.csv bermasalah</b>, pair/bulan yang tidak terbaca tidak akan kirim alert:\n{}{}",
        shown.join("\n"),
        more
    )
}

pub fn my_id(chat_id: &str) -> String {
    format!("ID Telegram kamu: <code>{chat_id}</code>")
}

pub fn private(chat_id: &str) -> String {
    format!(
        "Bot ini privat.\nID Telegram kamu: <code>{chat_id}</code>\n\
         Kirim ID ini ke pemilik bot supaya kamu didaftarkan."
    )
}

pub fn owner_reply(text: &str) -> String {
    format!("💬 <b>Atmin say:</b>\n{}", html_escape(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::wib;
    use crate::snr::OrderType;
    use chrono::TimeZone;

    fn setup(valid: bool) -> Setup {
        Setup {
            method: Method::Konsolidasi,
            direction: Direction::Bearish,
            kind: Kind::Resistance,
            level: 1.16229,
            touches: 1,
            level_time: 0,
            inside_pct: 100.0,
            close_outside: false,
            ref_label: RefLabel::Snr,
            ref_price: 1.16229,
            order_type: OrderType::Limit,
            order_name: "SELL LIMIT",
            distance_pips: 15,
            entry: 1.16379,
            order_valid: valid,
            touch_only: false,
        }
    }

    fn data<'a>(s: Option<&'a Setup>) -> AlertData<'a> {
        AlertData {
            pair: "EURUSD",
            direction: Direction::Bearish,
            open: 1.161,
            high: 1.1612,
            low: 1.1578,
            close: 1.158,
            dec: 5,
            body_pips: 30.0,
            ratio: 6.0,
            close_time: wib().with_ymd_and_hms(2026, 12, 15, 5, 0, 0).unwrap(),
            setup: s,
        }
    }

    fn assert_valid_html(t: &str) {
        assert_eq!(t.matches("<b>").count(), t.matches("</b>").count(), "{t}");
        let stripped = t
            .replace("&lt;", "")
            .replace("&gt;", "")
            .replace("&amp;", "")
            .replace("<b>", "")
            .replace("</b>", "")
            .replace("<code>", "")
            .replace("</code>", "");
        assert!(!stripped.contains('<') && !stripped.contains('&'), "{t}");
    }

    #[test]
    fn legacy_alert_without_snr() {
        let t = alert(&data(None));
        assert!(t.starts_with("🔴 <b>BEARISH ENGULFING 4H</b>\n<b>EURUSD</b>\n\nOpen  : 1.16100\n"));
        assert!(t.contains("Body  : 30.0 pips (6.00x dari 2 candle sebelumnya)"));
        assert!(t.ends_with("Close candle: 15 Dec 05:00 WIB"));
        assert!(!t.contains("SNR"));
        assert_valid_html(&t);
    }

    #[test]
    fn snr_alert_with_valid_order() {
        let s = setup(true);
        let t = alert(&data(Some(&s)));
        assert!(t.contains("Metode KONSOLIDASI (pending order)"));
        assert!(t.contains("SNR   : Resistance 1.16229 (1x sentuh)"));
        assert!(t.contains("Body di sisi range: 100%, close di dalam SNR"));
        assert!(t.contains("📌 <b>SELL LIMIT @ 1.16379</b>\nGaris SNR + 15 pips\nClose candle:"));
        assert!(!t.contains("sisi yang salah"));
        assert_valid_html(&t);
    }

    #[test]
    fn snr_alert_warns_on_wrong_side_order() {
        let s = setup(false);
        let t = alert(&data(Some(&s)));
        assert!(t.contains("sisi yang salah dari close (1.15800)"));
        assert_valid_html(&t);
    }

    #[test]
    fn jpy_alert_uses_three_decimals() {
        let mut d = data(None);
        d.pair = "USDJPY";
        d.dec = 3;
        d.open = 150.0;
        assert!(alert(&d).contains("Open  : 150.000\n"));
    }

    #[test]
    fn status_and_toggle() {
        let on: Vec<String> = vec!["EURUSD".into(), "GBPUSD".into()];
        let st = status(&on, &[]);
        assert_eq!(
            st,
            "📊 <b>Status alert kamu</b>\n🟢 ON (2): EURUSD, GBPUSD\n🔴 OFF (0): -"
        );
        let r = toggle_reply("off", &["EURUSD".into()], &["XYZ".into()], &st);
        assert!(r.starts_with("🔴 OFF: EURUSD\n❓ Pair tidak dikenal: XYZ\n\n📊"));
        assert!(usage("on").starts_with("Contoh: /on eurusd\n\n<b>Perintah"));
    }

    #[test]
    fn startup_notes_and_escaping() {
        assert_eq!(startup("S", ""), "✅ Bot Engulfing 4H aktif\n\nS");
        assert!(startup("S", "N").ends_with("\n\nN"));
        let n = seasonality_note(&["a <b> & c".to_string()]);
        assert!(n.contains("a &lt;b&gt; &amp; c"));
        assert_valid_html(&n);
        let many: Vec<String> = (0..7).map(|i| i.to_string()).collect();
        assert!(seasonality_note(&many).contains("(+2 lagi"));
        assert!(history_note(7.2, 60).contains("baru 7 hari (SNR butuh 60 hari)"));
        assert_eq!(owner_reply("<hai>"), "💬 <b>Atmin say:</b>\n&lt;hai&gt;");
        assert!(private("123").contains("<code>123</code>"));
        assert_valid_html(&private("123"));
    }
}
