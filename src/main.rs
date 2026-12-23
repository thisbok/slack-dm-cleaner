//! 메뉴바(macOS)와 트레이(Windows) 앱의 창, 메뉴, 화면 연결.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")] // 콘솔 창을 띄우지 않음
mod app;
mod dm;
#[cfg(any(test, feature = "demo"))]
mod fake;
mod lang;
mod platform;
mod slack;
mod store;
#[cfg(test)]
mod tests;

use app::App;
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;
use store::{Keychain, Store};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopWindowTarget};
#[cfg(target_os = "macos")]
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};
use wry::http::Response;
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const PAGE: &str = include_str!("../ui.html");
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self' app:; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const SLACK_APPS: &str = "https://api.slack.com/apps";

enum UserEvent {
    Menu(MenuEvent),
    /// 메뉴에 보이는 상태가 달라졌을 수 있음
    Status,
    /// 창을 보여 달라는 요청 (앱을 한 번 더 실행했거나 트레이 아이콘을 누름)
    Show,
}

fn open_app() -> Arc<App> {
    #[cfg(feature = "demo")]
    {
        let (_, url) = fake::Fake::start();
        let dir = std::env::temp_dir().join(format!("slack-dm-demo-{}", std::process::id()));
        App::new(&url, Duration::from_millis(300), Keychain::Memory(Default::default()), Store { dir })
    }
    #[cfg(not(feature = "demo"))]
    {
        let dir = platform::data_dir().expect("user folder not found");
        // chat.delete 한도: 분당 약 50회
        App::new("https://slack.com/api/", Duration::from_millis(1200), Keychain::System("slack-dm-cleaner"), Store { dir })
    }
}

/// 두 개가 동시에 실행되어 예약이 겹치지 않게 한다. 돌려받은 파일을 쥐고 있는 동안 유효하다.
fn single_instance(app: &App) -> Option<std::fs::File> {
    let dir = app.store.dir();
    std::fs::create_dir_all(dir).ok()?;
    let f = std::fs::File::create(dir.join("app.lock")).ok()?;
    f.try_lock().ok()?;
    Some(f)
}

/// 화면의 lang-pack 자리에 현재 언어팩을 넣는다.
fn page() -> String {
    const OPEN: &str = "<script id=\"lang-pack\" type=\"application/json\">";
    let (head, rest) = PAGE.split_once(OPEN).expect("lang-pack");
    let (_, tail) = rest.split_once("</script>").expect("lang-pack");
    let pack = lang::for_page().to_string().replace('<', "\\u003c"); // 번역에 태그가 있어도 스크립트를 벗어나지 못한다
    format!("{head}{OPEN}{pack}</script>{tail}")
}

fn respond(app: &Arc<App>, req: wry::http::Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let (method, path) = (req.method().as_str(), req.uri().path());
    #[cfg(feature = "demo")]
    if path == "/api/log" {
        let line = String::from_utf8_lossy(req.body());
        println!("{line}");
        // 화면 테스트(tests/ui.js)의 결과를 종료 코드로 알린다
        if line.starts_with("DONE") || line.starts_with("FAIL") {
            std::process::exit(i32::from(line.starts_with("FAIL")));
        }
    }
    let (status, kind, body): (u16, &str, Cow<'static, [u8]>) = if path == "/" {
        (200, "text/html; charset=utf-8", page().into_bytes().into())
    } else {
        let (status, v) = app.handle(method, path, req.body());
        (status, "application/json", v.to_string().into_bytes().into())
    };
    Response::builder()
        .status(status)
        .header("Content-Type", kind)
        .header("Content-Security-Policy", CSP)
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap()
}

fn build_window(target: &EventLoopWindowTarget<UserEvent>, app: &Arc<App>) -> (Window, WebView) {
    let window = WindowBuilder::new()
        .with_title("SlackDMCleaner")
        .with_window_icon(tao::window::Icon::from_rgba(icon_pixels(APP_COLOR), ICON_SIZE, ICON_SIZE).ok())
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 740.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(780.0, 520.0))
        .build(target)
        .expect("could not create the window");
    // Windows의 WebView2는 작업 폴더가 필요하다. 창은 한 번만 만들므로 앱이 끝날 때까지 둔다.
    let folder = cfg!(windows).then(|| app.store.dir().join("webview"));
    let context = Box::leak(Box::new(WebContext::new(folder)));
    let app = app.clone();
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_asynchronous_custom_protocol("app".into(), move |_, req, responder| {
            let app = app.clone();
            std::thread::spawn(move || responder.respond(respond(&app, req)));
        })
        // 이 창은 앱에 들어 있는 화면만 열고, 허용한 링크만 기본 브라우저로 보낸다
        .with_navigation_handler(|url| url.starts_with(platform::PAGE_ORIGIN))
        .with_new_window_req_handler(|url, _| {
            if url == SLACK_APPS {
                platform::open_url(SLACK_APPS);
            }
            NewWindowResponse::Deny
        })
        .with_incognito(true)
        .with_devtools(false)
        .with_url("app://localhost/");
    #[cfg(feature = "demo")]
    let builder = match std::env::var("DEMO_SCRIPT") {
        Ok(path) => {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(60));
                println!("FAIL: timed out");
                std::process::exit(2);
            });
            builder.with_initialization_script(std::fs::read_to_string(path).expect("DEMO_SCRIPT"))
        }
        Err(_) => builder,
    };
    let webview = builder.build(&window).expect("could not create the web view");
    (window, webview)
}

