use crate::app::{App, Job};
use crate::dm::{self, Who};
use crate::fake::Fake;
use crate::lang::{self, PACKS};
use crate::slack::{Error, Slack};
use crate::store::{Count, Counts, Keychain, LastRun, Repeat, Schedule, Store, Target, date_range};
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ME: &str = "T1:ME";

struct T {
    app: Arc<App>,
    fake: Arc<Fake>,
    url: String,
}

fn setup(token: Option<&str>, interval: Duration) -> T {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("sdc-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let (fake, url) = Fake::start();
    let app = App::new(&url, interval, Keychain::Memory(Mutex::new(token.map(String::from))), Store { dir });
    T { app, fake, url }
}

/// 연결 확인과 목록 조회까지 마친 상태
fn ready() -> T {
    let t = setup(Some("xoxp-test"), Duration::ZERO);
    t.ok("check", json!({}));
    t.get("dms");
    t
}

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.app.store.dir());
    }
}

impl T {
    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.app.handle("POST", &format!("/api/{path}"), body.to_string().as_bytes())
    }
    fn ok(&self, path: &str, body: Value) -> Value {
        let (status, v) = self.post(path, body);
        assert_eq!(status, 200, "{path}: {v}");
        v
    }
    fn get(&self, path: &str) -> Value {
        let (status, v) = self.app.handle("GET", &format!("/api/{path}"), b"");
        assert_eq!(status, 200, "{path}: {v}");
        v
    }
    fn finish(&self) -> Job {
        for _ in 0..1000 {
            let job = self.app.job();
            if !job.running {
                return job;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("작업이 끝나지 않음");
    }
    fn scan(&self, body: Value) {
        self.ok("scan", body);
        assert_eq!(self.finish().error, None);
    }
    fn deleted(&self) -> Vec<String> {
        self.fake.deleted.lock().unwrap().iter().map(|(c, ts)| format!("{c} {ts}")).collect()
    }
    fn counts(&self) -> Value {
        self.get("counts").as_object().unwrap().iter().map(|(k, v)| (k.clone(), v["n"].clone())).collect()
    }
    fn sizes(&self) -> Value {
        let r = self.get("results");
        r.as_array().unwrap().iter()
            .map(|g| (g["id"].as_str().unwrap().to_string(), json!(g["msgs"].as_array().unwrap().len()))).collect()
    }
    fn restart(&self) -> T {
        let app = App::new(&self.url, Duration::ZERO, Keychain::Memory(Mutex::new(Some("xoxp-test".into()))),
                           Store { dir: self.app.store.dir().into() });
        let t = T { app, fake: self.fake.clone(), url: self.url.clone() };
        t.ok("check", json!({}));
        t
    }
    /// 이미 실행 시각이 지난 예약을 만든다.
    fn due(&self, s: Schedule) {
        self.app.store.save_schedule(s, 0).unwrap();
        let s = Schedule { next_at: Some(1000), ..self.app.store.load_schedule().unwrap().unwrap() };
        std::fs::write(self.app.store.dir().join("schedule.json"), serde_json::to_vec(&s).unwrap()).unwrap();
    }
    fn run_due(&self) -> Job {
        self.app.tick().unwrap();
        self.finish()
    }
    fn schedule(&self) -> Option<Schedule> {
        self.app.store.load_schedule().unwrap()
    }
}

fn daily(ids: &[&str]) -> Schedule {
    Schedule {
        account: ME.into(),
        dms: ids.iter().map(|i| Target { id: i.to_string(), label: i.to_string() }).collect(),
        days: Some(1), after: None, before: None, time: "10:00".into(), repeat: Repeat::Daily,
        weekday: None, date: None, next_at: None,
    }
}

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
    Local.with_ymd_and_hms(y, m, d, h, min, 0).unwrap().timestamp()
}

