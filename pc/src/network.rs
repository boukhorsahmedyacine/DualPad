use local_ip_address::list_afinet_netifas;
use qrcode::render::svg;
use qrcode::QrCode;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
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
    "br-",
    "veth",
];

fn is_rfc1918_172(v4: Ipv4Addr) -> bool {
    let octets = v4.octets();
    octets[0] == 172 && (16..=31).contains(&octets[1])
}

pub fn score_interface(name: &str, v4: Ipv4Addr) -> i32 {
    let lower = name.to_lowercase();
    let mut score = 50;

    if v4.is_link_local() || v4.is_loopback() || v4.is_unspecified() {
        return -100;
    }

    let octets = v4.octets();
    if octets[0] == 192 && octets[1] == 168 {
        score += 40;
    } else if octets[0] == 10 {
        score += 25;
    } else if is_rfc1918_172(v4) {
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
                if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                    continue;
                }
                let addr = v4.to_string();
                let score = score_interface(&name, v4);
                list.push(NetInterface {
                    name,
                    address: addr,
                    score,
                });
            }
        }
    }
    list.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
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
    if text.is_empty() || text.len() > 1024 {
        return Err("QR content length out of range".to_string());
    }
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

pub fn file_sha256_hex(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("Failed to open file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read file: {e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_wifi_rfc1918_over_virtual_adapters() {
        let wifi = score_interface("Wi-Fi", Ipv4Addr::new(192, 168, 1, 20));
        let eth = score_interface("Ethernet", Ipv4Addr::new(10, 0, 0, 5));
        let wsl = score_interface("vEthernet (WSL)", Ipv4Addr::new(172, 24, 16, 1));
        let docker = score_interface("docker0", Ipv4Addr::new(172, 17, 0, 1));
        let tailscale = score_interface("Tailscale", Ipv4Addr::new(100, 64, 0, 1));
        let loopback = score_interface("lo", Ipv4Addr::new(127, 0, 0, 1));

        assert!(wifi > eth);
        assert!(eth > tailscale);
        assert!(tailscale > wsl);
        assert!(wsl < 50);
        assert!(docker < 50);
        assert_eq!(loopback, -100);
    }

    #[test]
    fn rfc1918_172_range_is_exact() {
        assert!(is_rfc1918_172(Ipv4Addr::new(172, 16, 0, 1)));
        assert!(is_rfc1918_172(Ipv4Addr::new(172, 31, 255, 254)));
        assert!(!is_rfc1918_172(Ipv4Addr::new(172, 15, 0, 1)));
        assert!(!is_rfc1918_172(Ipv4Addr::new(172, 32, 0, 1)));
    }

    #[test]
    fn qr_svg_validates_length_and_renders() {
        let svg = render_qr_svg("dualpad://192.168.1.5:3460?v=2", 220).unwrap();
        assert!(svg.contains("<svg"));
        assert!(render_qr_svg("", 220).is_err());
    }
}
