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
s = s.replace("pub fn bitrate_kbps() -> u32 {\n        0", "pub fn bitrate_kbps() -> u32 {\n        4000")
video.write_text(s)
video.with_name("sg2002.rs").write_bytes(Path(__file__).with_name("sg2002.rs").read_bytes())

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
# Only negotiate the hardware codec supported by this board.
rtc = src / "transport/webrtc.rs"
s = rtc.read_text()
s = s[:s.index("    // Use the dedicated H.265 helper")] + s[s.index("    // BEST_EXPERIENCE enables"):]
# The fixed-rate CODA encoder has no Rockchip auto-bitrate controller.
rtc.write_text(s.replace("let auto = auto_bitrate::auto_mode();", "let auto = false;"))

# This firmware is installed by writing an SD image, not LeafKVM's OTA
# prod-server flow; refuse the update/check/cancel requests outright.
subprocess.run(
    ["git", "apply", str(Path(__file__).resolve().parents[1] / "board/ota-off.patch")],
    check=True,
)