#[test]
fn lists_dms_with_and_without_bulk() {
    let t = setup(Some("x"), Duration::ZERO);
    let slack = Slack::new(&t.url, "x");
    for (bulk, infos) in [(50, 2), (1, 1)] {
        t.fake.calls.lock().unwrap().clear();
        let dms = dm::list_dms_with(&slack, bulk).unwrap();
        let seen: Vec<_> = dms.iter().map(|d| (d.id.as_str(), d.kind, d.deactivated)).collect();
        assert_eq!(seen, [("D1", "DM", false), ("D2", "DM", true), ("G1", "group", false)]);
        assert_eq!(dms[0].label, "Kim");
        assert_eq!(t.fake.calls.lock().unwrap().iter().filter(|c| *c == "users.info").count(), infos);
    }
}

#[test]
fn finds_only_my_messages_including_replies_on_old_threads() {
    let t = setup(None, Duration::ZERO);
    let slack = Slack::new(&t.url, "x");
    let find = |a, b| -> Vec<String> {
        dm::find_messages(&slack, "D1", "ME", a, b).unwrap().into_iter().map(|m| m.ts).collect()
    };
    assert_eq!(find(None, None), ["50.0", "350.0", "400.0"]);
    assert_eq!(find(Some(200.0), Some(380.0)), ["350.0"]);
    assert_eq!(find(Some(50.0), Some(350.0)), ["50.0"]); // 시작 포함, 끝 제외
}

#[test]
fn thread_is_skipped_only_when_certain() {
    let f = |v: Value, after| dm::may_have_my_reply(&v, "ME", after);
    assert!(f(json!({"reply_count": 2}), None));
    assert!(f(json!({"reply_users": ["A"], "reply_users_count": 2}), None));
    assert!(f(json!({"reply_users": ["ME"], "reply_users_count": 1}), None));
    assert!(!f(json!({"reply_users": ["A"], "reply_users_count": 1}), None));
    assert!(!f(json!({"latest_reply": "10.0"}), Some(20.0)));
}

#[test]
fn date_ranges() {
    let (lo, hi) = date_range(Some("2026-01-01"), Some("2026-06-30")).unwrap();
    assert_eq!((lo, hi), (Some(at(2026, 1, 1, 0, 0) as f64), Some(at(2026, 7, 1, 0, 0) as f64)));
    assert_eq!(date_range(None, None).unwrap(), (None, None));
    assert!(date_range(Some("2026-01-01"), Some("2026-01-01")).is_ok());
    for (a, b) in [("2026-02-30", "2026-03-01"), ("2026-1-1", "2026-03-01"), ("x", "2026-03-01"), ("2026-03-02", "2026-03-01")] {
        assert!(date_range(Some(a), Some(b)).is_err(), "{a} {b}");
    }
}

#[test]
fn next_run_times() {
    let now = at(2026, 12, 23, 10, 0); // 수요일
    let next = |repeat, time: &str, weekday, date: Option<&str>| {
        Schedule { repeat, time: time.into(), weekday, date: date.map(String::from), ..daily(&[]) }.next_run(now)
    };
    assert_eq!(next(Repeat::Daily, "10:00", None, None), Ok(at(2026, 12, 24, 10, 0)));
    assert_eq!(next(Repeat::Daily, "10:01", None, None), Ok(at(2026, 12, 23, 10, 1)));
    assert_eq!(next(Repeat::Weekly, "10:00", Some(0), None), Ok(at(2026, 12, 27, 10, 0)));
    assert_eq!(next(Repeat::Weekly, "10:00", Some(3), None), Ok(at(2026, 12, 30, 10, 0)));
    assert_eq!(next(Repeat::Once, "10:00", None, Some("2027-01-05")), Ok(at(2027, 1, 5, 10, 0)));
    for bad in [next(Repeat::Weekly, "10:00", Some(7), None), next(Repeat::Weekly, "10:00", None, None),
                next(Repeat::Once, "10:00", None, None), next(Repeat::Daily, "24:00", None, None), next(Repeat::Daily, "1:00", None, None)] {
        assert!(bad.is_err());
    }
}

