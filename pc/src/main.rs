use dualpad_pc::config::{legacy_settings_path, resolve_config_dir};
use dualpad_pc::http::{build_admin_router, build_apk_router};
#[cfg(not(windows))]
use dualpad_pc::keyboard::NoopKeyboardBackend;
#[cfg(windows)]
use dualpad_pc::keyboard::WinKeyboardBackend;
use dualpad_pc::session::AppState;
use dualpad_pc::vigem::create_default_output;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};

fn resolve_apk_path() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(env_path) = std::env::var("DUALPAD_APK_PATH") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("DualPad.apk"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("DualPad.apk"));
                candidates.push(parent.join("android").join("DualPad.apk"));
            }
        }
    }
    candidates.push(PathBuf::from("DualPad.apk"));
    candidates.push(PathBuf::from("../DualPad.apk"));
    candidates.push(PathBuf::from("android/DualPad.apk"));
    candidates.push(PathBuf::from("dist/DualPad-v1.1.0/android/DualPad.apk"));

    candidates.into_iter().find(|p| {
        p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("apk"))
                .unwrap_or(false)
    })
}

fn launch_desktop_window(port: u16) {
    let url = format!("http://127.0.0.1:{port}");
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
                    .arg("--window-size=1220,860")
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

#[tokio::main]
async fn main() {
    let http_port = parse_port_env("HTTP_PORT", 3459);
    let udp_port = parse_port_env("UDP_PORT", 3460);
    let apk_port = parse_port_env("APK_PORT", 3461);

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
            eprintln!(
                "ERROR: Failed to bind DualPad admin dashboard port 127.0.0.1:{http_port}: {e}"
            );
            eprintln!("       Is another instance already running? You can also set HTTP_PORT.");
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

    // Spawn authenticated UDP receiver loop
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

    // Spawn watchdog (50 ms tick; rolls Hz every 1 s; checks 300 ms input freshness & 10 s session expiry)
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
        "\n  DualPad PC v{} (2-Player Authenticated Wi-Fi Gamepad Hub)\n",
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

    if std::env::var("NO_WINDOW").unwrap_or_default() != "1" {
        launch_desktop_window(actual_http_port);
    }

    let admin_app = build_admin_router(state.clone());
    let shutdown_state = state.clone();
    let serve_res = axum::serve(admin_listener, admin_app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            eprintln!("\n  Shutting down DualPad PC gracefully...");
            shutdown_state.shutdown().await;
        })
        .await;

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
