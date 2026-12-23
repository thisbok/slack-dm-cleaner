//! DM 목록 조회, 내 메시지 찾기, 삭제.
use crate::slack::{Error, Result, Slack, bad};
use crate::tr;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

/// DM 상대가 이보다 많으면 users.list로 한꺼번에 조회
const BULK_USERS: usize = 50;
const SCOPES: [&str; 6] = ["chat:write", "im:read", "im:history", "mpim:read", "mpim:history", "users:read"];

#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub user: String,
    pub team: String,
    pub user_id: String,
    /// 저장 파일이 어느 계정의 것인지 구분하는 값
    pub account: String,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Dm {
    pub id: String,
    pub label: String,
    pub kind: &'static str,
    pub deactivated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Msg {
    pub ts: String,
    pub text: String,
    pub files: usize,
    pub reply: bool,
}

pub fn who_am_i(slack: &Slack) -> Result<Who> {
    let v = slack.call("auth.test", &[])?;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let missing = match v["_scopes"].as_str() {
        Some(granted) if !granted.is_empty() => {
            let granted: HashSet<_> = granted.split(',').map(str::trim).collect();
            SCOPES.iter().filter(|x| !granted.contains(*x)).map(|x| x.to_string()).collect()
        }
        _ => vec![],
    };
    let (user_id, team_id) = (s("user_id"), s("team_id"));
    if user_id.is_empty() || team_id.is_empty() {
        return Err(Error::System(tr!("Slack did not return the account details.")));
    }
    Ok(Who { user: s("user"), team: s("team"), account: format!("{team_id}:{user_id}"), user_id, missing })
}

/// 사용자 토큰만 받는다. 허용 문자를 제한해 키체인 명령에 다른 내용이 끼어들지 못하게 한다.
pub fn check_token_format(token: &str) -> Result<()> {
    let user_token = token.starts_with("xoxp-") || token.starts_with("xoxe");
    if user_token && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') {
        return Ok(());
    }
    bad(tr!("This is not a user token (xoxp-). A bot token (xoxb-) cannot delete your DMs."))
}

fn fetch_users(slack: &Slack, mut ids: Vec<String>, bulk: usize) -> Result<HashMap<String, Value>> {
    ids.sort();
    ids.dedup();
    let mut users = HashMap::new();
    if ids.len() > bulk {
        slack.pages("users.list", "members", "1000", &[], |u| {
            if let Some(id) = u["id"].as_str().filter(|id| ids.binary_search_by(|x| x.as_str().cmp(id)).is_ok()) {
                users.insert(id.to_string(), u.clone());
            }
            Ok(())
        })?;
    }
    // users.list에 없는 외부 조직 사용자 등은 개별 조회
    ids.retain(|id| !users.contains_key(id));
    let rest = slack.parallel(&ids, |id| match slack.call("users.info", &[("user", id)]) {
        Ok(mut v) => Ok(v["user"].take()),
        Err(e) if e.is_fatal() => Err(e),
        Err(_) => Ok(Value::Null),
    })?;
    users.extend(ids.into_iter().zip(rest));
    Ok(users)
}

pub fn list_dms(slack: &Slack) -> Result<Vec<Dm>> {
    list_dms_with(slack, BULK_USERS)
}

pub fn list_dms_with(slack: &Slack, bulk: usize) -> Result<Vec<Dm>> {
    let mut channels = vec![];
    slack.pages("conversations.list", "channels", "200", &[("types", "im,mpim")], |c| {
        channels.push(c.clone());
        Ok(())
    })?;
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let ids = channels.iter().filter(|c| c["is_im"] == true).map(|c| text(&c["user"])).collect();
    let users = fetch_users(slack, ids, bulk)?;
    Ok(channels
        .iter()
        .map(|c| {
            let id = text(&c["id"]);
            if c["is_im"] != true {
                let label = c["name"].as_str().unwrap_or(&id).to_string();
                return Dm { id, label, kind: "group", deactivated: false };
            }
            let uid = text(&c["user"]);
            let u = users.get(&uid).unwrap_or(&Value::Null);
            let names = [&u["profile"]["display_name"], &u["profile"]["real_name"], &u["name"]];
            let label = names.iter().find_map(|n| n.as_str().filter(|n| !n.is_empty())).unwrap_or(&uid).to_string();
            Dm { id, label, kind: "DM", deactivated: c["is_user_deleted"] == true || u["deleted"] == true }
        })
        .collect())
}

