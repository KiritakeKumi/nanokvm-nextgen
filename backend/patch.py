"""Adapt the pinned controller's non-Rockchip build to SG2002."""
from pathlib import Path
import subprocess

src = Path("crates/leafkvm-server/src")
video = src / "media/video/mod.rs"
s = video.read_text()
start = s.index("    pub struct StreamHandle;")
s = s[:start] + '    include!("sg2002.rs");\n}\n'
s = s.replace("pub fn init(_registry: &mut Registry) {", """pub fn init(registry: &mut Registry, bus: crate::properties::Bus) {
        registry.register(Box::new(Status(input)));
        registry.register(Box::new(Status(info)));
        tokio::spawn(manage(bus));""")
s = s.replace("pub fn bitrate_kbps() -> u32 {\n        0", "pub fn bitrate_kbps() -> u32 {\n        ACTIVE_KBPS.load(Ordering::Relaxed)")
video.write_text(s)
video.with_name("sg2002.rs").write_bytes(Path(__file__).with_name("sg2002.rs").read_bytes())

video.with_name("annex_b.rs").write_bytes(Path(__file__).with_name("annex_b.rs").read_bytes())

main = src / "main.rs"
s = main.read_text().replace("media::video::init(&mut registry);",
                             "media::video::init(&mut registry, bus.clone());")
# No local LeafKVM touchscreen is present to grant the first web login.
s = s.replace("    config::init(cli.config_dir)?;", """    let first_boot = !cli.config_dir.join("config.json").exists();
    let initial = cli.config_dir.join("initial-password");
    config::init(cli.config_dir)?;
    if first_boot && !auth::password_configured() {
        use std::os::unix::fs::OpenOptionsExt;
        use std::io::Write;
        let password = leafkvm_common::utils::random_string(20,
            "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789");
        let mut file = std::fs::OpenOptions::new().create(true).write(true)
            .truncate(true).mode(0o600).open(initial)?;
        writeln!(file, "{password}")?;
        file.sync_all()?;
        auth::set_password(auth::Tier::Full, &password)?;
    }""")
main.write_text(s)
# Keep LeafKVM's HEVC packetizer. Wave4 emits Main profile level 5.
rtc = src / "transport/webrtc.rs"
s = rtc.read_text()
s = s[:s.index("    // Use the dedicated H.265 helper")] + s[s.index("    builder\n        .codec_config()\n        .add_h265"):]
s = s.replace("Some(Pt::from(50)), 1, 0, 120", "Some(Pt::from(50)), 1, 0, 150")
rtc.write_text(s.replace("let auto = auto_bitrate::auto_mode();", "let auto = false;"))
import sys
subprocess.run([sys.executable, str(Path(__file__).with_name("video_ui.py"))], check=True)

# This firmware is installed by writing an SD image, not LeafKVM's OTA
# prod-server flow; refuse the update/check/cancel requests outright.
subprocess.run(
    ["git", "apply", str(Path(__file__).resolve().parents[1] / "board/ota-off.patch")],
    check=True,
)
# Board/SoC model in system_static_info.
subprocess.run(
    ["git", "apply", str(Path(__file__).resolve().parents[1] / "board/system-info-server.patch")],
    check=True,
)

# Wired-only networking on a BusyBox rootfs: no systemd-networkd, no dbus,
# no WiFi. Replace the whole net module with the SG2002 backend.
net = src / "net/mod.rs"
s = '''// SG2002 / Buildroot image: BusyBox ifup/udhcpc on eth0 only.
mod sg2002;
pub use sg2002::*;

pub mod wol {
    use color_eyre::eyre;
    pub async fn send_magic_packet(_mac: &str) -> eyre::Result<()> {
        eyre::bail!("Wake-on-LAN is not supported on this device")
    }
}
'''
net.write_text(s)
net.with_name("sg2002.rs").write_bytes(Path(__file__).with_name("net_sg2002.rs").read_bytes())

main = src / "main.rs"
s = main.read_text()
s = s.replace("    net::wlan_networks::init(config::wlan_networks_dir())?;\n", "")
s = s.replace("    net::generate::set_ifnames(cli.ethernet_interface, cli.wlan_interface);\n",
              "    let _ = (cli.ethernet_interface, cli.wlan_interface);\n")
# SG2002 runs the wired applier without the systemd device feature.
start = s.index('    #[cfg(feature = "device")]\n    supervisor.spawn(\n        "net-apply"')
end = s.index('    #[cfg(feature = "device")]', start + 1)
s = s[:start] + """    if std::path::Path::new("/etc/nanokvm-version").is_file() {
        supervisor.spawn(
            "net-apply",
            OnExit::Ignore,
            net::run_apply(bus.clone(), supervisor.shutdown_token()),
        );
    }
""" + s[end:]
main.write_text(s)

# The board has no wireless interface: do not seed a WlanConfig.
cfg = src / "config/mod.rs"
s = cfg.read_text()
old = """    config.wlan.get_or_insert_with(|| proto::WlanConfig {
        ap: Some(default_ap_config()),
        ..Default::default() // mode STATION
    });"""
assert old in s
s = s.replace("100..=120_000", "100..=32_767").replace("bitrate_kbps: 20_000", "bitrate_kbps: 4_000")
cfg.write_text(s.replace(old, "    // No wireless interface on this board."))

# Keep static-address validation before writing BusyBox interfaces.
props = src / "properties/config_props.rs"
s = props.read_text()
old = """                crate::net::generate::validate_ipv4_static(v4).map_err(invalid)?;
"""
assert old in s
s = s.replace(old, old.replace("net::generate::", "net::"))
old = """            v.ntp_servers = crate::net::ntp::sanitize_servers(&v.ntp_servers);
"""
assert old in s
s = s.replace(old, "")
props.write_text(s)

# Patch the protocol before either the UI or the Rust bindings are generated.
backend = Path(__file__).resolve().parent
subprocess.run(["git", "apply", str(backend.parent / "board/vpn.patch")], check=True)
(src / "vpn/mod.rs").write_bytes((backend / "vpn_sg2002.rs").read_bytes())
Path("ui/src/components/LatchetSettings.tsx").write_bytes(
    (backend / "LatchetSettings.tsx").read_bytes()
)

# No regulatory-domain list: there is no wireless radio.
sys_stats = src / "sys/stats.rs"
s = sys_stats.read_text()
s = s.replace(
    'if name.as_str() == crate::net::generate::ethernet_ifname() {',
    'if name.as_str() == "eth0" {',
)
s = s.replace(
    """            } else if name.as_str() == crate::net::generate::wlan_ifname() {
                wlan_mac = mac();
""",
    "",
)
sys_stats.write_text(s)

# No saved-WLAN store: drop its property source and the watchdog branch.
props = src / "properties/config_props.rs"
s = props.read_text()
s = s.replace("use crate::net::wlan_networks;\n", "")
s = s.replace("    registry.register(Box::new(SavedWlanNetworksSource));\n", "")
start = s.index("struct SavedWlanNetworksSource;")
end = s.index("/// The credential-free wire view of the saved-profile store.")
s = s[:start] + s[end:]
s = s.replace("""    let mut wlan_rx = wlan_networks::subscribe();
    let mut prev_config = config_rx.borrow().clone();
    let mut prev_saved = saved_view(&wlan_rx.borrow());
""", """    let mut prev_config = config_rx.borrow().clone();
""")
start = s.index("            res = wlan_rx.changed() => {")
end = s.index("        }\n    }\n}", start)
s = s[:start] + s[end:]
props.write_text(s)
