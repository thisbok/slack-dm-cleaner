//! 키체인과 파일 저장. 형식과 위치가 Python 간단 버전과 같아 서로 이어 쓸 수 있다.
use crate::dm::{Dm, Who};
use crate::slack::{Error, Result, bad};
use crate::tr;
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

const SERVICE: &str = "slack-dm-cleaner";
const ACCOUNT: &str = "user-token";
const SECURITY: &str = "/usr/bin/security";

pub enum Keychain {
    #[cfg_attr(feature = "demo", allow(dead_code))]
    Mac,
    /// 테스트와 demo 전용. 실제 키체인에 닿지 않는다.
    #[allow(dead_code)]
    Memory(Mutex<Option<String>>),
}

impl Keychain {
    pub fn load(&self) -> Option<String> {
        if let Keychain::Memory(m) = self {
            return m.lock().unwrap().clone();
        }
        let out = Command::new(SECURITY).args(["find-generic-password", "-s", SERVICE, "-a", ACCOUNT, "-w"]).output().ok()?;
        let token = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (out.status.success() && !token.is_empty()).then_some(token)
    }

    /// `token`은 check_token_format을 통과한 값이어야 한다.
    pub fn save(&self, token: &str) -> Result<()> {
        if let Keychain::Memory(m) = self {
            *m.lock().unwrap() = Some(token.into());
            return Ok(());
        }
        // 토큰이 프로세스 목록에 보이지 않도록 인자가 아닌 stdin으로 전달
        let run = || -> std::io::Result<()> {
            let mut child = Command::new(SECURITY)
                .arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
            let line = format!("add-generic-password -U -s {SERVICE} -a {ACCOUNT} -w {token}\n");
            child.stdin.take().unwrap().write_all(line.as_bytes())?;
            child.wait().map(|_| ())
        };
        if run().is_err() || self.load().as_deref() != Some(token) {
            return Err(Error::System(tr!("Could not save the key in the Keychain.")));
        }
        Ok(())
    }

    pub fn delete(&self) -> Result<()> {
        if let Keychain::Memory(m) = self {
            *m.lock().unwrap() = None;
            return Ok(());
        }
        let _ = Command::new(SECURITY).args(["delete-generic-password", "-s", SERVICE, "-a", ACCOUNT]).output();
        match self.load() {
            None => Ok(()),
            Some(_) => Err(Error::System(tr!("Could not delete the key from the Keychain."))),
        }
    }
}

/// 대화별로 마지막에 조회한 개수 (참고용)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Count {
    pub n: usize,
    pub after: Option<String>,
    pub before: Option<String>,
    pub at: i64,
}

pub type Counts = BTreeMap<String, Count>;

#[derive(Serialize, Deserialize)]
struct CountsFile {
    account: String,
    counts: Counts,
}

#[derive(Serialize, Deserialize)]
struct Settings {
    lang: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    Once,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Target {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Schedule {
    pub account: String,
    pub dms: Vec<Target>,
    /// 값이 있으면 N일 지난 메시지, 없으면 after~before에 보낸 메시지
    pub days: Option<u32>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub time: String,
    pub repeat: Repeat,
    /// 0 = 일요일
    pub weekday: Option<u32>,
    pub date: Option<String>,
    /// None이면 한 번만 실행하는 예약이 끝난 상태
    pub next_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LastRun {
    pub at: i64,
    pub deleted: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

fn parse_date(s: &str) -> Result<NaiveDate> {
    // chrono는 2026-6-1도 받으므로 길이까지 확인해 형식을 하나로 고정한다
    match NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        Ok(d) if s.len() == 10 => Ok(d),
        _ => bad(tr!("The date is not valid.")),
    }
}

fn local(date: NaiveDate, time: NaiveTime) -> Result<DateTime<Local>> {
    let dt = date.and_time(time);
    // 서머타임으로 없는 시각이면 한 시간 뒤로 본다
    Local.from_local_datetime(&dt).earliest()
        .or_else(|| Local.from_local_datetime(&(dt + chrono::TimeDelta::hours(1))).earliest())
        .ok_or_else(|| Error::Bad(tr!("The date could not be used.")))
}

type Range = (Option<f64>, Option<f64>);

/// 날짜(둘 다 그날 포함, None이면 제한 없음)를 [시작, 끝) 시각으로 바꾼다.
pub fn date_range(after: Option<&str>, before: Option<&str>) -> Result<Range> {
    let start = |d: NaiveDate| Ok(local(d, NaiveTime::MIN)?.timestamp() as f64);
    let lo = after.map(|s| start(parse_date(s)?)).transpose()?;
    let hi = before.map(|s| start(parse_date(s)? + Days::new(1))).transpose()?;
    match (lo, hi) {
        (Some(l), Some(h)) if l >= h => bad(tr!("The start date is after the end date.")),
        r => Ok(r),
    }
}

impl Schedule {
    /// 삭제할 메시지의 [시작, 끝) 시각
    pub fn message_range(&self, now: i64) -> Result<Range> {
        match (self.days, &self.before) {
            (Some(1..=3650), _) => Ok((None, Some((now - i64::from(self.days.unwrap()) * 86400) as f64))),
            (Some(_), _) => bad(tr!("The age must be between 1 and 3650 days.")),
            // 끝이 없으면 앞으로 쓸 메시지까지 계속 지워지므로 허용하지 않는다
            (None, None) => bad(tr!("Set the dates of the messages to delete.")),
            (None, Some(b)) => date_range(self.after.as_deref(), Some(b)),
        }
    }

    /// now 이후의 다음 실행 시각. 한 번만 실행하는 예약은 지정한 시각 그대로.
    pub fn next_run(&self, now: i64) -> Result<i64> {
        let time = match NaiveTime::parse_from_str(&self.time, "%H:%M") {
            Ok(t) if self.time.len() == 5 => t,
            _ => return bad(tr!("The run time is not valid.")),
        };
        if self.repeat == Repeat::Once {
            let Some(date) = &self.date else { return bad(tr!("Choose a date to run.")) };
            return Ok(local(parse_date(date)?, time)?.timestamp());
        }
        if self.repeat == Repeat::Weekly && self.weekday.is_none_or(|d| d > 6) {
            return bad(tr!("The day of the week is not valid."));
        }
        let today = Local.timestamp_opt(now, 0).single().map(|t| t.date_naive());
        for date in today.into_iter().flat_map(|d| d.iter_days().take(9)) {
            let right_day = self.repeat == Repeat::Daily || Some(date.weekday().num_days_from_sunday()) == self.weekday;
            let t = local(date, time)?.timestamp();
            if right_day && t > now {
                return Ok(t);
            }
        }
        bad(tr!("Could not work out the next run time."))
    }
}

pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn write(&self, name: &str, data: &impl Serialize) -> Result<()> {
        let run = || -> std::io::Result<()> {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)?;
            let tmp = self.path(&format!("{name}.tmp"));
            let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
            f.write_all(&serde_json::to_vec(data)?)?;
            f.sync_all()?;
            fs::rename(tmp, self.path(name))
        };
        run().map_err(|e| Error::System(tr!("Could not save {name}: {e}", name, e)))
    }

    fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let broken = |e: String| Error::System(tr!("Could not read {name}: {e}", name, e));
        match fs::read(self.path(name)) {
            Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| broken(e.to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(broken(e.to_string())),
        }
    }

    fn remove(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.path(name)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(Error::System(tr!("Could not remove {name}: {e}", name, e))),
            _ => Ok(()),
        }
    }

