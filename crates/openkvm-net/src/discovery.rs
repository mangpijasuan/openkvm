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

impl MdnsAdvertiser {
    pub fn register(instance_name: &str, port: u16, fingerprint: &str) -> Result<Self> {
        let daemon = ServiceDaemon::new().context("failed to start mDNS daemon")?;
        let host_label = format!("{instance_name}.local.");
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
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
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
                    let fp = info
                        .get_property_val_str("fp")
                        .map(|s| s.to_owned());
                    let entry = DiscoveredHost {
                        name: info.get_fullname().to_owned(),
                        addresses: info.get_addresses().iter().copied().collect(),
                        port: info.get_port(),
                        fingerprint: fp,
                    };
                    hosts.insert(entry.name.clone(), entry);
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }

        let _ = daemon.shutdown();
        Ok(hosts.into_values().collect())
    }
}
