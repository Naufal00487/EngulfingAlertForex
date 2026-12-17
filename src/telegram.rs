use serde_json::{json, Value};
use std::time::Duration;

pub trait Notifier: Send + Sync {
    fn send(&self, text: &str, chat_ids: &[String]) -> bool;

    fn send_failed(&self, text: &str, chat_ids: &[String]) -> Vec<String> {
        if self.send(text, chat_ids) {
            Vec::new()
        } else {
            chat_ids.to_vec()
        }
    }
}

pub struct Telegram {
    token: String,
    send_agent: ureq::Agent,
    poll_agent: ureq::Agent,
}

impl Telegram {
    pub fn new(token: String) -> Telegram {
        Telegram {
            token,
            send_agent: crate::net::agent(15),
            poll_agent: crate::net::agent(45),
        }
    }

    fn api(&self, method: &str) -> String {
        format!("https://api.telegram.org/bot{}/{}", self.token, method)
    }

    fn redact(&self, s: &str) -> String {
        if self.token.is_empty() {
            s.to_string()
        } else {
            s.replace(&self.token, "<token>")
        }
    }

    fn describe(&self, e: ureq::Error) -> String {
        match e {
            ureq::Error::Status(code, resp) => {
                let body = resp.into_string().unwrap_or_default();
                self.redact(&format!("HTTP {code}: {body}"))
            }
            other => self.redact(&other.to_string()),
        }
    }

    pub fn set_my_commands(&self, commands: &[(&str, &str)]) -> Result<(), String> {
        let cmds: Vec<Value> = commands
            .iter()
            .map(|(c, d)| json!({"command": c, "description": d}))
            .collect();
        self.send_agent
            .post(&self.api("setMyCommands"))
            .send_json(json!({ "commands": cmds }))
            .map(|_| ())
            .map_err(|e| self.describe(e))
    }

    pub fn get_updates(&self, offset: Option<i64>) -> Result<Value, String> {
        let mut req = self
            .poll_agent
            .get(&self.api("getUpdates"))
            .query("timeout", "30")
            .query("allowed_updates", "[\"message\"]");
        if let Some(o) = offset {
            req = req.query("offset", &o.to_string());
        }
        req.call()
            .map_err(|e| self.describe(e))?
            .into_json::<Value>()
            .map_err(|e| self.redact(&e.to_string()))
    }
}

impl Telegram {
    fn deliver(&self, text: &str, chat_id: &str) -> bool {
        for attempt in 0..3 {
            let res = self.send_agent.post(&self.api("sendMessage")).send_form(&[
                ("chat_id", chat_id),
                ("text", text),
                ("parse_mode", "HTML"),
            ]);
            match res {
                Ok(_) => return true,
                Err(e) => log::warn!("Gagal kirim Telegram ({chat_id}): {}", self.describe(e)),
            }
            if attempt < 2 {
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        false
    }
}

impl Notifier for Telegram {
    fn send(&self, text: &str, chat_ids: &[String]) -> bool {
        self.send_failed(text, chat_ids).is_empty()
    }

    fn send_failed(&self, text: &str, chat_ids: &[String]) -> Vec<String> {
        chat_ids.iter().filter(|id| !self.deliver(text, id)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_redacted_from_errors() {
        let t = Telegram::new("123456:SECRET".into());
        let s = t.redact("error url https://api.telegram.org/bot123456:SECRET/sendMessage gagal");
        assert!(!s.contains("SECRET") && s.contains("<token>"));
        assert_eq!(Telegram::new(String::new()).redact("abc"), "abc");
    }

    #[test]
    fn api_url_shape() {
        assert_eq!(
            Telegram::new("1:a".into()).api("getUpdates"),
            "https://api.telegram.org/bot1:a/getUpdates"
        );
    }
}