#[test]
fn key_setup() {
    let t = setup(None, Duration::ZERO);
    assert_eq!(t.ok("check", json!({})), json!({"saved": false}));
    assert_eq!(t.app.handle("GET", "/api/dms", b"").0, 400);
    for bad in ["xoxb-bot", "xoxp-a\nxoxp-b", "xoxp-a b", ""] {
        assert_eq!(t.post("login", json!({"token": bad})).0, 400, "{bad:?}");
    }
    let (status, v) = t.post("login", json!({"token": "xoxp-bad"}));
    assert_eq!(status, 502);
    assert!(v["error"].as_str().unwrap().contains("the key is not valid"));
    // 확인만 하면 저장하지 않는다
    let r = t.ok("check", json!({"token": "xoxp-few"}));
    assert_eq!((&r["saved"], &r["missing"]), (&json!(false), &json!(["users:read"])));
    assert_eq!(t.app.keychain.load(), None);
    let r = t.ok("login", json!({"token": " xoxp-good "}));
    assert_eq!((&r["user"], &r["missing"]), (&json!("me"), &json!([])));
    assert!(!r.to_string().contains("xoxp"));
    assert_eq!(t.app.keychain.load().as_deref(), Some("xoxp-good"));
    t.get("dms");
    t.scan(json!({"ids": ["D1"]}));
    t.ok("logout", json!({}));
    assert_eq!(t.app.keychain.load(), None);
    assert_eq!(t.get("results"), json!([]));
    assert_eq!(t.app.handle("GET", "/api/dms", b"").0, 400);
}

#[test]
fn scans_and_deletes_only_selected() {
    let t = ready();
    t.scan(json!({"ids": ["D1", "D2", "D1"], "after": "", "before": ""}));
    assert_eq!(t.sizes(), json!({"D1": 3, "D2": 1}));
    // 남의 메시지가 섞이면 전부 거부
    assert_eq!(t.post("delete", json!({"items": [["D1", "50.0"], ["D1", "300.0"]]})).0, 400);
    assert_eq!(t.post("delete", json!({"items": []})).0, 400);
    assert!(t.deleted().is_empty());
    *t.fake.throttle.lock().unwrap() = true; // 429를 받아도 이어서 성공
    t.ok("delete", json!({"items": [["D1", "50.0"], ["D1", "50.0"]]}));
    assert_eq!(t.finish().done, 1);
    assert_eq!(t.deleted(), ["D1 50.0"]);
    assert_eq!(t.fake.calls.lock().unwrap().iter().filter(|c| *c == "chat.delete").count(), 2);
    assert_eq!((t.sizes(), t.counts()), (json!({"D1": 2, "D2": 1}), json!({"D1": 2, "D2": 1})));
    assert_eq!(t.post("scan", json!({"ids": ["C9"]})).0, 400);
    assert_eq!(t.post("scan", json!({"ids": []})).0, 400);
}

#[test]
fn scan_skips_only_unavailable_conversations() {
    let t = ready();
    let all = json!({"ids": ["D1", "D2", "G1"]});
    t.fake.broken.lock().unwrap().insert("D2".into(), "channel_not_found".into());
    t.ok("scan", all.clone());
    let job = t.finish();
    assert_eq!((job.error, job.done), (None, 3));
    let warning = job.warning.unwrap();
    assert!(warning.contains("skipped (1)") && warning.ends_with("- Lee [channel_not_found]"), "{warning}");
    assert_eq!((t.sizes(), t.counts()), (json!({"D1": 3}), json!({"D1": 3, "G1": 0}))); // 모르는 개수를 0으로 적지 않는다
    // 키 문제처럼 모든 대화에 해당하는 오류는 멈춘다
    t.fake.broken.lock().unwrap().insert("D2".into(), "token_revoked".into());
    t.ok("scan", all);
    assert!(t.finish().error.unwrap().contains("token_revoked"));
}

