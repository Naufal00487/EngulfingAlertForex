use crate::config::PAIRS;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Default, Debug, Clone)]
pub struct State {
    pub enabled: HashMap<String, HashMap<String, bool>>,
    pub last_alert: HashMap<String, i64>,
    pub offset: Option<i64>,
}

pub struct SharedState {
    inner: Mutex<State>,
    path: PathBuf,
    chat_ids: Vec<String>,
}

impl SharedState {
    pub fn new(path: PathBuf, chat_ids: Vec<String>) -> SharedState {
        let s = SharedState {
            inner: Mutex::new(State::default()),
            path,
            chat_ids,
        };
        {
            let mut st = s.inner.lock().unwrap();
            s.ensure_users(&mut st);
        }
        s
    }

    pub fn chat_ids(&self) -> &[String] {
        &self.chat_ids
    }

    fn ensure_users(&self, st: &mut State) {
        for cid in &self.chat_ids {
            let prefs = st.enabled.entry(cid.clone()).or_default();
            for p in PAIRS {
                prefs.entry(p.to_string()).or_insert(true);
            }
        }
    }

    fn save_locked(&self, st: &State) {
        let v = json!({"enabled": st.enabled, "last_alert": st.last_alert, "offset": st.offset});
        let res: io::Result<()> = (|| {
            let tmp = PathBuf::from(format!("{}.{}.tmp", self.path.display(), std::process::id()));
            fs::write(&tmp, serde_json::to_vec(&v).map_err(io::Error::other)?)?;
            fs::rename(&tmp, &self.path)
        })();
        if let Err(e) = res {
            log::warn!("Gagal menyimpan state ({}): {e}", self.path.display());
        }
    }

    pub fn save(&self) {
        let st = self.inner.lock().unwrap();
        self.save_locked(&st);
    }