const ICON_SIZE: u32 = 36;
const APP_COLOR: [u8; 3] = [38, 150, 128];

/// 말풍선과 가로줄 두 개
fn icon_pixels([r, g, b]: [u8; 3]) -> Vec<u8> {
    const N: i32 = ICON_SIZE as i32;
    let bubble = |x: i32, y: i32| {
        let (dx, dy) = ((8 - x).max(x - 27).max(0), (10 - y).max(y - 21).max(0));
        dx * dx + dy * dy <= 25 || (y > 25 && y < 33 && x >= 9 && x < 9 + (33 - y))
    };
    let line = |x: i32, y: i32| (9..27).contains(&x) && ((11..14).contains(&y) || ((18..21).contains(&y) && x < 21));
    (0..N * N)
        .flat_map(|i| {
            let (x, y) = (i % N, i / N);
            [r, g, b, if bubble(x, y) && !line(x, y) { 255 } else { 0 }]
        })
        .collect()
}

fn tray_icon(color: [u8; 3]) -> tray_icon::Icon {
    tray_icon::Icon::from_rgba(icon_pixels(color), ICON_SIZE, ICON_SIZE).expect("icon")
}

/// macOS: 메뉴바 색에 맞춰 표시되는 템플릿 아이콘. 문제가 있으면 옆에 !를 붙인다.
#[cfg(target_os = "macos")]
fn with_tray_look(b: TrayIconBuilder) -> TrayIconBuilder {
    b.with_icon_templated(tray_icon([0, 0, 0]))
}

#[cfg(target_os = "macos")]
fn show_problem(tray: &TrayIcon, problem: bool) {
    tray.set_title(Some(if problem { "!" } else { "" }));
}

/// Windows: 왼쪽 클릭은 창, 오른쪽 클릭은 메뉴. 글자를 붙일 수 없어 문제가 있으면 빨간 아이콘으로 바꾼다.
#[cfg(windows)]
fn with_tray_look(b: TrayIconBuilder) -> TrayIconBuilder {
    b.with_icon(tray_icon(APP_COLOR)).with_menu_on_left_click(false)
}

#[cfg(windows)]
fn show_problem(tray: &TrayIcon, problem: bool) {
    let _ = tray.set_icon(Some(tray_icon(if problem { [214, 69, 59] } else { APP_COLOR })));
}

/// 앱 메뉴가 있어야 창에서 Cmd+C, Cmd+V 등이 동작한다.
#[cfg(target_os = "macos")]
fn set_app_menu() -> Result<(), tray_icon::menu::Error> {
    use tray_icon::menu::Submenu;
    let edit = Submenu::with_items("Edit", true, &[
        &PredefinedMenuItem::undo(None), &PredefinedMenuItem::redo(None), &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::cut(None), &PredefinedMenuItem::copy(None), &PredefinedMenuItem::paste(None),
        &PredefinedMenuItem::select_all(None),
    ])?;
    let file = Submenu::with_items("SlackDMCleaner", true, &[&PredefinedMenuItem::close_window(None)])?;
    let bar = Menu::with_items(&[&file, &edit])?;
    bar.init_for_nsapp();
    std::mem::forget(bar); // 앱이 끝날 때까지 유지
    Ok(())
}

struct Ui {
    tray: TrayIcon,
    status: MenuItem,
    open: MenuItem,
    off: MenuItem,
    quit: MenuItem,
    window: Option<(Window, WebView)>,
}