#[test]
fn failed_message_is_reported_and_kept() {
    let t = ready();
    t.fake.history.lock().unwrap().insert("D2".into(), vec![
        json!({"ts": "667.0", "user": "ME", "text": "fine"}), json!({"ts": "666.0", "user": "ME", "text": "locked"})]);
    t.scan(json!({"ids": ["D2"]}));
    t.ok("delete", json!({"items": [["D2", "666.0"], ["D2", "667.0"]]}));
    let job = json!(t.finish());
    assert_eq!(job["failed"], json!([{"label": "Lee", "text": "locked", "error": "cant_delete_message"}]));
    assert_eq!(t.sizes(), json!({"D2": 1}));
}

#[test]
fn cancel_stops_deleting_and_blocks_overlap() {
    let t = setup(Some("xoxp-test"), Duration::from_secs(30));
    t.ok("check", json!({}));
    t.get("dms");
    t.scan(json!({"ids": ["D1"]}));
    t.ok("delete", json!({"items": [["D1", "50.0"], ["D1", "350.0"]]}));
    while t.app.job().done == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(t.post("scan", json!({"ids": ["D1"]})).0, 400);
    assert_eq!(t.post("login", json!({"token": "xoxp-other"})).0, 400);
    assert_eq!(t.app.keychain.load().as_deref(), Some("xoxp-test"));
    t.ok("cancel", json!({}));
    assert!(t.finish().cancelled);
    assert_eq!(t.deleted(), ["D1 50.0"]);
    assert_eq!(t.restart().counts(), json!({"D1": 2})); // 멈춰도 지운 만큼 저장
}

#[test]
fn counts_persist_and_merge() {
    let t = ready();
    t.scan(json!({"ids": ["D1", "G1"]}));
    let again = t.restart();
    assert_eq!(again.counts(), json!({"D1": 3, "G1": 0}));
    again.get("dms");
    // 저장된 개수만으로는 삭제할 수 없다
    assert_eq!(again.post("delete", json!({"items": [["D1", "50.0"]]})).0, 400);
    again.scan(json!({"ids": ["D2"], "before": "2020-01-01"}));
    assert_eq!(again.counts(), json!({"D1": 3, "D2": 1, "G1": 0}));
    assert_eq!(again.get("counts")["D2"]["before"], "2020-01-01");
    let file = again.app.store.dir().join("counts.json");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
    assert!(!std::fs::read_to_string(&file).unwrap().contains("bye"));
    assert!(again.app.store.load_counts("T1:OTHER").is_empty());
    std::fs::write(&file, "{broken").unwrap();
    assert!(again.app.store.load_counts(ME).is_empty());
}

#[test]
fn schedule_validation() {
    let t = ready();
    let good = json!({"ids": ["D1", "D2"], "days": 90, "time": "04:30", "repeat": "once", "date": "2999-01-05"});
    let range = json!({"days": null, "after": "2026-01-01", "before": "2026-06-30"});
    let with = |patches: &[&Value]| {
        let mut v = good.clone();
        for p in patches {
            v.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        }
        v
    };
    for bad in [json!({"ids": []}), json!({"ids": ["C9"]}), json!({"ids": null}), json!({"days": 0}), json!({"days": "90"}),
                json!({"days": -1}), json!({"days": 9999}), json!({"time": "24:00"}), json!({"time": null}), json!({"repeat": "x"}),
                json!({"repeat": "weekly", "weekday": 7}), json!({"date": null}), json!({"date": "2999-02-30"}), json!({"date": "2020-01-01"})] {
        assert_eq!(t.post("schedule", with(&[&bad])).0, 400, "{bad}");
    }
    for bad in [json!({"before": null}), json!({"before": ""}), json!({"before": "2025-12-31"}), json!({"after": "x"}), json!({"after": 1})] {
        assert_eq!(t.post("schedule", with(&[&range, &bad])).0, 400, "{bad}");
    }
    assert_eq!(t.schedule(), None);
    let r = t.ok("schedule", with(&[]));
    assert_eq!((&r["schedule"]["dms"][1]["label"], &r["last"]), (&json!("Lee"), &Value::Null));
    let r = t.ok("schedule", with(&[&range, &json!({"after": ""})]));
    assert_eq!((&r["schedule"]["days"], &r["schedule"]["after"], &r["schedule"]["before"]), (&Value::Null, &Value::Null, &json!("2026-06-30")));
    assert!(!t.run_due().running); // 아직 시각 전
    assert!(t.deleted().is_empty());
    assert!(t.app.status().0.contains("Auto-delete is on"));
    assert_eq!(t.ok("schedule/off", json!({}))["schedule"], Value::Null);
}

