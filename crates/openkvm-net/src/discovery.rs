use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

pub const MDNS_SERVICE_TYPE: &str = "_openkvm._udp.local.";

/// Discovered OpenKVM server on the local network.
#[derive(Debug, Clone)]
pub struct DiscoveredHost {
    pub name: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub fingerprint: Option<String>,
}

/// Advertises an OpenKVM host over mDNS so clients can find it without typing IP addresses.
pub struct MdnsAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

fn sanitize_host_label(instance_name: &str) -> String {
    let mut out = String::with_capacity(instance_name.len());
    let mut prev_hyphen = false;
    for ch in instance_name.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_hyphen = false;
        } else if !prev_hyphen && !out.is_empty() {
            out.push('-');
            prev_hyphen = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "openkvm-host".to_owned()
    } else {
        trimmed
            .chars()
            .take(63)
            .collect::<String>()
            .trim_end_matches('-')
            .to_owned()
    }
}

fn sort_addresses_ipv4_first(addrs: &mut [IpAddr]) {
    addrs.sort_by_key(|a| (a.is_ipv6(), a.to_string()));
}

impl MdnsAdvertiser {
    pub fn register(instance_name: &str, port: u16, fingerprint: &str) -> Result<Self> {
        let daemon = ServiceDaemon::new().context("failed to start mDNS daemon")?;
        let host_label = format!("{}.local.", sanitize_host_label(instance_name));
        let mut props = HashMap::new();
        props.insert("fp".to_owned(), fingerprint.to_owned());
        props.insert("v".to_owned(), "1".to_owned());

        let service = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            instance_name,
            &host_label,
            (),
            port,
            props,
        )
        .context("failed to construct mDNS ServiceInfo")?
        .enable_addr_auto();

        let fullname = service.get_fullname().to_owned();
        daemon
            .register(service)
            .context("failed to register mDNS service")?;
        Ok(Self { daemon, fullname })
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        if let Ok(rx) = self.daemon.unregister(&self.fullname) {
            let _ = rx.recv_timeout(Duration::from_millis(200));
        }
        if let Ok(rx) = self.daemon.shutdown() {
            let _ = rx.recv_timeout(Duration::from_millis(200));
        }
    }
}

/// Browses the LAN for OpenKVM hosts advertising `_openkvm._udp.local.`.
pub struct MdnsBrowser;

impl MdnsBrowser {
    pub fn scan(timeout: Duration) -> Result<Vec<DiscoveredHost>> {
        let daemon = ServiceDaemon::new().context("failed to start mDNS browser")?;
        let receiver = daemon
            .browse(MDNS_SERVICE_TYPE)
            .context("failed to browse mDNS service")?;

        let deadline = Instant::now() + timeout;
        let mut hosts: HashMap<String, DiscoveredHost> = HashMap::new();

        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining.min(Duration::from_millis(200))) {
                Ok(ServiceEvent::ServiceResolved(info)) => {
                    let fp = info.get_property_val_str("fp").map(|s| s.to_owned());
                    let mut addresses: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                    sort_addresses_ipv4_first(&mut addresses);
                    let entry = DiscoveredHost {
                        name: info.get_fullname().to_owned(),
                        addresses,
                        port: info.get_port(),
                        fingerprint: fp,
                    };
                    hosts.insert(entry.name.clone(), entry);
                }
                Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                    hosts.remove(&fullname);
                }
                Ok(_) => {}
                Err(_) if receiver.is_disconnected() => break,
                Err(_) => {}
            }
        }

        if let Ok(rx) = daemon.shutdown() {
            let _ = rx.recv_timeout(Duration::from_millis(200));
        }
        Ok(hosts.into_values().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_host_label_produces_valid_dns_label() {
        assert_eq!(sanitize_host_label("openkvm-host"), "openkvm-host");
        assert_eq!(sanitize_host_label("My MacBook.local"), "my-macbook-local");
        assert_eq!(sanitize_host_label("   !!!  "), "openkvm-host");
        assert_eq!(sanitize_host_label("A__B--C."), "a-b-c");
        let long = "a".repeat(80);
        assert_eq!(sanitize_host_label(&long).len(), 63);
    }

    #[test]
    fn sort_addresses_prefers_ipv4() {
        let mut addrs: Vec<IpAddr> = vec![
            "fe80::1".parse().unwrap(),
            "192.168.1.20".parse().unwrap(),
            "10.0.0.5".parse().unwrap(),
        ];
        sort_addresses_ipv4_first(&mut addrs);
        assert!(addrs[0].is_ipv4());
        assert!(addrs[1].is_ipv4());
        assert!(addrs[2].is_ipv6());
    }
}
