//! 화면의 요청 처리, 작업(조회/삭제) 실행, 자동 삭제 예약.
use crate::dm::{self, Dm, Msg, Who};
use crate::slack::{Error, Result, Slack, bad};
use crate::store::{Count, Counts, Keychain, LastRun, Repeat, Schedule, Store, Target, date_range};
use crate::{lang, tr};
use chrono::{Local, TimeZone};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default, Clone, Serialize)]
pub struct Job {
    pub kind: Option<&'static str>,
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub failed: Vec<Failure>,
    pub cancelled: bool,
    pub error: Option<String>,
    pub warning: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Failure {
    label: String,
    text: String,
    error: String,
}

#[derive(Default)]
struct State {
    token: Option<String>,
    who: Option<Who>,
    dms: Option<Vec<Dm>>,
    /// 직전 조회 결과. 여기 있는 메시지만 삭제할 수 있다.
    results: Vec<(Dm, Vec<Msg>)>,
    counts: Option<Counts>,
    job: Job,
    slack: Option<Arc<Slack>>,
    /// 키가 바뀔 때마다 증가. 이전 키로 받은 목록이 늦게 도착해도 버린다.
    generation: u64,
}

impl State {
    fn who(&self) -> Result<Who> {
        self.who.clone().ok_or_else(|| Error::Bad(tr!("Check the connection in Settings first.")))
    }

    fn pick(&self, ids: &[String]) -> Result<Vec<Dm>> {
        let mut seen = HashSet::new();
        ids.iter()
            .filter(|id| seen.insert(*id))
            .map(|id| {
                let found = self.dms.iter().flatten().find(|d| d.id == *id);
                found.cloned().ok_or_else(|| Error::Bad(tr!("Unknown conversation. Refresh the list.")))
            })
            .collect()
    }

    fn fail(&mut self, label: &str, text: &str, e: &Error) {
        self.job.failed.push(Failure {
            label: label.into(),
            text: text.chars().take(80).collect(),
            error: e.code().into(),
        });
    }

    fn forget(&mut self, id: &str, ts: &str) {
        for (_, msgs) in self.results.iter_mut().filter(|(d, _)| d.id == id) {
            msgs.retain(|m| m.ts != ts);
        }
    }
}

pub struct App {
    pub api: String,
    pub interval: Duration,
    pub keychain: Keychain,
    pub store: Store,
    /// 테스트에서 현재 시각을 고정할 때만 사용
    pub clock: Mutex<Option<i64>>,
    state: Mutex<State>,
    closing: AtomicBool,
}

type Work = Box<dyn FnOnce(&App, &Slack) -> Result<()> + Send>;

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).map_err(|_| Error::Bad(tr!("The request is not valid.")))
}