    pub fn load(&self) {
        let saved: Value = fs::read_to_string(&self.path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let mut st = self.inner.lock().unwrap();
        let known = |p: &str| PAIRS.contains(&p);
        if let Some(enabled) = saved
            .get("enabled")
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty())
        {
            if enabled.values().all(Value::is_boolean) {
                // format lama (satu pengaturan untuk semua) -> salin ke setiap user
                for cid in &self.chat_ids {
                    let prefs = enabled
                        .iter()
                        .filter(|(p, _)| known(p))
                        .map(|(p, v)| (p.clone(), v.as_bool().unwrap_or(true)))
                        .collect();
                    st.enabled.insert(cid.clone(), prefs);
                }
            } else {
                for (cid, prefs) in enabled {
                    if let Some(prefs) = prefs.as_object() {
                        let prefs = prefs
                            .iter()
                            .filter(|(p, _)| known(p))
                            .map(|(p, v)| (p.clone(), v.as_bool().unwrap_or(true)))
                            .collect();
                        st.enabled.insert(cid.clone(), prefs);
                    }
                }
            }
        }
        st.last_alert = saved
            .get("last_alert")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_i64().map(|n| (k.clone(), n)))
                    .collect()
            })
            .unwrap_or_default();
        st.offset = saved.get("offset").and_then(Value::as_i64);
        self.ensure_users(&mut st);
    }

    pub fn is_enabled(&self, chat_id: &str, pair: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .enabled
            .get(chat_id)
            .and_then(|m| m.get(pair))
            .copied()
            .unwrap_or(false)
    }

    pub fn subscribers(&self, pair: &str) -> Vec<String> {
        let st = self.inner.lock().unwrap();
        self.chat_ids
            .iter()
            .filter(|cid| st.enabled.get(*cid).and_then(|m| m.get(pair)).copied().unwrap_or(false))
            .cloned()
            .collect()
    }

    pub fn status_lists(&self, chat_id: &str) -> (Vec<String>, Vec<String>) {
        let st = self.inner.lock().unwrap();
        let prefs = st.enabled.get(chat_id);
        let on = |p: &str| prefs.and_then(|m| m.get(p)).copied().unwrap_or(false);
        (
            PAIRS.iter().filter(|p| on(p)).map(|p| p.to_string()).collect(),
            PAIRS.iter().filter(|p| !on(p)).map(|p| p.to_string()).collect(),
        )
    }

    pub fn set_enabled(&self, chat_id: &str, targets: &[String], on: bool) {
        let mut st = self.inner.lock().unwrap();
        self.ensure_users(&mut st);
        let prefs = st.enabled.entry(chat_id.to_string()).or_default();
        for p in targets {
            prefs.insert(p.clone(), on);
        }
        self.save_locked(&st);
    }

    pub fn offset(&self) -> Option<i64> {
        self.inner.lock().unwrap().offset
    }

    pub fn set_offset(&self, offset: i64) {
        self.inner.lock().unwrap().offset = Some(offset);
    }

    pub fn claim_alert(&self, pair: &str, candle_start: i64) -> bool {
        let mut st = self.inner.lock().unwrap();
        if st.last_alert.get(pair) == Some(&candle_start) {
            return false;
        }
        st.last_alert.insert(pair.to_string(), candle_start);
        self.save_locked(&st);
        true
    }

    pub fn release_alert(&self, pair: &str, candle_start: i64) {
        let mut st = self.inner.lock().unwrap();
        if st.last_alert.get(pair) == Some(&candle_start) {
            st.last_alert.remove(pair);
            self.save_locked(&st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(dir: &tempfile::TempDir, ids: &[&str]) -> SharedState {
        SharedState::new(
            dir.path().join("state.json"),
            ids.iter().map(|s| s.to_string()).collect(),
        )
    }

    #[test]
    fn defaults_all_on_and_toggle() {
        let d = tempfile::tempdir().unwrap();
        let s = st(&d, &["1", "2"]);
        assert_eq!(s.subscribers("EURUSD"), vec!["1", "2"]);
        s.set_enabled("1", &["EURUSD".into(), "USDJPY".into()], false);
        assert_eq!(s.subscribers("EURUSD"), vec!["2"]);
        let (on, off) = s.status_lists("1");
        assert_eq!((on.len(), off), (13, vec!["EURUSD".to_string(), "USDJPY".to_string()]));
        assert!(!s.is_enabled("unknown", "EURUSD"));
    }

    #[test]
    fn persists_and_reloads() {
        let d = tempfile::tempdir().unwrap();
        let s = st(&d, &["1"]);
        s.set_enabled("1", &["GBPUSD".into()], false);
        assert!(s.claim_alert("EURUSD", 100));
        s.set_offset(42);
        s.save();
        let s2 = st(&d, &["1"]);
        s2.load();
        assert!(!s2.is_enabled("1", "GBPUSD"));
        assert!(s2.is_enabled("1", "EURUSD"));
        assert_eq!(s2.offset(), Some(42));
        assert!(!s2.claim_alert("EURUSD", 100)); // sudah pernah
        assert!(s2.claim_alert("EURUSD", 200));
    }

    #[test]
    fn released_claim_can_be_claimed_again() {
        let d = tempfile::tempdir().unwrap();
        let s = st(&d, &["1"]);
        assert!(s.claim_alert("EURUSD", 100));
        s.release_alert("EURUSD", 99); // candle lain: tidak berpengaruh
        assert!(!s.claim_alert("EURUSD", 100));
        s.release_alert("EURUSD", 100);
        assert!(s.claim_alert("EURUSD", 100));
    }

    #[test]
    fn legacy_format_is_copied_to_every_user() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("state.json"),
            r#"{"enabled":{"EURUSD":false,"XXXXXX":true},"last_alert":{},"offset":null}"#,
        )
        .unwrap();
        let s = st(&d, &["1", "2"]);
        s.load();
        assert!(!s.is_enabled("1", "EURUSD") && !s.is_enabled("2", "EURUSD"));
        assert!(s.is_enabled("1", "GBPUSD")); // pair yang tidak disebut default ON
    }

    #[test]
    fn corrupted_state_falls_back_to_defaults() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("state.json"), "rusak{").unwrap();
        let s = st(&d, &["1"]);
        s.load();
        assert_eq!(s.subscribers("EURUSD"), vec!["1"]);
        assert_eq!(s.offset(), None);
    }
}
