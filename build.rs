//! Windows 실행 파일에 아이콘과 이름을 넣는다.
fn main() {
    println!("cargo:rerun-if-changed=assets/AppIcon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/AppIcon.ico")
        .set("ProductName", "SlackDMCleaner")
        .set("FileDescription", "SlackDMCleaner")
        .compile()
        .expect("resource");
}
