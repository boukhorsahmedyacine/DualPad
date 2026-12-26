use local_ip_address::list_afinet_netifas;
use qrcode::render::svg;
use qrcode::QrCode;
use serde::Serialize;
use std::net::IpAddr;

#[derive(Debug, Clone, Serialize)]
pub struct NetInterface {
    pub name: String,
    pub address: String,
    pub score: i32,
}

const VIRTUAL_KEYWORDS: &[&str] = &[
    "vethernet",
    "wsl",
    "hyper-v",
    "virtualbox",
    "vmware",
    "docker",
    "loopback",
    "bluetooth",
    "tailscale",
    "zerotier",
    "hamachi",
    "radmin",
    "npcap",
    "tap",
    "tun",
];

fn score_interface(name: &str, ip: &str) -> i32 {
    let lower = name.to_lowercase();
    let mut score = 50;

    if ip.starts_with("169.254.") || ip.starts_with("127.") {
        return -100;
    }
    if ip.starts_with("192.168.") {
        score += 40;
    } else if ip.starts_with("10.") {
        score += 25;
    } else if ip.starts_with("172.") {
        score += 20;
    }

    if lower.contains("wi-fi") || lower.contains("wifi") || lower.contains("wlan") {
        score += 35;
    } else if lower.contains("ethernet") || lower == "en0" || lower.starts_with("eth") {
        score += 25;
    }

    for kw in VIRTUAL_KEYWORDS {
        if lower.contains(kw) {
            if *kw == "tailscale" || *kw == "zerotier" {
                score -= 15;
            } else {
                score -= 60;
            }
        }
    }
    score
}

pub fn get_network_interfaces() -> Vec<NetInterface> {
    let mut list = Vec::new();
    if let Ok(ifaces) = list_afinet_netifas() {
        for (name, ip) in ifaces {
            if let IpAddr::V4(v4) = ip {
                if v4.is_loopback() || v4.is_link_local() {
                    continue;
                }
                let addr = v4.to_string();
                let score = score_interface(&name, &addr);
                list.push(NetInterface {
                    name,
                    address: addr,
                    score,
                });
            }
        }
    }
    list.sort_by(|a, b| b.score.cmp(&a.score));
    if list.is_empty() {
        list.push(NetInterface {
            name: "Localhost".to_string(),
            address: "127.0.0.1".to_string(),
            score: 0,
        });
    }
    list
}

pub fn render_qr_svg(text: &str, size: u32) -> Result<String, String> {
    let code = QrCode::new(text.as_bytes()).map_err(|e| e.to_string())?;
    let dim = size.clamp(128, 512);
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(dim, dim)
        .dark_color(svg::Color("#090d16"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}
