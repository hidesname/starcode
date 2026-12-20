#![cfg_attr(windows, windows_subsystem = "windows")]

use star_server::{ServerOptions, resolve_data_dir, start_server};
use std::time::Duration;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Icon, ResizeDirection, Theme, WindowBuilder},
};
use tracing::info;
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebViewBuilder};

const ICON_RGBA: &[u8] = include_bytes!("../assets/icon-64.rgba");

#[derive(Debug)]
enum UserEvent {
    ShowWindow,
    SetTitle(String),
    ToggleDevtools,
    Minimize,
    ToggleMaximize,
    Close,
    DragWindow,
    ResizeWindow(ResizeDirection),
    SetBackdrop(String),
    PickFolder {
        id: String,
        initial_path: Option<String>,
    },
    SmokeDone,
}

fn load_window_icon() -> Option<Icon> {
    Icon::from_rgba(ICON_RGBA.to_vec(), 64, 64).ok()
}

#[cfg(windows)]
mod win_chrome {
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{
            DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
            DWMWA_BORDER_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
            DwmSetWindowAttribute,
        },
        UI::Controls::MARGINS,
        UI::WindowsAndMessaging::{IsZoomed, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, ShowWindow},
    };

    fn hwnd_of(window: &Window) -> HWND {
        HWND(window.hwnd() as *mut core::ffi::c_void)
    }

    pub fn set_backdrop(window: &Window, mode: &str) {
        let hwnd = hwnd_of(window);
        let backdrop: DWM_SYSTEMBACKDROP_TYPE = match mode {
            "mica" => DWMSBT_MAINWINDOW,
            "solid" => DWMSBT_NONE,
            _ => DWMSBT_TRANSIENTWINDOW, // Native Windows 11 Acrylic blur
        };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&backdrop) as u32,
            );
        }
    }

    pub fn apply_frameless_chrome(window: &Window) {
        let hwnd = hwnd_of(window);
        let dark: i32 = 1;
        let corner_pref = DWMWCP_ROUND;
        let border_color: u32 = 0x001c_1c1c;
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };

        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&corner_pref) as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border_color as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        set_backdrop(window, "acrylic");
    }

    pub fn raw_hwnd(window: &Window) -> Option<isize> {
        Some(window.hwnd())
    }

    /// Use native Win32 `IsZoomed` so maximized state always stays in sync with Aero Snap & dragging.
    pub fn is_maximized(window: &Window) -> bool {
        unsafe { IsZoomed(hwnd_of(window)).as_bool() }
    }

    /// Direct Win32 `ShowWindow(SW_MINIMIZE)` bypasses tao's `apply_diff` bug that immediately
    /// follows `SW_MINIMIZE` with `SW_SHOW`.
    pub fn minimize(window: &Window) {
        unsafe {
            let _ = ShowWindow(hwnd_of(window), SW_MINIMIZE);
        }
    }

    /// Direct Win32 maximize/restore avoids `SetWindowLongW` style flicker on frameless windows.
    pub fn toggle_maximize(window: &Window) -> bool {
        let hwnd = hwnd_of(window);
        let currently_max = unsafe { IsZoomed(hwnd).as_bool() };
        let next = !currently_max;
        unsafe {
            let _ = ShowWindow(hwnd, if next { SW_MAXIMIZE } else { SW_RESTORE });
        }
        next
    }
}

#[cfg(not(windows))]
mod win_chrome {
    use tao::window::Window;
    pub fn apply_frameless_chrome(_window: &Window) {}
    pub fn set_backdrop(_window: &Window, _mode: &str) {}
    pub fn raw_hwnd(_window: &Window) -> Option<isize> {
        None
    }
    pub fn is_maximized(window: &Window) -> bool {
        window.is_maximized()
    }
    pub fn minimize(window: &Window) {
        window.set_minimized(true);
    }
    pub fn toggle_maximize(window: &Window) -> bool {
        let next = !window.is_maximized();
        window.set_maximized(next);
        next
    }
}

fn parse_resize_dir(s: &str) -> Option<ResizeDirection> {
    match s {
        "n" => Some(ResizeDirection::North),
        "s" => Some(ResizeDirection::South),
        "e" => Some(ResizeDirection::East),
        "w" => Some(ResizeDirection::West),
        "ne" => Some(ResizeDirection::NorthEast),
        "nw" => Some(ResizeDirection::NorthWest),
        "se" => Some(ResizeDirection::SouthEast),
        "sw" => Some(ResizeDirection::SouthWest),
        _ => None,
    }
}

fn open_external_url(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};
        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn parse_wait_pid_arg() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--wait-pid" {
            return args.next().and_then(|v| v.parse::<u32>().ok());
        }
        if let Some(rest) = arg.strip_prefix("--wait-pid=") {
            return rest.parse::<u32>().ok();
        }
    }
    None
}

