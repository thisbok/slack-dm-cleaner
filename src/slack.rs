//! Slack Web API 호출. 재시도, 요청 한도(429) 대기, 취소를 담당한다.
use crate::tr;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig};

const WORKERS: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Slack이 돌려준 오류 (메서드, 코드, 필요한 권한)
    Slack(String, String, Option<String>),
    /// 사용자가 고칠 수 있는 입력이나 상태 문제
    Bad(String),
    /// 파일, 키 저장소 등 이 컴퓨터의 문제
    System(String),
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn bad<T>(msg: String) -> Result<T> {
    Err(Error::Bad(msg))
}

impl Error {
    /// 계속해도 모두 실패할 오류
    pub fn is_fatal(&self) -> bool {
        match self {
            Error::Slack(_, code, _) => matches!(
                code.as_str(),
                "invalid_auth" | "not_authed" | "token_revoked" | "token_expired"
                    | "account_inactive" | "missing_scope" | "not_allowed_token_type"
            ),
            _ => true,
        }
    }

    /// 이 대화만 열 수 없고 다른 대화는 계속할 수 있는 오류
    pub fn is_only_this_conversation(&self) -> bool {
        matches!(
            self.code(),
            "channel_not_found" | "not_in_channel" | "access_denied" | "thread_not_found"
                | "method_not_supported_for_channel_type"
        )
    }

    pub fn code(&self) -> &str {
        match self {
            Error::Slack(_, code, _) => code,
            _ => "",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Slack(method, code, needed) => {
                let hint = match code.as_str() {
                    "invalid_auth" => tr!("the key is not valid "),
                    "token_revoked" => tr!("the key was revoked "),
                    "token_expired" => tr!("the key has expired "),
                    "account_inactive" => tr!("the key belongs to a deactivated account "),
                    _ => String::new(),
                };
                f.write_str(&tr!("Slack error: {hint}[{method}: {code}]", hint, method, code))?;
                match needed {
                    Some(n) => f.write_str(&tr!(" (permission needed: {n})", n)),
                    None => Ok(()),
                }
            }
            Error::Bad(m) | Error::System(m) => f.write_str(m),
            Error::Cancelled => f.write_str(&tr!("Stopped.")),
        }
    }
}

/// 작업 하나에 하나씩 만든다. `cancel`하면 대기 중인 스레드가 바로 깨어나 멈춘다.
pub struct Slack {
    agent: ureq::Agent,
    api: String,
    token: String,
    cancelled: Mutex<bool>,
    wake: Condvar,
    /// 메서드별 429 대기 시각 (모든 스레드가 공유)
    blocked: Mutex<HashMap<String, Instant>>,
}

impl Slack {
    pub fn new(api: &str, token: &str) -> Self {
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .new_agent();
        Slack {
            agent,
            api: api.into(),
            token: token.into(),
            cancelled: Mutex::new(false),
            wake: Condvar::new(),
            blocked: Mutex::default(),
        }
    }

    pub fn cancel(&self) {
        *self.cancelled.lock().unwrap() = true;
        self.wake.notify_all();
    }

    pub fn pause(&self, time: Duration) -> Result<()> {
        let guard = self.cancelled.lock().unwrap();
        let (guard, _) = self.wake.wait_timeout_while(guard, time, |c| !*c).unwrap();
        if *guard { Err(Error::Cancelled) } else { Ok(()) }
    }

    pub fn call(&self, method: &str, params: &[(&str, &str)]) -> Result<Value> {
        let fail = |code: String| Error::Slack(method.into(), code, None);
        let mut failures = 0;
        loop {
            let until = self.blocked.lock().unwrap().get(method).copied();
            self.pause(until.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now())))?;
            let sent = self
                .agent
                .post(format!("{}{}", self.api, method))
                .header("Authorization", format!("Bearer {}", self.token))
                .send_form(params.iter().copied());
            let problem = match sent {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let header = |name| resp.headers().get(name).and_then(|v| v.to_str().ok()).map(String::from);
                    if status == 429 {
                        let secs = header("retry-after").and_then(|v| v.parse().ok()).unwrap_or(30u64);
                        let until = Instant::now() + Duration::from_secs(secs + 1);
                        self.blocked.lock().unwrap().insert(method.into(), until);
                        continue;
                    }
                    let scopes = header("x-oauth-scopes");
                    if status >= 500 {
                        fail(format!("http_{status}"))
                    } else if status >= 300 {
                        return Err(fail(format!("http_{status}")));
                    } else {
                        let body = resp.body_mut().with_config().limit(64 << 20).read_to_vec();
                        let json = body.map_err(|e| e.to_string())
                            .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string()));
                        match json {
                            Ok(mut v) if v["ok"] == true => {
                                v["_scopes"] = scopes.into();
                                return Ok(v);
                            }
                            Ok(v) => {
                                let code = v["error"].as_str().unwrap_or("unknown").to_string();
                                let needed = v["needed"].as_str().map(String::from);
                                return Err(Error::Slack(method.into(), code, needed));
                            }
                            Err(e) => fail(tr!("could not read the response: {e}", e)),
                        }
                    }
                }
                Err(e) => fail(tr!("network error: {e}", e)),
            };
            failures += 1;
            if failures >= 5 {
                return Err(problem);
            }
            self.pause(Duration::from_secs(1 << failures))?;
        }
    }

    /// 모든 페이지를 읽으며 항목마다 `each`를 부른다.
    pub fn pages(
        &self, method: &str, key: &str, limit: &str, params: &[(&str, &str)], mut each: impl FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        let mut cursor = String::new();
        loop {
            let mut p = params.to_vec();
            p.push(("limit", limit));
            if !cursor.is_empty() {
                p.push(("cursor", &cursor));
            }
            let data = self.call(method, &p)?;
            for item in data[key].as_array().into_iter().flatten() {
                each(item)?;
            }
            cursor = data["response_metadata"]["next_cursor"].as_str().unwrap_or("").to_string();
            if cursor.is_empty() {
                return Ok(());
            }
        }
    }

    /// 여러 항목을 동시에 처리해 순서대로 돌려준다. 하나라도 실패하면 나머지를 중단한다.
    pub fn parallel<T: Sync, R: Send>(&self, items: &[T], work: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
        let next = AtomicUsize::new(0);
        let slots: Mutex<Vec<Option<R>>> = Mutex::new(items.iter().map(|_| None).collect());
        let failed: Mutex<Option<Error>> = Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..WORKERS.min(items.len()) {
                s.spawn(|| {
                    while let Some((i, item)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, items.get(i)?))) {
                        match work(item) {
                            Ok(r) => slots.lock().unwrap()[i] = Some(r),
                            Err(e) => {
                                failed.lock().unwrap().get_or_insert(e);
                                self.cancel();
                                return;
                            }
                        }
                    }
                });
            }
        });
        match failed.into_inner().unwrap() {
            Some(e) => Err(e),
            None => Ok(slots.into_inner().unwrap().into_iter().flatten().collect()),
        }
    }
}