#[test]
fn schedule_deletes_only_targets_and_old() {
    let t = ready();
    t.scan(json!({"ids": ["D1", "D2"]}));
    t.due(daily(&["D1"]));
    *t.app.clock.lock().unwrap() = Some(86400 + 380); // 380초 이전 메시지만 대상
    let job = t.run_due();
    assert_eq!((job.kind, job.done, job.total, job.error), (Some("auto"), 2, 2, None));
    assert_eq!(t.deleted(), ["D1 50.0", "D1 350.0"]);
    assert_eq!((t.counts(), t.sizes()), (json!({"D2": 1}), json!({"D1": 1, "D2": 1})));
    assert_eq!(t.app.store.load_last_run().unwrap().deleted, 2);
    assert!(t.schedule().unwrap().next_at.unwrap() > 86400 + 380);
}

#[test]
fn schedule_by_message_date_includes_whole_end_day() {
    let t = ready();
    let (lo, hi) = (at(2026, 1, 1, 0, 0), at(2026, 7, 1, 0, 0));
    let msgs = [hi, hi - 1, lo, lo - 1].map(|s| json!({"ts": format!("{s}.000000"), "user": "ME", "text": "m"}));
    t.fake.history.lock().unwrap().insert("D1".into(), msgs.to_vec());
    t.due(Schedule { days: None, after: Some("2026-01-01".into()), before: Some("2026-06-30".into()), ..daily(&["D1"]) });
    t.run_due();
    assert_eq!(t.deleted(), [format!("D1 {lo}.000000"), format!("D1 {}.000000", hi - 1)]);
}

#[test]
fn schedule_once_runs_once_even_without_window() {
    let t = setup(Some("xoxp-test"), Duration::ZERO); // 화면을 연 적이 없어도 동작
    t.due(Schedule { repeat: Repeat::Once, date: Some("2999-01-01".into()), ..daily(&["D1"]) });
    t.run_due();
    assert_eq!(t.deleted().len(), 3);
    assert_eq!(t.schedule().unwrap().next_at, None);
    t.run_due();
    assert_eq!(t.deleted().len(), 3);
}

#[test]
fn schedule_problems_are_recorded() {
    let t = ready();
    t.due(Schedule { account: "T1:OTHER".into(), ..daily(&["D1"]) });
    assert!(t.run_due().error.unwrap().contains("different account"));
    assert!(t.deleted().is_empty());
    assert!(t.app.status().2);
    t.due(daily(&["BAD", "D2"])); // 한 대화의 오류가 나머지를 막지 않는다
    t.run_due();
    assert_eq!(t.deleted(), ["D2 70.0"]);
    assert!(t.app.store.load_last_run().unwrap().errors[0].contains("channel_not_found"));
    let no_key = setup(None, Duration::ZERO);
    no_key.due(daily(&["D1"]));
    assert!(no_key.run_due().error.unwrap().contains("Slack key"));
    // 손상된 설정으로는 아무것도 지우지 않고, 끌 수는 있다
    std::fs::write(t.app.store.dir().join("schedule.json"), "{}").unwrap();
    assert!(t.app.tick().is_err());
    assert_eq!(t.deleted().len(), 1);
    t.app.schedule_off().unwrap();
    assert_eq!(t.schedule(), None);
}

