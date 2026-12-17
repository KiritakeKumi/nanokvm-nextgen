// SPDX-License-Identifier: AGPL-3.0-only
mod tailscale;

use color_eyre::eyre::{self, bail};
use leafkvm_common::proto::{self, property::Prop};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use tokio::process::Command;

use crate::properties::Registry;
pub use tailscale::{run_command, terminate};

const SERVICE: &str = "/etc/init.d/S91latchet";
const KEY: &str = "/userdata/latchet/join";
const ENABLED: &str = "/userdata/latchet/enabled";

pub fn init(registry: &mut Registry) {
    registry.register(Box::new(tailscale::EnabledSource));
    crate::properties::file_watch::register(tailscale::ENABLED_FILE, tailscale::enabled_prop);
    registry.register_async(
        Prop::TailscaleStatus(Default::default()).number(),
        tailscale::fetch_status,
    );
    registry.register_async(Prop::LatchetStatus(Default::default()).number(), || {
        Box::pin(async {
            Prop::LatchetStatus(proto::LatchetStatus {
                configured: configured(),
                enabled: Path::new(ENABLED).exists(),
                running: service("status").await.is_ok(),
            })
        })
    });
}

pub async fn start_install(_: proto::StartTailscaleInstallRequest) -> eyre::Result<()> {
    bail!("Tailscale is installed by the firmware")
}

pub async fn cancel_install() -> eyre::Result<()> {
    bail!("No installation in progress")
}

fn configured() -> bool {
    fs::metadata(KEY).is_ok_and(|m| m.is_file() && m.len() > 0)
}

async fn service(action: &str) -> eyre::Result<()> {
    if !Command::new(SERVICE).arg(action).status().await?.success() {
        bail!("Latchet {action} failed");
    }
    Ok(())
}

fn remove(path: &str) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub async fn configure_latchet(req: proto::ConfigureLatchetRequest) -> eyre::Result<()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = LOCK.lock().await;
    let key = req.join_key.as_str();
    if key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("Invalid Latchet join key");
    }
    if req.clear && (req.enabled || !key.is_empty()) {
        bail!("Disable Latchet before clearing credentials");
    }
    if req.enabled && key.is_empty() && !configured() {
        bail!("Latchet requires a join key");
    }
    fs::create_dir_all("/userdata/latchet")?;
    if !req.enabled || !key.is_empty() {
        remove(ENABLED)?;
        service("stop").await?;
    }
    if req.clear || !key.is_empty() {
        // A persisted identity overrides a new join key on subsequent boots.
        match fs::remove_dir_all("/userdata/latchet/state") {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            result => result?,
        }
        let tmp = "/userdata/latchet/.join.tmp";
        remove(tmp)?;
        if key.is_empty() {
            remove(KEY)?;
        } else {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(tmp)?;
            f.write_all(key.as_bytes())?;
            f.sync_all()?;
            fs::rename(tmp, KEY)?;
        }
    }
    if req.enabled {
        fs::write(ENABLED, b"1")?;
        service("start").await?;
    }
    Ok(())
}