/// 화면의 빈 날짜 입력("")을 없음으로 다룬다.
fn filled(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

#[derive(Deserialize)]
struct TokenBody {
    token: Option<String>,
}

#[derive(Deserialize)]
struct LangBody {
    lang: String,
}

#[derive(Deserialize)]
struct ScanBody {
    ids: Vec<String>,
    after: Option<String>,
    before: Option<String>,
}

#[derive(Deserialize)]
struct DeleteBody {
    items: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct ScheduleBody {
    ids: Vec<String>,
    days: Option<u32>,
    after: Option<String>,
    before: Option<String>,
    time: String,
    repeat: Repeat,
    weekday: Option<u32>,
    date: Option<String>,
}

impl App {
    pub fn new(api: &str, interval: Duration, keychain: Keychain, store: Store) -> Arc<App> {
        let state = State { token: keychain.load(), ..State::default() };
        Arc::new(App {
            api: api.into(),
            interval,
            keychain,
            store,
            clock: Mutex::new(None),
            state: Mutex::new(state),
            closing: AtomicBool::new(false),
        })
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> i64 {
        self.clock.lock().unwrap().unwrap_or_else(|| Local::now().timestamp())
    }

    pub fn has_token(&self) -> bool {
        self.st().token.is_some()
    }

    pub fn job(&self) -> Job {
        self.st().job.clone()
    }

    /// (HTTP 상태, 응답)
    pub fn handle(self: &Arc<Self>, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
        let result = match (method, path) {
            ("GET", "/api/dms") => self.get_dms(false),
            ("GET", "/api/job") => Ok(json!(self.job())),
            ("GET", "/api/results") => Ok(self.get_results()),
            ("GET", "/api/counts") => Ok(json!(self.st().counts.clone().unwrap_or_default())),
            ("GET", "/api/schedule") => self.get_schedule(),
            ("POST", "/api/refresh") => self.get_dms(true),
            ("POST", "/api/check") => parse(body).and_then(|b: TokenBody| self.check(b.token)),
            ("POST", "/api/login") => parse(body).and_then(|b: TokenBody| self.login(b.token.unwrap_or_default())),
            ("POST", "/api/logout") => self.logout(),
            ("POST", "/api/scan") => parse(body).and_then(|b| self.scan(b)),
            ("POST", "/api/delete") => parse(body).and_then(|b| self.delete(b)),
            ("POST", "/api/lang") => parse(body).and_then(|b: LangBody| self.set_lang(&b.lang)),
            ("POST", "/api/cancel") => {
                self.cancel();
                Ok(json!({}))
            }
            ("POST", "/api/schedule") => parse(body).and_then(|b| self.set_schedule(b)),
            ("POST", "/api/schedule/off") => self.schedule_off().and_then(|_| self.get_schedule()),
            _ => return (404, json!({"error": "not found"})),
        };
        match result {
            Ok(v) => (200, v),
            Err(e) => {
                let status = match e {
                    Error::Slack(..) => 502,
                    Error::Bad(_) => 400,
                    _ => 500,
                };
                (status, json!({"error": e.to_string()}))
            }
        }
    }

    fn set_lang(&self, code: &str) -> Result<Value> {
        if !lang::is_known(code) {
            return bad(tr!("That language is not available."));
        }
        self.store.save_lang(code)?;
        lang::select(code);
        Ok(json!({}))
    }

    // ---- 계정 ----

    /// 입력한 키(저장하지 않음) 또는 저장된 키의 연결을 확인한다. 키 자체는 화면에 돌려주지 않는다.
    fn check(&self, typed: Option<String>) -> Result<Value> {
        let saved = self.st().token.clone();
        let typed = typed.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        let Some(target) = typed.or_else(|| saved.clone()) else { return Ok(json!({"saved": false})) };
        dm::check_token_format(&target)?;
        let who = dm::who_am_i(&Slack::new(&self.api, &target))?;
        let mut st = self.st();
        if st.token.as_ref() == Some(&target) {
            if st.counts.is_none() {
                st.counts = Some(self.store.load_counts(&who.account));
            }
            st.who = Some(who.clone());
        }
        Ok(json!({"saved": st.token.is_some(), "user": who.user, "team": who.team, "missing": who.missing}))
    }

    fn login(&self, token: String) -> Result<Value> {
        let token = token.trim().to_string();
        if token.is_empty() {
            return bad(tr!("Enter a key."));
        }
        dm::check_token_format(&token)?;
        let who = dm::who_am_i(&Slack::new(&self.api, &token))?;
        self.switch(Some((token, who.clone())))?;
        Ok(json!({"saved": true, "user": who.user, "team": who.team, "missing": who.missing}))
    }

    fn logout(&self) -> Result<Value> {
        self.switch(None)?;
        Ok(json!({"saved": false}))
    }

    fn switch(&self, account: Option<(String, Who)>) -> Result<()> {
        let mut st = self.st();
        if st.job.running {
            return bad(tr!("Wait for the current task to finish before changing the key."));
        }
        match &account {
            Some((token, _)) => self.keychain.save(token)?,
            None => self.keychain.delete()?,
        }
        // 이전 계정의 목록과 조회 결과를 새 키로 다루지 않도록 비운다
        let (token, who) = account.unzip();
        *st = State {
            token,
            counts: who.as_ref().map(|_| Counts::new()),
            who,
            generation: st.generation + 1,
            ..State::default()
        };
        self.store.account_changed(st.who.as_ref())
    }

    fn get_dms(&self, refresh: bool) -> Result<Value> {
        let (token, generation) = {
            let st = self.st();
            if let Some(dms) = st.dms.as_ref().filter(|_| !refresh) {
                return Ok(json!({"dms": dms}));
            }
            (st.token.clone(), st.generation)
        };
        let Some(token) = token else { return bad(tr!("Enter your Slack key in Settings first.")) };
        let dms = dm::list_dms(&Slack::new(&self.api, &token))?;
        let mut st = self.st();
        if st.generation != generation {
            return bad(tr!("The key has changed. Refresh the list."));
        }
        let reply = json!({"dms": dms});
        st.dms = Some(dms);
        Ok(reply)
    }

    // ---- 작업 ----

    /// 준비(검증)와 시작을 한 잠금 안에서 처리해 작업이 겹치지 않게 한다.
    fn start(self: &Arc<Self>, kind: &'static str, prepare: impl FnOnce(&State) -> Result<(usize, Work)>) -> Result<Value> {
        let mut st = self.st();
        if st.job.running {
            return bad(tr!("Another task is running."));
        }
        let (total, work) = prepare(&st)?;
        let slack = Arc::new(Slack::new(&self.api, st.token.as_deref().unwrap_or("")));
        st.slack = Some(slack.clone());
        st.job = Job { kind: Some(kind), running: true, total, ..Job::default() };
        let app = self.clone();
        std::thread::spawn(move || {
            let run = std::panic::AssertUnwindSafe(|| work(&app, &slack));
            let result = std::panic::catch_unwind(run).unwrap_or_else(|_| Err(Error::System(tr!("Stopped because of an internal error."))));
            let mut st = app.st();
            match result {
                Ok(()) => {}
                Err(Error::Cancelled) => st.job.cancelled = true,
                Err(e) => st.job.error = Some(e.to_string()),
            }
            st.job.running = false;
        });
        Ok(json!({}))
    }

    pub fn cancel(&self) {
        if let Some(s) = &self.st().slack {
            s.cancel();
        }
    }

    fn save_counts(&self, account: &str) {
        let mut st = self.st();
        let counts = st.counts.clone().unwrap_or_default();
        if let Err(e) = self.store.save_counts(account, &counts) {
            st.job.warning = Some(tr!("Could not save the message counts. {e}", e));
        }
    }

    fn scan(self: &Arc<Self>, b: ScanBody) -> Result<Value> {
        let (after, before) = (filled(b.after), filled(b.before));
        let (lo, hi) = date_range(after.as_deref(), before.as_deref())?;
        self.start("scan", |st| {
            let (who, dms) = (st.who()?, st.pick(&b.ids)?);
            if dms.is_empty() {
                return bad(tr!("Select a conversation."));
            }
            let total = dms.len();
            Ok((total, Box::new(move |app, slack| {
                app.st().results.clear();
                let found = slack.parallel(&dms, |d| {
                    let msgs = match dm::find_messages(slack, &d.id, &who.user_id, lo, hi) {
                        Err(e) if e.is_only_this_conversation() => Err(format!("- {} [{}]", d.label, e.code())),
                        found => Ok(found?),
                    };
                    app.st().job.done += 1;
                    Ok(msgs)
                })?;
                let at = app.now();
                let mut skipped = vec![];
                {
                    let mut st = app.st();
                    let mut results = vec![];
                    let counts = st.counts.get_or_insert_default();
                    for (d, found) in dms.into_iter().zip(found) {
                        match found {
                            Ok(msgs) => {
                                counts.insert(d.id.clone(), Count { n: msgs.len(), after: after.clone(), before: before.clone(), at });
                                results.push((d, msgs));
                            }
                            // 열 수 없는 대화는 개수를 알 수 없으므로 기록하지 않는다
                            Err(line) => skipped.push(line),
                        }
                    }
                    st.results = results;
                }
                app.save_counts(&who.account);
                if !skipped.is_empty() {
                    let n = skipped.len();
                    let text = tr!("Slack could not open these conversations, so they were skipped ({n}):", n);
                    let mut st = app.st();
                    let lines = st.job.warning.take().into_iter().chain([text]).chain(skipped);
                    st.job.warning = Some(lines.collect::<Vec<_>>().join("\n"));
                }
                Ok(())
            })))
        })
    }

    fn get_results(&self) -> Value {
        let st = self.st();
        st.results
            .iter()
            .filter(|(_, msgs)| !msgs.is_empty())
            .map(|(d, msgs)| json!({"id": d.id, "label": d.label, "kind": d.kind, "msgs": msgs}))
            .collect()
    }

    fn delete(self: &Arc<Self>, b: DeleteBody) -> Result<Value> {
        self.start("delete", |st| {
            let who = st.who()?;
            // 직전 조회에서 확인된 내 메시지만 삭제할 수 있다
            let known: BTreeMap<(&str, &str), (&Dm, &Msg)> =
                st.results.iter().flat_map(|(d, ms)| ms.iter().map(move |m| ((d.id.as_str(), m.ts.as_str()), (d, m)))).collect();
            let mut seen = HashSet::new();
            let mut plan = vec![];
            let mut info = vec![];
            for item in b.items.iter().filter(|i| seen.insert(*i)) {
                let Some((d, m)) = known.get(&(item.0.as_str(), item.1.as_str())) else {
                    return bad(tr!("A message is not in the search results. Search again."));
                };
                plan.push(item.clone());
                info.push((d.label.clone(), m.text.clone()));
            }
            if plan.is_empty() {
                return bad(tr!("Select messages to delete."));
            }
            Ok((plan.len(), Box::new(move |app, slack| {
                let result = dm::delete_messages(slack, &plan, app.interval, |i, error| {
                    let mut st = app.st();
                    let (id, ts) = &plan[i];
                    match error {
                        Some(e) => st.fail(&info[i].0, &info[i].1, e),
                        None => {
                            st.forget(id, ts);
                            if let Some(c) = st.counts.as_mut().and_then(|c| c.get_mut(id)) {
                                c.n = c.n.saturating_sub(1);
                            }
                        }
                    }
                    st.job.done += 1;
                });
                app.save_counts(&who.account); // 도중에 멈췄어도 지운 만큼은 반영
                result
            })))
        })
    }

    // ---- 자동 삭제 ----

    fn get_schedule(&self) -> Result<Value> {
        let s = self.store.load_schedule()?;
        let last = s.as_ref().and_then(|_| self.store.load_last_run());
        Ok(json!({"schedule": s, "last": last, "running": self.st().job.running}))
    }

    fn set_schedule(&self, b: ScheduleBody) -> Result<Value> {
        let (account, dms) = {
            let st = self.st();
            (st.who()?.account, st.pick(&b.ids)?)
        };
        if dms.is_empty() {
            return bad(tr!("Select conversations for auto-delete."));
        }
        let range = b.days.is_none();
        let s = Schedule {
            account,
            dms: dms.iter().map(Target::from).collect(),
            days: b.days,
            after: filled(b.after).filter(|_| range),
            before: filled(b.before).filter(|_| range),
            time: b.time,
            weekday: b.weekday.filter(|_| b.repeat == Repeat::Weekly),
            date: filled(b.date).filter(|_| b.repeat == Repeat::Once),
            repeat: b.repeat,
            next_at: None,
        };
        self.store.save_schedule(s, self.now())?;
        self.get_schedule()
    }

    pub fn schedule_off(&self) -> Result<()> {
        self.store.remove_schedule()?;
        let job = self.job();
        if job.running && job.kind == Some("auto") {
            self.cancel();
        }
        Ok(())
    }

    /// 예약 시각이 지났으면 실행한다. 앱이 꺼져 있던 동안 지난 예약도 여기서 1회 실행된다.
    pub fn tick(self: &Arc<Self>) -> Result<()> {
        let Some(s) = self.store.load_schedule()? else { return Ok(()) };
        if s.next_at.is_none_or(|t| self.now() < t) {
            return Ok(());
        }
        // 다른 작업 중이면 시작되지 않고, 끝난 뒤 다음 tick에서 실행된다
        let _ = self.start("auto", |st| {
            let has_token = st.token.is_some();
            Ok((0, Box::new(move |app, slack| {
                let mut run = LastRun { at: app.now(), deleted: 0, failed: 0, errors: vec![] };
                let result = if has_token {
                    app.run_schedule(slack, &s, &mut run)
                } else {
                    Err(Error::System(tr!("Could not read the saved Slack key.")))
                };
                match &result {
                    Ok(()) => {}
                    // 앱 종료로 끊긴 것은 다음에 켤 때 이어서 실행
                    Err(Error::Cancelled) if app.closing.load(Ordering::SeqCst) => return result,
                    Err(Error::Cancelled) => run.errors.push(tr!("Stopped by you.")),
                    Err(e) => run.errors.push(e.to_string()),
                }
                app.store.finish_schedule(&s, &run, app.now())?;
                if result != Err(Error::Cancelled) && !run.errors.is_empty() {
                    return Err(Error::System(run.errors.join("\n")));
                }
                result
            })))
        });
        Ok(())
    }

    fn run_schedule(&self, slack: &Slack, s: &Schedule, run: &mut LastRun) -> Result<()> {
        let who = dm::who_am_i(slack)?;
        if who.account != s.account {
            return Err(Error::System(tr!("The saved key belongs to a different account than the one auto-delete was set up for.")));
        }
        let (lo, hi) = s.message_range(self.now())?;
        for d in &s.dms {
            let msgs = match dm::find_messages(slack, &d.id, &who.user_id, lo, hi) {
                Ok(m) => m,
                Err(e) if e.is_fatal() => return Err(e),
                Err(e) => {
                    run.errors.push(format!("{}: {e}", d.label)); // 나머지 대화는 계속 진행
                    continue;
                }
            };
            if msgs.is_empty() {
                continue;
            }
            {
                // 일부만 지워질 수 있어 이 대화의 개수는 다시 조회할 때까지 비워 둔다
                let mut st = self.st();
                st.job.total += msgs.len();
                let counts = st.counts.get_or_insert_with(|| self.store.load_counts(&who.account));
                counts.remove(&d.id);
            }
            self.save_counts(&who.account);
            let plan: Vec<_> = msgs.iter().map(|m| (d.id.clone(), m.ts.clone())).collect();
            dm::delete_messages(slack, &plan, self.interval, |i, error| {
                let mut st = self.st();
                st.job.done += 1;
                match error {
                    Some(e) => {
                        run.failed += 1;
                        st.fail(&d.label, &msgs[i].text, e);
                    }
                    None => {
                        run.deleted += 1;
                        st.forget(&d.id, &plan[i].1);
                    }
                }
            })?;
        }
        Ok(())
    }

    // ---- 메뉴바 ----

    /// (메뉴에 보일 상태, 자동 삭제가 설정되어 있는지, 문제가 있는지)
    pub fn status(&self) -> (String, bool, bool) {
        let schedule = self.store.load_schedule();
        let on = !matches!(schedule, Ok(None));
        let job = self.job();
        let doing = match job.kind {
            Some("scan") => tr!("Searching"),
            Some("auto") => tr!("Auto-deleting"),
            _ => tr!("Deleting"),
        };
        let last_bad = self.store.load_last_run().is_some_and(|l| l.failed > 0 || !l.errors.is_empty());
        let (text, problem) = match schedule {
            _ if job.running => (format!("{doing} {} / {}", job.done, job.total), false),
            Err(_) => (tr!("Auto-delete settings cannot be read"), true),
            Ok(None) => (tr!("Auto-delete is off"), false),
            Ok(Some(s)) => {
                let text = match s.next_at.and_then(|t| Local.timestamp_opt(t, 0).single()) {
                    Some(t) => {
                        let at = t.format("%m-%d %H:%M");
                        tr!("Auto-delete is on, next run {at}", at)
                    }
                    None => tr!("Scheduled deletion finished"),
                };
                (if last_bad { tr!("{text} (last run had a problem)", text) } else { text }, last_bad)
            }
        };
        (text, on, problem)
    }

    /// 진행 중인 작업을 멈추고, 지운 만큼의 개수가 저장될 때까지 잠시 기다린다.
    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.cancel();
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.job().running && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(test)]
    pub fn reopen_after_shutdown(&self) {
        self.closing.store(false, Ordering::SeqCst);
    }
}