#[test]
fn schedule_interrupted_by_quit_resumes_but_by_user_does_not() {
    for quit in [true, false] {
        let t = setup(Some("xoxp-test"), Duration::from_secs(30));
        t.due(daily(&["D1"]));
        t.app.tick().unwrap();
        while t.app.job().done == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        if quit { t.app.shutdown() } else { t.app.cancel() }
        assert!(t.finish().cancelled);
        assert_eq!(t.schedule().unwrap().next_at == Some(1000), quit);
        if quit {
            t.app.reopen_after_shutdown();
        }
    }
}

#[test]
fn schedule_follows_account_and_waits_for_other_jobs() {
    let t = ready();
    t.app.store.save_schedule(daily(&["D1"]), 0).unwrap();
    t.ok("login", json!({"token": "xoxp-rotated"})); // 같은 계정이면 유지
    assert!(t.schedule().is_some());
    t.ok("logout", json!({}));
    assert_eq!(t.schedule(), None);
    t.app.store.save_schedule(Schedule { account: "T1:OTHER".into(), ..daily(&["D1"]) }, 0).unwrap();
    t.ok("login", json!({"token": "xoxp-new"}));
    assert_eq!(t.schedule(), None);
}

#[test]
fn schedule_changed_during_run_is_not_overwritten() {
    let t = ready();
    t.app.store.save_schedule(daily(&["D1"]), 0).unwrap();
    let ran = t.schedule().unwrap();
    let run = LastRun { at: 1, deleted: 1, failed: 0, errors: vec![] };
    t.app.store.save_schedule(daily(&["D2"]), 0).unwrap();
    t.app.store.finish_schedule(&ran, &run, 5).unwrap();
    assert_eq!((t.schedule().unwrap().dms[0].id.as_str(), t.app.store.load_last_run()), ("D2", None));
    t.app.store.remove_schedule().unwrap();
    t.app.store.finish_schedule(&ran, &run, 5).unwrap();
    assert_eq!(t.schedule(), None);
}

