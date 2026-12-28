#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use dualpad_pc::config::{legacy_settings_path, resolve_apk_path, resolve_config_dir};
use dualpad_pc::desktop::{probe_existing_dualpad, SingleInstanceGuard};
use dualpad_pc::http::{build_admin_router, build_apk_router};
#[cfg(not(windows))]
use dualpad_pc::keyboard::NoopKeyboardBackend;
#[cfg(windows)]
use dualpad_pc::keyboard::WinKeyboardBackend;
use dualpad_pc::session::AppState;
use dualpad_pc::vigem::create_default_output;
use std::net::SocketAddr;
#[cfg(windows)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};

fn launch_desktop_window(port: u16, tab: Option<&str>) {
    let url = match tab {
        Some(t) if !t.is_empty() => format!("http://127.0.0.1:{port}/#{t}"),
        _ => format!("http://127.0.0.1:{port}"),
    };
    #[cfg(windows)]
    {
        let local_app =
            std::env::var("LOCALAPPDATA").unwrap_or_else(|_| "C:\\Users\\Public".to_string());
        let profile_dir = PathBuf::from(local_app).join("DualPadDesktop");

        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for exe in candidates {
            if PathBuf::from(exe).exists()
                && std::process::Command::new(exe)
                    .arg(format!("--app={url}"))
                    .arg(format!("--user-data-dir={}", profile_dir.display()))
                    .arg("--window-size=1320,880")
                    .arg("--new-window")
                    .spawn()
                    .is_ok()
            {
                return;
            }
        }
        if std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn()
            .is_err()
        {
            eprintln!("  Could not open browser automatically. Visit {url}");
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("  Open the local dashboard in your browser: {url}");
    }
}

fn parse_port_env(name: &str, default: u16) -> u16 {
    std::env::var(name)
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .unwrap_or(default)
}

#[cfg(windows)]
fn maybe_attach_console() {
    use windows::Win32::System::Console::{AllocConsole, AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: Standard Win32 console allocation when user passes --console or DUALPAD_CONSOLE=1.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            let _ = AllocConsole();
        }
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let want_console = args.iter().any(|a| a == "--console")
        || std::env::var("DUALPAD_CONSOLE").unwrap_or_default() == "1";
    let start_minimized_arg = args.iter().any(|a| a == "--minimized");
    let no_window = std::env::var("NO_WINDOW").unwrap_or_default() == "1";

    #[cfg(windows)]
    if want_console {
        maybe_attach_console();
    }
    #[cfg(not(windows))]
    let _ = want_console;

    let http_port = parse_port_env("HTTP_PORT", 3459);
    let udp_port = parse_port_env("UDP_PORT", 3460);
    let apk_port = parse_port_env("APK_PORT", 3461);

    // Single-instance check scoped to the configured HTTP port so isolated test instances can coexist.
    let _instance_guard = SingleInstanceGuard::acquire(&format!("port-{http_port}"));
    if !no_window && probe_existing_dualpad(http_port) {
        launch_desktop_window(http_port, None);
        return;
    }

    let udp_addr = SocketAddr::from(([0, 0, 0, 0], udp_port));
    let udp_socket = match UdpSocket::bind(udp_addr).await {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("ERROR: Failed to bind DualPad UDP port {udp_port}: {e}");
            eprintln!(
                "       Is another instance of DualPad already running? You can also set UDP_PORT."
            );
            std::process::exit(1);
        }
    };
    let actual_udp_port = udp_socket
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(udp_port);

    // Administrative dashboard MUST bind to loopback only.
    let admin_addr = SocketAddr::from(([127, 0, 0, 1], http_port));
    let admin_listener = match TcpListener::bind(admin_addr).await {
        Ok(l) => l,
        Err(e) => {
            if !no_window && probe_existing_dualpad(http_port) {
                launch_desktop_window(http_port, None);
                return;
            }
            eprintln!(
                "ERROR: Failed to bind DualPad admin dashboard port 127.0.0.1:{http_port}: {e}"
            );
            eprintln!("       Is another application using this port? Set HTTP_PORT to change.");
            std::process::exit(1);
        }
    };
    let actual_http_port = admin_listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(http_port);

    // Isolated LAN APK distribution listener (serves ONLY DualPad.apk when enabled).
    let apk_addr = SocketAddr::from(([0, 0, 0, 0], apk_port));
    let apk_listener = match TcpListener::bind(apk_addr).await {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("WARNING: Could not bind LAN APK download port {apk_port}: {e}");
            eprintln!("         Wi-Fi APK install will be unavailable; set APK_PORT to change.");
            None
        }
    };
    let actual_apk_port = apk_listener
        .as_ref()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
        .unwrap_or(apk_port);

    let vigem = create_default_output();
    #[cfg(windows)]
    let kb_backend: Box<dyn dualpad_pc::keyboard::KeyboardBackend> =
        Box::new(WinKeyboardBackend::new());
    #[cfg(not(windows))]
    let kb_backend: Box<dyn dualpad_pc::keyboard::KeyboardBackend> = Box::new(NoopKeyboardBackend);

    let config_dir = resolve_config_dir();
    let legacy_path = legacy_settings_path();
    let apk_path = resolve_apk_path();

    let state = AppState::new(
        actual_http_port,
        actual_udp_port,
        actual_apk_port,
        config_dir.clone(),
        legacy_path,
        apk_path.clone(),
        vigem,
        kb_backend,
        udp_socket.clone(),
    );

    let (desktop_prefs, _) = state.desktop_settings();
    let start_minimized = start_minimized_arg || desktop_prefs.start_minimized;

    let udp_state = state.clone();
    let udp_task = tokio::spawn(async move {
        let mut buf = [0u8; 256];
        loop {
            match udp_socket.recv_from(&mut buf).await {
                Ok((len, from)) => {
                    udp_state.handle_udp_packet(&buf[..len], from).await;
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
    });

    // Watchdog: 50 ms tick; rolls Hz every 1 s; checks 300 ms input freshness & 10 s session expiry
    let tick_state = state.clone();
    let tick_task = tokio::spawn(async move {
        let mut fast_tick = tokio::time::interval(Duration::from_millis(50));
        let mut counter = 0u32;
        loop {
            fast_tick.tick().await;
            counter = counter.wrapping_add(1);
            tick_state
                .tick_watchdog(std::time::Instant::now(), counter.is_multiple_of(20))
                .await;
        }
    });

    let apk_task = apk_listener.map(|listener| {
        let app = build_apk_router(state.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        })
    });

    let ip = state.active_ip();
    println!(
        "\n  DualPad PC v{} (4-Player Authenticated Wi-Fi Gamepad Hub)\n",
        env!("CARGO_PKG_VERSION")
    );
    println!("  Dashboard (Local):  http://127.0.0.1:{actual_http_port}");
    println!("  UDP Protocol v1.1:  {ip}:{actual_udp_port} (0.0.0.0:{actual_udp_port})");
    println!(
        "  APK Server (LAN):   {} ({})",
        if apk_task.is_some() {
            format!("port {actual_apk_port}, disabled until enabled in dashboard")
        } else {
            "unavailable".to_string()
        },
        apk_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "DualPad.apk not found".to_string())
    );
    println!("  Settings Dir:       {}\n", config_dir.display());

    #[cfg(windows)]
    let mut tray_handle = if !no_window {
        let (tray_tx, mut tray_rx) =
            tokio::sync::mpsc::unbounded_channel::<dualpad_pc::desktop::TrayAction>();
        let tray_state = state.clone();
        tokio::spawn(async move {
            use dualpad_pc::desktop::TrayAction;
            while let Some(action) = tray_rx.recv().await {
                match action {
                    TrayAction::OpenDashboard => launch_desktop_window(actual_http_port, None),
                    TrayAction::OpenTab(tab) => launch_desktop_window(actual_http_port, Some(tab)),
                    TrayAction::ToggleStartup => {
                        let (prefs, st) = tray_state.desktop_settings();
                        let _ = tray_state.set_desktop_settings(
                            Some(!st.enabled),
                            Some(prefs.start_minimized),
                            None,
                        );
                    }
                    TrayAction::ToggleMinimized => {
                        let (prefs, _) = tray_state.desktop_settings();
                        let _ = tray_state.set_desktop_settings(
                            None,
                            Some(!prefs.start_minimized),
                            None,
                        );
                    }
                    TrayAction::DisconnectAll => {
                        tray_state.disconnect_all().await;
                    }
                    TrayAction::ExitApp => {
                        tray_state.request_shutdown();
                        break;
                    }
                }
            }
        });
        dualpad_pc::desktop::win_tray::spawn(tray_tx)
    } else {
        None
    };

    if !no_window && !start_minimized {
        launch_desktop_window(actual_http_port, None);
    }

    let admin_app = build_admin_router(state.clone());
    let shutdown_state = state.clone();
    let shutdown_notify = state.shutdown_notify.clone();
    let serve_res = axum::serve(admin_listener, admin_app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = shutdown_notify.notified() => {}
            }
            eprintln!("\n  Shutting down DualPad PC gracefully...");
            shutdown_state.shutdown().await;
        })
        .await;

    #[cfg(windows)]
    if let Some(ref mut th) = tray_handle {
        th.stop();
    }

    udp_task.abort();
    tick_task.abort();
    if let Some(t) = apk_task {
        t.abort();
    }
    state.shutdown().await;

    if let Err(e) = serve_res {
        eprintln!("ERROR: Admin server error: {e}");
        std::process::exit(1);
    }
}
