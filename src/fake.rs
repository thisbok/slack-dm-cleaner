//! 테스트와 demo에서 쓰는 가짜 Slack 서버. 실제 Slack에는 연결하지 않는다.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Fake {
    pub calls: Mutex<Vec<String>>,
    pub deleted: Mutex<Vec<(String, String)>>,
    pub history: Mutex<HashMap<String, Vec<Value>>>,
    /// 다음 chat.delete 한 번을 429로 거절
    pub throttle: Mutex<bool>,
    /// 대화 내용을 조회하면 돌려줄 오류 (대화, 오류 코드)
    pub broken: Mutex<HashMap<String, String>>,
}

fn msg(ts: &str, user: &str, text: &str) -> Value {
    json!({"ts": ts, "user": user, "text": text})
}

impl Fake {
    pub fn start() -> (Arc<Fake>, String) {
        let fake = Arc::new(Fake::default());
        let mut parent = msg("100.0", "YOU", "parent");
        parent["reply_count"] = 2.into();
        let mut joined = msg("250.0", "ME", "joined");
        joined["subtype"] = "channel_join".into();
        *fake.history.lock().unwrap() = HashMap::from([
            ("D1".into(), vec![msg("400.0", "ME", "new"), msg("300.0", "YOU", "theirs"), joined, parent,
                               msg("50.0", "ME", "<img src=x onerror=document.title='XSS'> old")]),
            ("D2".into(), vec![msg("70.0", "ME", "bye")]),
        ]);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let f = fake.clone();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let f = f.clone();
                std::thread::spawn(move || f.serve(s));
            }
        });
        (fake, url)
    }

    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut r = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        let method = line.split_whitespace().nth(1)?.trim_start_matches('/').to_string();
        let (mut len, mut token) = (0, String::new());
        loop {
            let mut h = String::new();
            r.read_line(&mut h).ok()?;
            let Some((k, v)) = h.trim().split_once(": ") else { break };
            match k.to_ascii_lowercase().as_str() {
                "content-length" => len = v.parse().ok()?,
                "authorization" => token = v.trim_start_matches("Bearer ").into(),
                _ => {}
            }
        }
        let mut body = vec![0; len];
        r.read_exact(&mut body).ok()?;
        let body = String::from_utf8(body).ok()?.replace("%2C", ",");
        let q: HashMap<&str, &str> = body.split('&').filter_map(|p| p.split_once('=')).collect();
        self.calls.lock().unwrap().push(method.clone());
        let throttled = method == "chat.delete" && std::mem::take(&mut *self.throttle.lock().unwrap());
        let out = if throttled { json!({}) } else if token == "xoxp-bad" { json!({"ok": false, "error": "invalid_auth"}) } else { self.answer(&method, &q) };
        let scopes = "chat:write,im:read,im:history,mpim:read,mpim:history";
        let more = if token == "xoxp-few" { "" } else { ",users:read" };
        let status = if throttled { "429 Too Many\r\nRetry-After: 0" } else { "200 OK" };
        let out = out.to_string();
        let mut stream = stream;
        write!(stream, "HTTP/1.1 {status}\r\nX-OAuth-Scopes: {scopes}{more}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).ok()
    }

    fn answer(&self, method: &str, q: &HashMap<&str, &str>) -> Value {
        let channel = q.get("channel").copied().unwrap_or("");
        match method {
            "auth.test" => json!({"ok": true, "user": "me", "user_id": "ME", "team": "Demo", "team_id": "T1"}),
            "conversations.list" => json!({"ok": true, "channels": [
                {"id": "D1", "is_im": true, "user": "YOU"}, {"id": "D2", "is_im": true, "user": "GONE"},
                {"id": "G1", "is_mpim": true, "name": "mpdm-a--b-1"}]}),
            "users.list" => json!({"ok": true, "members": [{"id": "GONE", "name": "lee", "deleted": true}]}),
            "users.info" if q["user"] == "GONE" => json!({"ok": true, "user": {"deleted": true, "profile": {"display_name": "Lee"}}}),
            "users.info" => json!({"ok": true, "user": {"name": "you", "profile": {"display_name": "Kim"}}}),
            "conversations.history" if self.broken.lock().unwrap().contains_key(channel) => {
                json!({"ok": false, "error": self.broken.lock().unwrap()[channel]})
            }
            "conversations.history" if channel == "BAD" => json!({"ok": false, "error": "channel_not_found"}),
            "conversations.history" => {
                // 두 개씩 나눠 주어 페이지 처리까지 확인한다
                let latest: f64 = q.get("latest").map_or(f64::MAX, |l| l.parse().unwrap());
                let all = self.history.lock().unwrap().get(channel).cloned().unwrap_or_default();
                let all: Vec<_> = all.into_iter().filter(|m| m["ts"].as_str().unwrap().parse::<f64>().unwrap() < latest).collect();
                let from: usize = q.get("cursor").map_or(0, |c| c.parse().unwrap());
                let page: Vec<_> = all.iter().skip(from).take(2).collect();
                let next = if from + 2 < all.len() { (from + 2).to_string() } else { String::new() };
                json!({"ok": true, "messages": page, "response_metadata": {"next_cursor": next}})
            }
            "conversations.replies" => {
                let mut mine = msg("350.0", "ME", "reply");
                mine["thread_ts"] = "100.0".into();
                let gone = self.deleted.lock().unwrap().iter().any(|(_, ts)| ts == "350.0");
                let mut all = vec![msg("100.0", "YOU", "parent"), msg("360.0", "YOU", "their reply")];
                if !gone {
                    all.push(mine);
                }
                json!({"ok": true, "messages": all})
            }
            "chat.delete" => {
                if q["ts"] == "666.0" {
                    return json!({"ok": false, "error": "cant_delete_message"});
                }
                self.deleted.lock().unwrap().push((channel.into(), q["ts"].into()));
                if let Some(h) = self.history.lock().unwrap().get_mut(channel) {
                    h.retain(|m| m["ts"] != q["ts"]);
                }
                json!({"ok": true})
            }
            _ => json!({"ok": false, "error": "unknown_method"}),
        }
    }
}
