// SPDX-License-Identifier: AGPL-3.0-only
// Wired-only networking for the SG2002 / Buildroot image.
//
// The controller's stock network backend expects systemd-networkd and a
// wireless interface. This image uses BusyBox ifup/ifdown + udhcpc and has
// no WiFi, so this backend reconciles the persisted NetworkConfig with those
// tools and exposes the same ethernet_state property the settings page reads.

use std::net::Ipv4Addr;
use std::process::Command as StdCommand;
use std::sync::LazyLock;

use leafkvm_common::proto::{self, property::Prop};
use tokio::sync::watch;

use crate::properties::{Bus, PropertySource, Registry};

static ETHERNET_STATE: LazyLock<watch::Sender<Option<proto::NetworkState>>> =
    LazyLock::new(|| watch::channel(None).0);

pub fn init(registry: &mut Registry) {
    registry.register(Box::new(EthernetStateSource));
}

struct EthernetStateSource;
impl PropertySource for EthernetStateSource {
    fn number(&self) -> u32 {
        Prop::EthernetState(Default::default()).number()
    }
    fn current(&self) -> Option<Prop> {
        ETHERNET_STATE.borrow().clone().map(Prop::EthernetState)
    }
}

fn run(args: &[&str]) -> String {
    match StdCommand::new(args[0]).args(&args[1..]).output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(_) => String::new(),
    }
}

fn status(args: &[&str]) -> bool {
    StdCommand::new(args[0])
        .args(&args[1..])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn netmask(prefix: u32) -> String {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix.min(32))
    };
    Ipv4Addr::from(mask).to_string()
}

fn broadcast(addr: Ipv4Addr, prefix: u32) -> String {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix.min(32))
    };
    Ipv4Addr::from(u32::from(addr) | !mask).to_string()
}

fn dns_servers(text: &str) -> Vec<String> {
    let mut dns = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("nameserver") {
            let server = rest.split('#').next().unwrap_or("").trim();
            if !server.is_empty() && !dns.iter().any(|d| d == server) {
                dns.push(server.to_string());
            }
        }
    }
    dns
}

fn read_state() -> proto::NetworkState {
    let v4 = run(&["ip", "-4", "addr", "show", "dev", "eth0"]);
    let v6 = run(&["ip", "-6", "addr", "show", "dev", "eth0"]);
    let route = run(&["ip", "-4", "route", "show", "default"]);

    let mut ipv4 = None;
    let mut ipv4_addresses = Vec::new();
    let mut prefix = 32u32;
    for line in v4.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some("inet") {
            if let Some(cidr) = parts.next() {
                let (addr, p) = cidr.split_once('/').unwrap_or((cidr, "32"));
                prefix = p.parse().unwrap_or(32);
                ipv4.get_or_insert_with(|| addr.to_string());
                ipv4_addresses.push(addr.to_string());
            }
        }
    }

    let mut ipv6 = None;
    let mut ipv6_link_local = None;
    let mut ipv6_addresses = Vec::new();
    for line in v6.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some("inet6") {
            let Some(cidr) = parts.next() else { continue };
            let addr = cidr.split('/').next().unwrap_or(cidr);
            if line.contains("scope link") {
                ipv6_link_local.get_or_insert_with(|| addr.to_string());
            } else {
                ipv6.get_or_insert_with(|| addr.to_string());
                ipv6_addresses.push(proto::Ipv6Address {
                    address: cidr.to_string(),
                    valid_lifetime_usec: None,
                    preferred_lifetime_usec: None,
                    scope: 0,
                });
            }
        }
    }

    let mut routers = Vec::new();
    for line in route.lines() {
        let mut parts = line.split_whitespace();
        while let Some(part) = parts.next() {
            if part == "via" {
                if let Some(gw) = parts.next() {
                    if !routers.iter().any(|r| r == gw) {
                        routers.push(gw.to_string());
                    }
                }
            }
        }
    }

    let dhcp_enabled = read("/etc/network/interfaces")
        .lines()
        .any(|l| l.trim_start().starts_with("iface eth0 inet dhcp"));
    let dhcp_lease = match (dhcp_enabled, ipv4.as_ref()) {
        (true, Some(ip)) => Some(proto::DhcpLease {
            ip: ip.clone(),
            netmask: netmask(prefix),
            broadcast: ip
                .parse::<Ipv4Addr>()
                .map(|a| broadcast(a, prefix))
                .unwrap_or_default(),
            lease_timestamp_usec: 0,
            server_id: String::new(),
            routers,
            dns_servers: dns_servers(&read("/etc/resolv.conf")),
            lease_expiry_usec: 0,
        }),
        _ => None,
    };

    proto::NetworkState {
        interface_name: "eth0".to_string(),
        mac_address: read("/sys/class/net/eth0/address")
            .trim()
            .to_ascii_uppercase(),
        operational_state: read("/sys/class/net/eth0/operstate")
            .trim()
            .to_string(),
        ipv4,
        ipv6,
        ipv6_link_local,
        ipv4_addresses,
        ipv6_addresses,
        dhcp_lease,
    }
}