#[test]
fn reads_files_written_by_python_version() {
    let t = setup(None, Duration::ZERO);
    std::fs::create_dir_all(t.app.store.dir()).unwrap();
    let write = |n: &str, s: &str| std::fs::write(t.app.store.dir().join(n), s).unwrap();
    write("schedule.json", r#"{"account": "T1:ME", "dms": [{"id": "D1", "label": "김"}], "days": 90, "time": "10:00",
        "repeat": "weekly", "weekday": 1, "date": null, "after": null, "before": null, "next_at": 1798000000}"#);
    write("counts.json", r#"{"account": "T1:ME", "counts": {"D1": {"n": 3, "after": null, "before": null, "at": 1}}}"#);
    write("last-run.json", r#"{"at": 1, "deleted": 2, "failed": 0, "errors": []}"#);
    assert_eq!(t.schedule().unwrap().weekday, Some(1));
    assert_eq!(t.app.store.load_counts(ME), Counts::from([("D1".into(), Count { n: 3, after: None, before: None, at: 1 })]));
    assert_eq!(t.app.store.load_last_run().unwrap().deleted, 2);
    let who = Who { user: String::new(), team: String::new(), user_id: "ME".into(), account: ME.into(), missing: vec![] };
    t.app.store.account_changed(Some(&who)).unwrap();
    assert!(t.schedule().is_some());
}

#[test]
fn network_failure_stops_on_cancel() {
    let slack = Arc::new(Slack::new("http://127.0.0.1:1/", "x"));
    let s = slack.clone();
    let h = std::thread::spawn(move || s.call("auth.test", &[]));
    std::thread::sleep(Duration::from_millis(100));
    slack.cancel();
    assert_eq!(h.join().unwrap(), Err(Error::Cancelled));
}

#[test]
fn language_setting() {
    let t = setup(None, Duration::ZERO);
    assert_eq!(t.app.store.load_lang(), ""); // 저장된 값이 없으면 기본 언어
    t.app.store.save_lang("ko").unwrap();
    assert_eq!(t.app.store.load_lang(), "ko");
    assert_eq!(t.post("lang", json!({"lang": "xx"})).0, 400);
    assert_eq!(t.app.store.load_lang(), "ko");
    t.ok("lang", json!({"lang": "en"})); // 다른 테스트와 언어를 공유하므로 여기서는 영어로만 바꿔 본다
    assert_eq!(t.app.store.load_lang(), "en");
    std::fs::write(t.app.store.dir().join("settings.json"), "{broken").unwrap();
    assert_eq!(t.app.store.load_lang(), "");
}

#[test]
fn language_pack_fills_and_falls_back_to_english() {
    let ko = PACKS.iter().find(|p| p.code == "ko").unwrap();
    assert_eq!(PACKS[0].code, "en");
    assert_eq!(lang::fill(ko, "Could not save {name}: {e}", &[("name", &"a{e}"), ("e", &1)]), "a{e} 파일을 저장하지 못했습니다: 1");
    assert_eq!(lang::fill(ko, "Not translated {n} {x} {", &[("n", &2)]), "Not translated 2 {x} {");
}

/// 코드에 쓴 문구가 모든 언어팩에 있고, 쓰지 않는 번역이나 잘못된 {이름}이 없는지 확인한다.
#[test]
fn language_packs_are_complete() {
    let page = include_str!("../ui.html");
    let rust = [include_str!("app.rs"), include_str!("dm.rs"), include_str!("main.rs"), include_str!("platform.rs"), include_str!("slack.rs"), include_str!("store.rs")].concat();
    let literals = |src: &str, call: &str| -> Vec<String> {
        src.match_indices(call).filter(|(i, _)| !src[..*i].ends_with(|c: char| c.is_alphanumeric() || "_$.".contains(c)))
            .map(|(i, _)| {
                let from = &src[i + call.len() - 1..];
                serde_json::Deserializer::from_str(from).into_iter::<String>().next().unwrap().unwrap()
            }).collect()
    };
    let used = [literals(&rust, "tr!(\""), literals(page, "t(\"")].concat();
    assert!(used.len() > 100);
    let names = |s: &str| -> std::collections::BTreeSet<String> {
        s.split('{').skip(1).filter_map(|p| Some(p.split_once('}')?.0.to_string())).collect()
    };
    let source = format!("{rust}{page}").replace("&amp;", "&").replace("\\n", "\n");
    for pack in &PACKS[1..] {
        for key in &used {
            assert!(pack.text.contains_key(key), "{}: 번역 없음: {key}", pack.code);
        }
        for (key, text) in &pack.text {
            assert!(source.contains(key.as_str()), "{}: 쓰지 않는 번역: {key}", pack.code);
            assert_eq!(names(key), names(text), "{}: {key}", pack.code);
        }
    }
}

/// 이 컴퓨터의 실제 키 저장소를 별도 이름으로 확인한다. 앱이 쓰는 항목은 건드리지 않는다.
#[test]
#[ignore = "실제 키 저장소 사용"]
fn system_key_store_works() {
    let k = Keychain::System("slack-dm-cleaner-selftest");
    k.delete().unwrap();
    for token in ["xoxp-1-first", "xoxp-2-second"] {
        k.save(token).unwrap();
        assert_eq!(k.load().as_deref(), Some(token));
    }
    k.delete().unwrap();
    assert_eq!(k.load(), None);
}

/// 실제 HTTPS 인증서 확인. 가짜 키라서 Slack이 거절하는 것까지가 정상이다: cargo test -- --ignored
#[test]
#[ignore = "인터넷 연결 필요"]
fn https_works() {
    let reply = Slack::new("https://slack.com/api/", "none").call("auth.test", &[]);
    assert_eq!(reply, Err(Error::Slack("auth.test".into(), "invalid_auth".into(), None)));
}
