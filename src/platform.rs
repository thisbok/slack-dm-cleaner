//! OS마다 다른 부분: 키 저장소, 데이터 폴더, 링크 열기, 비공개 파일.
pub use os::*;

#[cfg(target_os = "macos")]
mod os {
    use std::fs::{DirBuilder, File, OpenOptions};
    use std::io::{Result, Write};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// 앱에 들어 있는 화면의 주소
    pub const PAGE_ORIGIN: &str = "app://localhost/";
    const SECURITY: &str = "/usr/bin/security";
    const ACCOUNT: &str = "user-token";

    #[cfg_attr(feature = "demo", allow(dead_code))]
    pub fn data_dir() -> Option<PathBuf> {
        Some(std::env::home_dir()?.join("Library/Application Support/slack-dm-cleaner"))
    }

    pub fn open_url(url: &str) {
        let _ = Command::new("/usr/bin/open").arg(url).spawn();
    }

    /// 다른 사용자가 읽을 수 없는 폴더와 파일
    pub fn create_private_dir(path: &Path) -> Result<()> {
        DirBuilder::new().recursive(true).mode(0o700).create(path)
    }

    pub fn create_private_file(path: &Path) -> Result<File> {
        OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)
    }

    pub fn load_key(service: &str) -> Option<String> {
        let out = Command::new(SECURITY).args(["find-generic-password", "-s", service, "-a", ACCOUNT, "-w"]).output().ok()?;
        out.status.success().then(|| String::from_utf8(out.stdout).ok()).flatten()
    }

    /// `token`에는 공백이나 줄바꿈이 없어야 한다 (check_token_format이 보장).
    pub fn save_key(service: &str, token: &str) -> Result<()> {
        // 토큰이 프로세스 목록에 보이지 않도록 인자가 아닌 stdin으로 전달
        let mut child =
            Command::new(SECURITY).arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let line = format!("add-generic-password -U -s {service} -a {ACCOUNT} -w {token}\n");
        child.stdin.take().expect("stdin").write_all(line.as_bytes())?;
        child.wait().map(|_| ())
    }

    pub fn delete_key(service: &str) {
        let _ = Command::new(SECURITY).args(["delete-generic-password", "-s", service, "-a", ACCOUNT]).output();
    }
}

#[cfg(windows)]
mod os {
    use std::fs::File;
    use std::io::{Error, Result};
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL};

    /// WebView2에서는 사용자 정의 주소가 이 형태로 바뀐다.
    pub const PAGE_ORIGIN: &str = "http://app.localhost/";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    #[cfg_attr(feature = "demo", allow(dead_code))]
    pub fn data_dir() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("SlackDMCleaner"))
    }

    pub fn open_url(url: &str) {
        let (open, url) = (wide("open"), wide(url));
        // SAFETY: 두 문자열은 0으로 끝나고 호출이 끝날 때까지 살아 있다.
        unsafe { ShellExecuteW(null_mut(), open.as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    }

    pub fn show_error(message: &str) {
        let (text, title) = (wide(message), wide("SlackDMCleaner"));
        // SAFETY: 위와 같다.
        unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
    }

    // LOCALAPPDATA 아래는 기본으로 그 사용자(와 관리자)만 읽을 수 있다
    pub fn create_private_dir(path: &Path) -> Result<()> {
        std::fs::create_dir_all(path)
    }

    pub fn create_private_file(path: &Path) -> Result<File> {
        File::create(path)
    }

    /// Windows 자격 증명 관리자에서 읽는다.
    pub fn load_key(service: &str) -> Option<String> {
        let target = wide(service);
        let mut found: *mut CREDENTIALW = null_mut();
        // SAFETY: 성공했을 때만 found를 읽고, 복사한 뒤 CredFree로 한 번 해제한다.
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
                return None;
            }
            let c = &*found;
            let key = if c.CredentialBlob.is_null() {
                None
            } else {
                let blob = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
                String::from_utf8(blob.to_vec()).ok()
            };
            CredFree(found.cast());
            key
        }
    }

    pub fn save_key(service: &str, token: &str) -> Result<()> {
        let (mut target, mut user) = (wide(service), wide("user-token"));
        let mut blob = token.as_bytes().to_vec();
        // SAFETY: CREDENTIALW는 0으로 채워도 되는 구조체이고, 가리키는 버퍼는 호출이 끝날 때까지 살아 있다.
        unsafe {
            let mut c: CREDENTIALW = std::mem::zeroed();
            c.Type = CRED_TYPE_GENERIC;
            c.TargetName = target.as_mut_ptr();
            c.UserName = user.as_mut_ptr();
            c.CredentialBlob = blob.as_mut_ptr();
            c.CredentialBlobSize = blob.len() as u32;
            c.Persist = CRED_PERSIST_LOCAL_MACHINE;
            if CredWriteW(&c, 0) == 0 { Err(Error::last_os_error()) } else { Ok(()) }
        }
    }

    pub fn delete_key(service: &str) {
        let target = wide(service);
        // SAFETY: 0으로 끝나는 문자열이다.
        unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
    }
}