pub fn validate_ipv4_static(v4: &proto::Ipv4StaticConfig) -> Result<(), String> {
    let mask = v4.netmask.parse::<Ipv4Addr>().map_err(|_| "invalid netmask")?;
    leafkvm_common::utils::ipv4_mask_to_prefix(mask).map_err(|_| "non-contiguous netmask")?;
    for value in std::iter::once(&v4.address).chain(v4.gateway.iter()).chain(&v4.dns) {
        value.parse::<Ipv4Addr>().map_err(|_| "invalid IPv4 address")?;
    }
    Ok(())
}

fn interfaces_file(cfg: &proto::NetworkConfig) -> String {
    let mut out = String::from("auto lo\niface lo inet loopback\n\n");
    if cfg.disable_ethernet {
        out.push_str("auto eth0\niface eth0 inet manual\n");
        return out;
    }
    out.push_str("auto eth0\n");
    match proto::Ipv4Mode::try_from(cfg.ipv4_mode) {
        Ok(proto::Ipv4Mode::Static) => {
            out.push_str("iface eth0 inet static\n");
            if let Some(v4) = &cfg.ipv4_static {
                out.push_str(&format!("  address {}\n", v4.address));
                out.push_str(&format!("  netmask {}\n", v4.netmask));
                if let Some(gw) = &v4.gateway {
                    if !gw.is_empty() {
                        out.push_str(&format!("  gateway {gw}\n"));
                    }
                }
            }
        }
        Ok(proto::Ipv4Mode::Disabled) => out.push_str("iface eth0 inet manual\n"),
        _ => {
            out.push_str("iface eth0 inet dhcp\n");
            out.push_str("  pre-up /etc/network/nfs_check\n");
            out.push_str("  wait-delay 15\n");
            out.push_str("  hostname $(hostname)\n");
        }
    }
    out
}

fn set_hostname(name: &str) {
    let _ = std::fs::write("/etc/hostname", format!("{name}\n"));
    unsafe {
        libc::sethostname(name.as_ptr() as *const libc::c_char, name.len());
    }
}

fn apply(cfg: &proto::NetworkConfig, force: bool) -> std::io::Result<()> {
    if cfg.ipv4_mode == proto::Ipv4Mode::Static as i32 {
        let v4 = cfg.ipv4_static.as_ref().ok_or_else(|| std::io::Error::other("missing static IPv4"))?;
        validate_ipv4_static(v4).map_err(std::io::Error::other)?;
    }
    let hostname = crate::config::hostname(Some(cfg));
    if hostname != read("/etc/hostname").trim() {
        set_hostname(&hostname);
    }

    if let Some(mac) = cfg.mac_override.as_deref().filter(|m| !m.is_empty()) {
        let _ = status(&["ip", "link", "set", "dev", "eth0", "address", mac]);
    }

    let wanted = interfaces_file(cfg);
    let current = read("/etc/network/interfaces");
    let has_v4 = run(&["ip", "-4", "addr", "show", "dev", "eth0"]).lines().any(|line| line.trim_start().starts_with("inet "));
    let dhcp = proto::Ipv4Mode::try_from(cfg.ipv4_mode) == Ok(proto::Ipv4Mode::Dhcp);
    if current == wanted {
        // At boot the generated file and the running lease already agree.
        // Do not bounce the interface (and the SSH session) for no reason.
        if (dhcp && has_v4) || !dhcp {
            return Ok(());
        }
    }
    // At boot with a working DHCP lease, never re-apply the default config;
    // a config change from the web UI (force) always takes effect.
    if !force && dhcp && has_v4 {
        let _ = std::fs::write("/etc/network/interfaces", &wanted);
        return Ok(());
    }

    let _ = status(&["/sbin/ifdown", "eth0"]);
    std::fs::write("/etc/network/interfaces", &wanted)?;
    if cfg.disable_ethernet {
        let _ = status(&["ip", "link", "set", "dev", "eth0", "down"]);
        return Ok(());
    }
    let _ = status(&["ip", "link", "set", "dev", "eth0", "up"]);
    let _ = status(&["/sbin/ifup", "eth0"]);

    if proto::Ipv4Mode::try_from(cfg.ipv4_mode) == Ok(proto::Ipv4Mode::Static) {
        if let Some(v4) = &cfg.ipv4_static {
            if !v4.dns.is_empty() {
                let mut text = String::new();
                for dns in &v4.dns {
                    text.push_str(&format!("nameserver {dns}\n"));
                }
                let _ = std::fs::write("/etc/resolv.conf", text);
            }
        }
    }
    Ok(())
}

