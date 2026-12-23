//! 메뉴바 앱의 창, 메뉴, 화면 연결.
mod app;
mod dm;
#[cfg(any(test, feature = "demo"))]
mod fake;
mod lang;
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
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use wry::http::Response;
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const PAGE: &str = include_str!("../ui.html");
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self' app:; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const SLACK_APPS: &str = "https://api.slack.com/apps";

enum UserEvent {
    Menu(MenuEvent),
    /// 메뉴에 보이는 상태가 달라졌을 수 있음
    Status,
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
        let home = std::env::home_dir().expect("home folder not found");
        let dir = home.join("Library/Application Support/slack-dm-cleaner");
        // chat.delete 한도: 분당 약 50회
        App::new("https://slack.com/api/", Duration::from_millis(1200), Keychain::Mac, Store { dir })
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
        println!("{}", String::from_utf8_lossy(req.body()));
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
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 740.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(780.0, 520.0))
        .build(target)
        .expect("could not create the window");
    let app = app.clone();
    let builder = WebViewBuilder::new()
        .with_asynchronous_custom_protocol("app".into(), move |_, req, responder| {
            let app = app.clone();
            std::thread::spawn(move || responder.respond(respond(&app, req)));
        })
        // 이 창은 앱에 들어 있는 화면만 열고, 허용한 링크만 기본 브라우저로 보낸다
        .with_navigation_handler(|url| url.starts_with("app://localhost/"))
        .with_new_window_req_handler(|url, _| {
            if url == SLACK_APPS {
                let _ = std::process::Command::new("/usr/bin/open").arg(SLACK_APPS).spawn();
            }
            NewWindowResponse::Deny
        })
        .with_incognito(true)
        .with_devtools(false)
        .with_url("app://localhost/");
    #[cfg(feature = "demo")]
    let builder = match std::env::var("DEMO_SCRIPT") {
        Ok(js) => builder.with_initialization_script(js),
        Err(_) => builder,
    };
    let webview = builder.build(&window).expect("could not create the web view");
    (window, webview)
}

/// 말풍선과 가로줄 두 개. 템플릿 아이콘이라 메뉴바 색에 맞춰 표시된다.
fn icon() -> Icon {
    const N: i32 = 36;
    let bubble = |x: i32, y: i32| {
        let (dx, dy) = ((8 - x).max(x - 27).max(0), (10 - y).max(y - 21).max(0));
        dx * dx + dy * dy <= 25 || (y > 25 && y < 33 && x >= 9 && x < 9 + (33 - y))
    };
    let line = |x: i32, y: i32| (9..27).contains(&x) && ((11..14).contains(&y) || ((18..21).contains(&y) && x < 21));
    let rgba = (0..N * N).flat_map(|i| {
        let (x, y) = (i % N, i / N);
        [0, 0, 0, if bubble(x, y) && !line(x, y) { 255 } else { 0 }]
    });
    Icon::from_rgba(rgba.collect(), N as u32, N as u32).expect("icon")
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
        // 앱 메뉴가 있어야 창에서 Cmd+C, Cmd+V 등이 동작한다
        let edit = Submenu::with_items("Edit", true, &[
            &PredefinedMenuItem::undo(None), &PredefinedMenuItem::redo(None), &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None), &PredefinedMenuItem::copy(None), &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ])?;
        let file = Submenu::with_items("SlackDMCleaner", true, &[&PredefinedMenuItem::close_window(None)])?;
        let bar = Menu::with_items(&[&file, &edit])?;
        bar.init_for_nsapp();
        std::mem::forget(bar); // 앱이 끝날 때까지 유지

        let status = MenuItem::new("", false, None);
        let open = MenuItem::new("", true, None);
        let off = MenuItem::new("", false, None);
        let quit = MenuItem::new("", true, None);
        let menu = Menu::with_items(&[
            &status, &PredefinedMenuItem::separator(), &open, &off, &PredefinedMenuItem::separator(), &quit,
        ])?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(icon())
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
        self.tray.set_title(Some(if problem { "!" } else { "" }));
    }

    fn show(&mut self, target: &EventLoopWindowTarget<UserEvent>, app: &Arc<App>) {
        let (window, _) = self.window.get_or_insert_with(|| build_window(target, app));
        window.set_visible(true);
        window.set_minimized(false);
        window.set_focus();
    }
}

fn main() {
    let app = open_app();
    lang::select(&app.store.load_lang());
    let Some(lock) = single_instance(&app) else {
        eprintln!("{}", tr!("Already running. Look for the speech bubble icon in the menu bar."));
        std::process::exit(1);
    };
    let mut event_loop: EventLoop<UserEvent> = EventLoopBuilder::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory); // Dock에 표시하지 않음
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    })));

    let (proxy, scheduler) = (event_loop.create_proxy(), app.clone());
    std::thread::spawn(move || {
        let mut shown = None;
        for i in 0u64.. {
            if i.is_multiple_of(5) && let Err(e) = scheduler.tick() {
                eprintln!("auto-delete: {e}");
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
                let mut u = Ui::new(&app).expect("could not create the menu bar icon");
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
            // 창을 닫아도 숨기기만 하고 메뉴바에서 계속 실행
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