/// When relaunched by an in-app self-update (`--wait-pid <old_pid>`), wait for the previous
/// Star Code instance to exit before binding port 7410, opening WebView2, or sweeping `.old` files.
fn wait_for_parent_exit_if_requested() {
    let Some(pid) = parse_wait_pid_arg() else {
        return;
    };
    if pid == 0 || pid == std::process::id() {
        return;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let _ = WaitForSingleObject(handle, 15_000);
                let _ = CloseHandle(handle);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        std::thread::sleep(Duration::from_millis(800));
    }
}

fn main() -> anyhow::Result<()> {
    wait_for_parent_exit_if_requested();

    let smoke_test = std::env::args().any(|a| a == "--smoke-test")
        || std::env::var("STAR_CODE_SMOKE_TEST").is_ok();

    let data_dir = resolve_data_dir();
    let _ = std::fs::create_dir_all(&data_dir);

    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("desktop.log"))
        .ok();
    if let Some(file) = log_file {
        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "star_server=info,star_desktop=info".into()),
            )
            .try_init();
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let server = runtime.block_on(async {
        start_server(ServerOptions {
            port: if smoke_test { Some(0) } else { None },
            fallback_ephemeral: true,
            watch_web: !smoke_test,
            ..Default::default()
        })
        .await
    })?;

    let app_url = server.url.clone();
    info!("Star Code desktop attached to embedded daemon at {app_url}");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let icon = load_window_icon();
    let mut builder = WindowBuilder::new()
        .with_title("Star Code")
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size(LogicalSize::new(1380.0, 860.0))
        .with_min_inner_size(LogicalSize::new(860.0, 580.0))
        .with_theme(Some(Theme::Dark))
        .with_visible(false);

    if let Some(ic) = icon.clone() {
        builder = builder.with_window_icon(Some(ic));
    }

    #[cfg(windows)]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        builder = builder
            .with_undecorated_shadow(true)
            .with_no_redirection_bitmap(true);
        if let Some(ic) = icon {
            builder = builder.with_taskbar_icon(Some(ic));
        }
    }

    let window = builder.build(&event_loop)?;
    win_chrome::apply_frameless_chrome(&window);

    let webview_dir = data_dir.join("webview2");
    let _ = std::fs::create_dir_all(&webview_dir);
    let mut web_context = WebContext::new(Some(webview_dir));

    let load_proxy = proxy.clone();
    let title_proxy = proxy.clone();
    let ipc_proxy = proxy.clone();
    let allowed_origin = app_url.clone();

    let webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&app_url)
        .with_transparent(true)
        .with_devtools(true)
        .with_clipboard(true)
        .with_initialization_script(
            r#"
            (function () {
              window.__STAR_DESKTOP__ = true;
              const post = (msg) => {
                if (window.ipc && typeof window.ipc.postMessage === 'function') {
                  window.ipc.postMessage(msg);
                } else if (window.chrome && window.chrome.webview) {
                  window.chrome.webview.postMessage(msg);
                }
              };
              const pendingPicks = new Map();
              let pickSeq = 1;
              window.__starResolvePick = (id, payload) => {
                const entry = pendingPicks.get(id);
                if (!entry) return;
                pendingPicks.delete(id);
                if (payload && payload.error) entry.reject(new Error(payload.error));
                else entry.resolve(payload && payload.path ? payload.path : null);
              };
              window.__starDesktop = {
                minimize: () => post('minimize'),
                toggleMaximize: () => post('maximize'),
                close: () => post('close'),
                drag: () => post('drag'),
                resize: (dir) => post('resize:' + dir),
                devtools: () => post('devtools'),
                setBackdrop: (mode) => post('backdrop:' + (mode || 'acrylic')),
                pickFolder: (initialPath) => new Promise((resolve, reject) => {
                  const id = String(pickSeq++);
                  pendingPicks.set(id, { resolve, reject });
                  post('pick-folder:' + JSON.stringify({ id, initialPath: initialPath || '' }));
                }),
              };
              const mark = () => document.documentElement && document.documentElement.classList.add('is-desktop');
              mark();
              document.addEventListener('DOMContentLoaded', mark);
              window.addEventListener('keydown', (e) => {
                if (e.key === 'F12' || ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'i')) {
                  e.preventDefault();
                  post('devtools');
                }
              });
            })();
            "#,
        )
        .with_ipc_handler(move |req| {
            let msg = req.body().as_str();
            match msg {
                "devtools" => {
                    let _ = ipc_proxy.send_event(UserEvent::ToggleDevtools);
                }
                "minimize" => {
                    let _ = ipc_proxy.send_event(UserEvent::Minimize);
                }
                "maximize" => {
                    let _ = ipc_proxy.send_event(UserEvent::ToggleMaximize);
                }
                "close" => {
                    let _ = ipc_proxy.send_event(UserEvent::Close);
                }
                "drag" => {
                    let _ = ipc_proxy.send_event(UserEvent::DragWindow);
                }
                _ => {
                    if let Some(dir) = msg.strip_prefix("resize:").and_then(parse_resize_dir) {
                        let _ = ipc_proxy.send_event(UserEvent::ResizeWindow(dir));
                    } else if let Some(mode) = msg.strip_prefix("backdrop:") {
                        let _ = ipc_proxy.send_event(UserEvent::SetBackdrop(mode.to_string()));
                    } else if let Some(json_str) = msg.strip_prefix("pick-folder:") {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(json_str) {
                            if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
                                let initial_path = v
                                    .get("initialPath")
                                    .and_then(|x| x.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                let _ = ipc_proxy.send_event(UserEvent::PickFolder {
                                    id: id.to_string(),
                                    initial_path,
                                });
                            }
                        }
                    }
                }
            }
        })
        .with_document_title_changed_handler(move |title| {
            let clean = if title.trim().is_empty() {
                "Star Code".to_string()
            } else {
                title
            };
            let _ = title_proxy.send_event(UserEvent::SetTitle(clean));
        })
        .with_on_page_load_handler(move |ev, _url| {
            if matches!(ev, PageLoadEvent::Finished) {
                if smoke_test {
                    let _ = load_proxy.send_event(UserEvent::SmokeDone);
                } else {
                    let _ = load_proxy.send_event(UserEvent::ShowWindow);
                }
            }
        })
        .with_new_window_req_handler(move |url, _features| {
            if !url.starts_with(&allowed_origin) {
                open_external_url(&url);
            }
            NewWindowResponse::Deny
        })
        .build(&window)?;

    if !smoke_test {
        let reveal_proxy = proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(450));
            let _ = reveal_proxy.send_event(UserEvent::ShowWindow);
        });
    } else {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(12));
            std::process::exit(2);
        });
    }

    let mut shown = false;
    let mut last_maximized = false;
    let mut server_opt = Some(server);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::UserEvent(UserEvent::ShowWindow) => {
                if !shown {
                    shown = true;
                    window.set_visible(true);
                    window.set_focus();
                }
                let now_max = win_chrome::is_maximized(&window);
                last_maximized = now_max;
                let _ = webview.evaluate_script(&format!(
                    "window.__starSyncMaximized && window.__starSyncMaximized({});",
                    if now_max { "true" } else { "false" }
                ));
            }
            Event::UserEvent(UserEvent::SetTitle(title)) => {
                window.set_title(&title);
            }
            Event::UserEvent(UserEvent::ToggleDevtools) => {
                if webview.is_devtools_open() {
                    webview.close_devtools();
                } else {
                    webview.open_devtools();
                }
            }
            Event::UserEvent(UserEvent::Minimize) => {
                win_chrome::minimize(&window);
            }
            Event::UserEvent(UserEvent::ToggleMaximize) => {
                let next = win_chrome::toggle_maximize(&window);
                last_maximized = next;
                let _ = webview.evaluate_script(&format!(
                    "window.__starSyncMaximized && window.__starSyncMaximized({});",
                    if next { "true" } else { "false" }
                ));
            }
            Event::UserEvent(UserEvent::DragWindow) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::ResizeWindow(dir)) => {
                if !win_chrome::is_maximized(&window) {
                    let _ = window.drag_resize_window(dir);
                }
            }
            Event::UserEvent(UserEvent::SetBackdrop(mode)) => {
                win_chrome::set_backdrop(&window, &mode);
            }
            Event::UserEvent(UserEvent::PickFolder { id, initial_path }) => {
                let owner = win_chrome::raw_hwnd(&window);
                let initial_ref = initial_path.as_deref().map(std::path::Path::new);
                let payload = match star_workspace::pick_folder_with_owner(initial_ref, owner) {
                    Ok(Some(path)) => {
                        serde_json::json!({ "path": path.to_string_lossy().to_string() })
                    }
                    Ok(None) => serde_json::json!({ "path": null }),
                    Err(err) => serde_json::json!({ "error": err.to_string() }),
                };
                if let (Ok(id_js), Ok(payload_js)) = (
                    serde_json::to_string(&id),
                    serde_json::to_string(&payload),
                ) {
                    let _ = webview.evaluate_script(&format!(
                        "window.__starResolvePick && window.__starResolvePick({id_js}, {payload_js});"
                    ));
                }
            }
            Event::UserEvent(UserEvent::Close) => {
                if let Some(s) = server_opt.take() {
                    s.shutdown();
                }
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::SmokeDone) => {
                info!("Star Code desktop smoke test loaded WebView2 cleanly");
                if let Some(s) = server_opt.take() {
                    s.shutdown();
                }
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                let now_max = win_chrome::is_maximized(&window);
                if now_max != last_maximized {
                    last_maximized = now_max;
                    let _ = webview.evaluate_script(&format!(
                        "window.__starSyncMaximized && window.__starSyncMaximized({});",
                        if now_max { "true" } else { "false" }
                    ));
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(s) = server_opt.take() {
                    s.shutdown();
                }
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                if let Some(s) = server_opt.take() {
                    s.shutdown();
                }
                let _ = &runtime;
                let _ = &webview;
            }
            _ => {}
        }
    });
}
