//! Detección de la IP LAN del PC.

use std::net::{Ipv4Addr, ToSocketAddrs, UdpSocket};

fn is_private(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || o[0] == 127
}

pub fn get_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let std::net::IpAddr::V4(ip) = addr.ip() {
                    if is_private(ip) {
                        return ip.to_string();
                    }
                }
            }
        }
    }

    if let Ok(host) = std::env::var("COMPUTERNAME")
        .or_else(|_| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()))
    {
        if let Ok(addrs) = (host.as_str(), 0u16).to_socket_addrs() {
            for addr in addrs {
                if let std::net::IpAddr::V4(ip) = addr.ip() {
                    if is_private(ip) {
                        return ip.to_string();
                    }
                }
            }
        }
    }

    "127.0.0.1".to_string()
}

pub fn list_private_ips() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(host) = std::env::var("COMPUTERNAME")
        .or_else(|_| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()))
    {
        if let Ok(addrs) = (host.as_str(), 0u16).to_socket_addrs() {
            for addr in addrs {
                if let std::net::IpAddr::V4(ip) = addr.ip() {
                    if is_private(ip) {
                        let text = ip.to_string();
                        if !out.contains(&text) {
                            out.push(text);
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges() {
        assert!(is_private(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(is_private(Ipv4Addr::new(172, 16, 5, 4)));
        assert!(is_private(Ipv4Addr::new(172, 31, 5, 4)));
        assert!(!is_private(Ipv4Addr::new(172, 32, 5, 4)));
        assert!(is_private(Ipv4Addr::new(192, 168, 1, 2)));
        assert!(!is_private(Ipv4Addr::new(8, 8, 8, 8)));
    }
}
