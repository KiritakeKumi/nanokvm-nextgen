// SPDX-License-Identifier: AGPL-3.0-only
use crate::properties::{Bus, PropertySource};
use proto::property::Prop;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    LazyLock,
};
use std::time::Duration;
use tokio::io::AsyncReadExt;

static VIDEO: LazyLock<broadcast::Sender<Arc<EncodedPacket>>> =
    LazyLock::new(|| broadcast::channel(5).0);
static READY: AtomicBool = AtomicBool::new(false);
static KEY: AtomicBool = AtomicBool::new(false);

struct Status(fn() -> Prop);
impl PropertySource for Status {
    fn number(&self) -> u32 {
        (self.0)().number()
    }
    fn current(&self) -> Option<Prop> {
        Some((self.0)())
    }
}

fn input() -> Prop {
    let ready = READY.load(Ordering::Relaxed);
    Prop::VideoInputState(proto::VideoInputState {
        ready,
        width: if ready { 1920 } else { 0 },
        height: if ready { 1080 } else { 0 },
        stage: if ready {
            proto::VideoInputStage::Locked
        } else {
            proto::VideoInputStage::WaitSync
        } as i32,
        ..Default::default()
    })
}

fn info() -> Prop {
    let active = READY.load(Ordering::Relaxed);
    Prop::StreamInfo(proto::StreamInfo {
        viewers: VIDEO.receiver_count() as u32,
        codec: active.then_some(proto::VideoCodec::H264 as i32),
        bitrate_kbps: if active { bitrate_kbps() } else { 0 },
        ..Default::default()
    })
}

pub struct StreamHandle {
    rx: broadcast::Receiver<Arc<EncodedPacket>>,
    synced: bool,
}

impl StreamHandle {
    pub async fn recv(&mut self) -> Result<Arc<EncodedPacket>, broadcast::error::RecvError> {
        loop {
            let pkt = match self.rx.recv().await {
                Ok(pkt) => pkt,
                Err(e) => {
                    self.synced = false;
                    return Err(e);
                }
            };
            self.synced |= pkt.keyframe;
            if self.synced {
                return Ok(pkt);
            }
        }
    }
    pub fn request_keyframe(&self) {
        KEY.store(true, Ordering::Relaxed);
    }
    pub fn set_backlogged(&mut self, on: bool) {
        if on {
            self.synced = false;
            self.request_keyframe();
        }
    }
}

pub fn open_stream(req: StreamRequirements) -> eyre::Result<StreamHandle> {
    eyre::ensure!(
        req.codecs.contains(&proto::VideoCodec::H264),
        "SG2002 requires H.264"
    );
    let rx = VIDEO.subscribe();
    KEY.store(true, Ordering::Relaxed);
    Ok(StreamHandle { rx, synced: false })
}

async fn frame(pipe: &mut tokio::process::ChildStdout, seq: u64) -> eyre::Result<EncodedPacket> {
    let size = pipe.read_u32_le().await? as usize;
    eyre::ensure!((5..=4_194_304).contains(&size), "invalid frame length");
    let ts_us = pipe.read_i64_le().await?;
    let mut data = vec![0; size];
    pipe.read_exact(&mut data).await?;
    let mut keyframe = false;
    let mut slice = false;
    for nal in data.windows(4).filter(|v| v[..3] == [0, 0, 1]) {
        match nal[3] & 31 {
            5 => {
                keyframe = true;
                slice = true;
            }
            1 => slice = true,
            _ => {}
        }
    }
    eyre::ensure!(slice, "expected Annex B H.264 slice");
    Ok(EncodedPacket {
        codec: proto::VideoCodec::H264,
        view: View::Single,
        keyframe,
        ts_us,
        seq,
        fps: (15, 1),
        data,
    })
}

async fn pump(bus: &Bus, seq: &mut u64) -> eyre::Result<()> {
    use std::process::Stdio;
    let mut child = tokio::process::Command::new("nanokvm-capture")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut pipe = child.stdout.take().unwrap();
    let mut viewers = 0;
    let mut synced = false;
    while VIDEO.receiver_count() > 0 {
        let pkt = tokio::time::timeout(Duration::from_secs(6), frame(&mut pipe, *seq)).await??;
        if KEY.swap(false, Ordering::Relaxed) && !pkt.keyframe {
            if let Some(pid) = child.id() {
                // The child is not reaped until this task drops or waits for it.
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGUSR1);
                }
            }
        }
        synced |= pkt.keyframe;
        if !synced {
            continue;
        }
        if !READY.swap(true, Ordering::Relaxed) {
            bus.property(input());
        }
        if viewers != VIDEO.receiver_count() {
            viewers = VIDEO.receiver_count();
            bus.property(info());
        }
        *seq += 1;
        let _ = VIDEO.send(Arc::new(pkt));
    }
    child.kill().await?;
    Ok(())
}

async fn manage(bus: Bus) {
    let mut seq = 0;
    loop {
        while VIDEO.receiver_count() == 0 {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let result = pump(&bus, &mut seq).await;
        READY.store(false, Ordering::Relaxed);
        bus.property(input());
        bus.property(info());
        if let Err(e) = result {
            tracing::warn!("SG2002 video unavailable: {e:#}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}