impl Ui {
    fn new(app: &App) -> Result<Ui, Box<dyn std::error::Error>> {
        #[cfg(target_os = "macos")]
        set_app_menu()?;
        let status = MenuItem::new("", false, None);
        let open = MenuItem::new("", true, None);
        let off = MenuItem::new("", false, None);
        let quit = MenuItem::new("", true, None);
        let menu = Menu::with_items(&[
            &status, &PredefinedMenuItem::separator(), &open, &off, &PredefinedMenuItem::separator(), &quit,
        ])?;
        let tray = with_tray_look(TrayIconBuilder::new())
            .with_menu(Box::new(menu))
            .with_tooltip("SlackDMCleaner")
            .build()?;
        let ui = Ui { tray, status, open, off, quit, window: None };
        ui.refresh(app);
        Ok(ui)
    }

    fn refresh(&self, app: &App) {
        let (text, on, problem) = app.status();
        self.status.set_text(&text);
        self.open.set_text(tr!("Open"));
        self.off.set_text(tr!("Turn off auto-delete"));
        self.quit.set_text(tr!("Quit"));
        self.off.set_enabled(on);
        show_problem(&self.tray, problem);
    }

    fn show(&mut self, target: &EventLoopWindowTarget<UserEvent>, app: &Arc<App>) {
        #[cfg(windows)]
        if self.window.is_none() && wry::webview_version().is_err() {
            let url = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
            platform::show_error(&tr!("This app needs the Microsoft Edge WebView2 Runtime. Install it from {url} and open the app again.", url));
            std::process::exit(1);
        }
        let (window, _) = self.window.get_or_insert_with(|| build_window(target, app));
        window.set_visible(true);
        window.set_minimized(false);
        window.set_focus();
    }
}

fn main() {
    let app = open_app();
    lang::select(&app.store.load_lang());
    let show_request = app.store.dir().join("show-window");
    let Some(lock) = single_instance(&app) else {
        let _ = std::fs::write(&show_request, ""); // 이미 실행 중인 앱에 창을 보여 달라고 알린다
        return;
    };
    let _ = std::fs::remove_file(&show_request);
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut event_loop: EventLoop<UserEvent> = EventLoopBuilder::with_user_event().build();
    #[cfg(target_os = "macos")]
    event_loop.set_activation_policy(ActivationPolicy::Accessory); // Dock에 표시하지 않음
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    })));

    #[cfg(windows)]
    {
        use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
        let proxy = std::sync::Mutex::new(event_loop.create_proxy());
        TrayIconEvent::set_event_handler(Some(move |e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                let _ = proxy.lock().unwrap().send_event(UserEvent::Show);
            }
        }));
    }

    let (proxy, scheduler) = (event_loop.create_proxy(), app.clone());
    std::thread::spawn(move || {
        let mut shown = None;
        for i in 0u64.. {
            if i.is_multiple_of(5) && let Err(e) = scheduler.tick() {
                eprintln!("auto-delete: {e}");
            }
            if std::fs::remove_file(&show_request).is_ok() {
                let _ = proxy.send_event(UserEvent::Show);
            }
            let status = scheduler.status();
            if shown.as_ref() != Some(&status) {
                shown = Some(status);
                if proxy.send_event(UserEvent::Status).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });

    let mut ui: Option<Ui> = None;
    event_loop.run(move |event, target, flow| {
        let _ = &lock;
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(tao::event::StartCause::Init) => {
                let mut u = Ui::new(&app).expect("could not create the tray icon");
                // 자동 삭제가 켜져 있으면 조용히 시작하고, 아니면 바로 창을 연다
                if !app.has_token() || !app.status().1 {
                    u.show(target, &app);
                }
                ui = Some(u);
            }
            Event::Reopen { .. } => {
                if let Some(u) = &mut ui {
                    u.show(target, &app);
                }
            }
            Event::UserEvent(e) => {
                let Some(u) = &mut ui else { return };
                match e {
                    UserEvent::Status => {}
                    UserEvent::Show => u.show(target, &app),
                    UserEvent::Menu(e) if *e.id() == *u.open.id() => u.show(target, &app),
                    UserEvent::Menu(e) if *e.id() == *u.off.id() => {
                        if let Err(e) = app.schedule_off() {
                            eprintln!("{e}");
                        }
                    }
                    UserEvent::Menu(e) if *e.id() == *u.quit.id() => {
                        app.shutdown();
                        *flow = ControlFlow::Exit;
                        return;
                    }
                    UserEvent::Menu(_) => {}
                }
                u.refresh(&app);
            }
            // 창을 닫아도 숨기기만 하고 계속 실행
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                if let Some((w, _)) = ui.as_ref().and_then(|u| u.window.as_ref()) {
                    w.set_visible(false);
                }
            }
            Event::LoopDestroyed => app.shutdown(),
            _ => {}
        }
    });
}