    /// 고른 언어 코드. 저장된 값이 없거나 읽을 수 없으면 빈 문자열(기본 언어).
    pub fn load_lang(&self) -> String {
        self.read::<Settings>("settings.json").ok().flatten().map(|s| s.lang).unwrap_or_default()
    }

    pub fn save_lang(&self, code: &str) -> Result<()> {
        self.write("settings.json", &Settings { lang: code.into() })
    }

    /// 다른 계정의 파일이거나 읽을 수 없으면 빈 값
    pub fn load_counts(&self, account: &str) -> Counts {
        match self.read::<CountsFile>("counts.json") {
            Ok(Some(f)) if f.account == account => f.counts,
            _ => Counts::new(),
        }
    }

    pub fn save_counts(&self, account: &str, counts: &Counts) -> Result<()> {
        self.write("counts.json", &CountsFile { account: account.into(), counts: counts.clone() })
    }

    pub fn load_schedule(&self) -> Result<Option<Schedule>> {
        let hint = |e: Error| Error::System(tr!("Could not read the auto-delete settings. Turn off auto-delete in the menu bar and set it up again. ({e})", e));
        let Some(s) = self.read::<Schedule>("schedule.json").map_err(hint)? else { return Ok(None) };
        s.next_run(0).and_then(|_| s.message_range(0)).map_err(hint)?;
        Ok(Some(s))
    }

    /// 검증하고 다음 실행 시각을 채워 저장한다.
    pub fn save_schedule(&self, mut s: Schedule, now: i64) -> Result<()> {
        s.message_range(now)?;
        let at = s.next_run(now)?;
        if at <= now {
            return bad(tr!("That date and time have already passed."));
        }
        s.next_at = Some(at);
        self.remove("last-run.json")?;
        self.write("schedule.json", &s)
    }

    pub fn remove_schedule(&self) -> Result<()> {
        self.remove("schedule.json")?;
        self.remove("last-run.json")
    }

    pub fn load_last_run(&self) -> Option<LastRun> {
        self.read("last-run.json").ok().flatten()
    }

    /// 결과를 남기고 다음 실행을 잡는다. 실행 중에 바뀌거나 꺼진 예약은 건드리지 않는다.
    pub fn finish_schedule(&self, ran: &Schedule, result: &LastRun, now: i64) -> Result<()> {
        if self.load_schedule()?.as_ref() != Some(ran) {
            return Ok(());
        }
        let next_at = if ran.repeat == Repeat::Once { None } else { Some(ran.next_run(now)?) };
        self.write("schedule.json", &Schedule { next_at, ..ran.clone() })?;
        self.write("last-run.json", result)
    }

    /// 키를 바꾸거나 지웠을 때(None) 이전 계정의 데이터를 정리한다.
    pub fn account_changed(&self, who: Option<&Who>) -> Result<()> {
        self.remove("counts.json")?;
        let same = match (self.load_schedule(), who) {
            (Ok(Some(s)), Some(w)) => s.account == w.account,
            _ => false,
        };
        if same { Ok(()) } else { self.remove_schedule() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl From<&Dm> for Target {
    fn from(d: &Dm) -> Self {
        Target { id: d.id.clone(), label: d.label.clone() }
    }
}
