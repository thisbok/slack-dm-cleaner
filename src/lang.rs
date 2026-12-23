//! 언어팩. 코드에는 영어 문구를 쓰고, 다른 언어는 `lang/<코드>.json`에 "영어": "번역"으로 둔다.
//! 팩에 없는 문구는 영어로 표시된다. 언어를 추가하려면 파일을 만들고 `FILES`에 한 줄 넣는다.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// (코드, 설정에 보일 이름, 번역). 첫 번째가 기본 언어다.
const FILES: [(&str, &str, &str); 2] = [("en", "English", "{}"), ("ko", "한국어", include_str!("../lang/ko.json"))];

pub struct Pack {
    pub code: &'static str,
    pub name: &'static str,
    pub text: HashMap<String, String>,
}

pub static PACKS: LazyLock<Vec<Pack>> = LazyLock::new(|| {
    let load = |(code, name, file)| Pack { code, name, text: serde_json::from_str(file).unwrap_or_default() };
    FILES.into_iter().map(load).collect()
});

static CURRENT: AtomicUsize = AtomicUsize::new(0);

pub fn is_known(code: &str) -> bool {
    FILES.iter().any(|f| f.0 == code)
}

/// 모르는 코드면 기본 언어를 쓴다.
pub fn select(code: &str) {
    CURRENT.store(FILES.iter().position(|f| f.0 == code).unwrap_or(0), Ordering::Relaxed);
}

/// 화면에 넘길 현재 언어의 정보
pub fn for_page() -> Value {
    let p = &PACKS[CURRENT.load(Ordering::Relaxed)];
    let all: Vec<_> = PACKS.iter().map(|p| json!([p.code, p.name])).collect();
    json!({"code": p.code, "text": p.text, "all": all})
}

pub fn translate(english: &str, vars: &[(&str, &dyn Display)]) -> String {
    fill(&PACKS[CURRENT.load(Ordering::Relaxed)], english, vars)
}

/// 번역을 찾아 {이름}을 값으로 바꾼다. 값 안의 중괄호는 다시 해석하지 않는다.
pub fn fill(pack: &Pack, english: &str, vars: &[(&str, &dyn Display)]) -> String {
    let mut rest = pack.text.get(english).map_or(english, String::as_str);
    let mut out = String::new();
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            rest = &rest[before.len()..];
            break;
        };
        match vars.iter().find(|v| v.0 == name) {
            Some((_, value)) => out.push_str(&value.to_string()),
            None => out.push_str(&format!("{{{name}}}")),
        }
        rest = tail;
    }
    out + rest
}

/// 현재 언어의 문구: tr!("Could not save {name}: {e}", name, e)
#[macro_export]
macro_rules! tr {
    ($english:literal $(, $var:ident)*) => {
        $crate::lang::translate($english, &[$((stringify!($var), &$var as &dyn std::fmt::Display)),*])
    };
}