fn apply_ipv6(cfg: &proto::NetworkConfig) {
    let disabled = proto::Ipv6Mode::try_from(cfg.ipv6_mode) == Ok(proto::Ipv6Mode::Disabled);
    let _ = status(&[
        "sysctl",
        "-q",
        "-w",
        &format!(
            "net.ipv6.conf.eth0.disable_ipv6={}",
            if disabled { 1 } else { 0 }
        ),
    ]);
}

fn publish(bus: &Bus) {
    let state = read_state();
    let changed = ETHERNET_STATE.send_if_modified(|current| {
        if current.as_ref() == Some(&state) {
            return false;
        }
        *current = Some(state.clone());
        true
    });
    if changed {
        bus.property(Prop::EthernetState(state));
    }
}

fn relevant(cfg: &proto::DeviceConfig) -> proto::NetworkConfig {
    cfg.network.clone().unwrap_or_default()
}

/// Reconcile on boot and on every NetworkConfig change, and refresh the
/// ethernet_state property every 5 s.
pub async fn run_apply(bus: Bus, shutdown: tokio_util::sync::CancellationToken) {
    let mut config_rx = crate::config::subscribe();
    let mut current = relevant(&config_rx.borrow());
    let mut first = true;
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => return,
            changed = config_rx.changed() => {
                if changed.is_err() { return; }
                let next = relevant(&config_rx.borrow_and_update());
                if next == current { continue; }
                current = next;
                let cfg = current.clone();
                match tokio::task::spawn_blocking(move || apply(&cfg, true)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::warn!("SG2002 network apply failed: {e}"),
                    Err(e) => tracing::warn!("SG2002 network apply task failed: {e}"),
                }
                apply_ipv6(&current);
                publish(&bus);
            }
            _ = ticker.tick() => {
                if first {
                    first = false;
                    let cfg = current.clone();
                    match tokio::task::spawn_blocking(move || apply(&cfg, false)).await {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => tracing::warn!("SG2002 network apply failed: {e}"),
                        Err(e) => tracing::warn!("SG2002 network apply task failed: {e}"),
                    }
                    apply_ipv6(&current);
                }
                publish(&bus);
            }
        }
    }
}

/// No wireless interface, no systemd-networkd link watchers.
pub async fn run_wlan(_bus: Bus, _shutdown: tokio_util::sync::CancellationToken) {}
pub async fn run_ethernet_state(_bus: Bus, _shutdown: tokio_util::sync::CancellationToken) {}
pub async fn run_wlan_state(_bus: Bus, _shutdown: tokio_util::sync::CancellationToken) {}
pub async fn run_poe(_bus: Bus, _shutdown: tokio_util::sync::CancellationToken) {}
/// No wireless interface.
pub mod wlan {
    use color_eyre::eyre::{self, bail};
    use leafkvm_common::proto;

    const UNAVAILABLE: &str = "this device has no wireless interface";

    pub async fn run(_bus: crate::properties::Bus, _shutdown: tokio_util::sync::CancellationToken) {}
    pub async fn scan() -> eyre::Result<()> { bail!(UNAVAILABLE); }
    pub async fn connect(_req: proto::ConnectWlanRequest) -> eyre::Result<()> { bail!(UNAVAILABLE); }
    pub async fn disconnect(_ssid: String) -> eyre::Result<()> { bail!(UNAVAILABLE); }
    pub async fn forget(_ssid: String) -> eyre::Result<()> { bail!(UNAVAILABLE); }
}

pub async fn renew_dhcp_lease() -> color_eyre::eyre::Result<()> {
    match read("/run/udhcpc.eth0.pid").trim().parse::<i32>() {
        Ok(pid) if pid > 0 => {
            if unsafe { libc::kill(pid, libc::SIGUSR1) } != 0 {
                return Err(color_eyre::eyre::eyre!("failed to signal udhcpc"));
            }
            Ok(())
        }
        _ => Err(color_eyre::eyre::eyre!(
            "no DHCP client is running on eth0"
        )),
    }
}