fn ts_of(v: &Value) -> f64 {
    v.as_str().and_then(|s| s.parse().ok()).unwrap_or(f64::NAN)
}

/// 스레드 요약만으로 내 답글이 없다고 확실할 때만 false.
pub fn may_have_my_reply(parent: &Value, me: &str, after: Option<f64>) -> bool {
    if after.is_some_and(|a| ts_of(&parent["latest_reply"]) < a) {
        return false;
    }
    // reply_users는 일부만 올 수 있으므로 전체일 때만 믿는다
    match parent["reply_users"].as_array() {
        Some(r) if !r.is_empty() && parent["reply_users_count"].as_u64() == Some(r.len() as u64) => {
            r.iter().any(|u| u == me)
        }
        _ => true,
    }
}

/// [after, before) 안의 내 메시지를 스레드 답글까지 포함해 오래된 순으로 돌려준다.
pub fn find_messages(slack: &Slack, channel: &str, me: &str, after: Option<f64>, before: Option<f64>) -> Result<Vec<Msg>> {
    let mut found: BTreeMap<(u64, String), Msg> = BTreeMap::new();
    let mut consider = |m: &Value| {
        let t = ts_of(&m["ts"]);
        let mine = m["user"] == me
            && matches!(m["subtype"].as_str(), None | Some("file_share" | "thread_broadcast" | "me_message"));
        // t를 읽지 못하면(NaN) 어느 비교도 참이 아니므로 대상에서 빠진다
        if mine && t >= after.unwrap_or(0.0) && t < before.unwrap_or(f64::INFINITY) {
            let ts = m["ts"].as_str().unwrap_or("").to_string();
            let msg = Msg {
                text: m["text"].as_str().unwrap_or("").to_string(),
                files: m["files"].as_array().map_or(0, Vec::len),
                reply: m["thread_ts"].as_str().is_some_and(|p| p != ts),
                ts: ts.clone(),
            };
            found.insert((t.to_bits(), ts), msg); // 양수 f64는 비트 순서가 크기 순서와 같다
        }
    };
    // 오래된 스레드에 최근 답글이 있을 수 있어 after는 API가 아닌 여기서 거른다
    let latest = before.map(|b| format!("{b:.6}"));
    let mut params = vec![("channel", channel)];
    if let Some(l) = &latest {
        params.push(("latest", l));
    }
    slack.pages("conversations.history", "messages", "200", &params, |m| {
        consider(m);
        if m["reply_count"].as_u64().unwrap_or(0) > 0 && may_have_my_reply(m, me, after) {
            let ts = m["ts"].as_str().unwrap_or("");
            slack.pages("conversations.replies", "messages", "200", &[("channel", channel), ("ts", ts)], |r| {
                consider(r);
                Ok(())
            })?;
        }
        Ok(())
    })?;
    Ok(found.into_values().collect())
}

/// 하나 삭제할 때마다 `each(번호, 오류)`를 부른다. 이미 삭제된 메시지는 성공으로 본다.
pub fn delete_messages(
    slack: &Slack, plan: &[(String, String)], interval: Duration, mut each: impl FnMut(usize, Option<&Error>),
) -> Result<()> {
    let mut next = Instant::now();
    for (i, (channel, ts)) in plan.iter().enumerate() {
        slack.pause(next.saturating_duration_since(Instant::now()))?;
        next = Instant::now() + interval;
        match slack.call("chat.delete", &[("channel", channel), ("ts", ts)]) {
            Err(e) if e.is_fatal() => return Err(e),
            Err(e) if e.code() != "message_not_found" => each(i, Some(&e)),
            _ => each(i, None),
        }
    }
    Ok(())
}
