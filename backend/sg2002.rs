// SPDX-License-Identifier: AGPL-3.0-only
mod annex_b {
    include!("annex_b.rs");
}
use crate::properties::{Bus, PropertySource};
use proto::property::Prop;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    LazyLock,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static VIDEO: LazyLock<broadcast::Sender<Arc<EncodedPacket>>> =
    LazyLock::new(|| broadcast::channel(3).0);
static READY: AtomicBool = AtomicBool::new(false);
static KEY: AtomicBool = AtomicBool::new(false);

static H264_ONLY: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_HEVC: AtomicBool = AtomicBool::new(false);
static ACTIVE_KBPS: AtomicU32 = AtomicU32::new(0);

fn settings() -> (bool, u32) {
    let cfg = crate::config::read();
    let encoder = cfg.encoder.as_ref();
    let hevc = encoder.is_some_and(|e| e.codec == proto::EncoderCodec::H265 as i32)
        && H264_ONLY.load(Ordering::Acquire) == 0;
    (
        hevc,
        encoder.map_or(4000, |e| e.bitrate_kbps.clamp(100, 32767)),
    )
}

fn fps(hevc: bool) -> u64 {
    std::env::var("NANOKVM_FPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|v| (1..=60).contains(v))
        .unwrap_or(if hevc { 30 } else { 60 })
}

fn codec(hevc: bool) -> proto::VideoCodec {
    if hevc {
        proto::VideoCodec::H265
    } else {
        proto::VideoCodec::H264
    }
}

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
        codec: active.then_some(codec(ACTIVE_HEVC.load(Ordering::Relaxed)) as i32),
        bitrate_kbps: if active { bitrate_kbps() } else { 0 },
        ..Default::default()
    })
}

pub struct StreamHandle {
    rx: broadcast::Receiver<Arc<EncodedPacket>>,
    synced: bool,
    h264_only: bool,
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        if self.h264_only {
            H264_ONLY.fetch_sub(1, Ordering::AcqRel);
        }
    }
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
            if self.h264_only && pkt.codec == proto::VideoCodec::H265 {
                self.synced = false;
                continue;
            }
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
    let h264_only = !req.codecs.contains(&proto::VideoCodec::H265);
    if h264_only {
        H264_ONLY.fetch_add(1, Ordering::AcqRel);
    }
    let rx = VIDEO.subscribe();
    KEY.store(true, Ordering::Relaxed);
    Ok(StreamHandle {
        rx,
        synced: false,
        h264_only,
    })
}

async fn frame(
    pipe: &mut tokio::process::ChildStdout,
    seq: u64,
    hevc: bool,
    headers: &mut Vec<u8>,
) -> eyre::Result<EncodedPacket> {
    let size = pipe.read_u32_le().await? as usize;
    eyre::ensure!((5..=4_194_304).contains(&size), "invalid frame length");
    let ts_us = pipe.read_i64_le().await?;
    let mut data = vec![0; size];
    pipe.read_exact(&mut data).await?;
    let keyframe =
        annex_b::prepare(&mut data, hevc, headers).map_err(|message| eyre::eyre!(message))?;
    Ok(EncodedPacket {
        codec: codec(hevc),
        view: View::Single,
        keyframe,
        ts_us,
        seq,
        fps: (fps(hevc), 1),
        data,
    })
}

async fn pump(bus: &Bus, seq: &mut u64, hevc: bool, fallback: bool) -> eyre::Result<()> {
    use std::process::Stdio;
    let mut kbps = settings().1;
    let mut headers = Vec::new();
    let mut child = tokio::process::Command::new("nanokvm-capture")
        .env("NANOKVM_CODEC", if hevc { "h265" } else { "h264" })
        .env("NANOKVM_KBPS", kbps.to_string())
        .env("NANOKVM_FPS", fps(hevc).to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut pipe = child.stdout.take().unwrap();
    let mut viewers = 0;
    let mut synced = false;
    while VIDEO.receiver_count() > 0 {
        let pkt = tokio::time::timeout(
            Duration::from_secs(6),
            frame(&mut pipe, *seq, hevc, &mut headers),
        )
        .await??;
        let (want_hevc, target) = settings();
        if (want_hevc && !fallback) != hevc {
            break;
        }
        if kbps != target {
            // Wave4 takes its rate from sequence initialization. A fresh
            // sequence also delivers a new VPS/SPS/PPS and IDR.
            if hevc {
                break;
            }
            child.stdin.as_mut().unwrap().write_u32_le(target).await?;
            kbps = target;
            viewers = 0;
        }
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
        ACTIVE_HEVC.store(hevc, Ordering::Relaxed);
        ACTIVE_KBPS.store(kbps, Ordering::Relaxed);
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
    let mut fallback = false;
    loop {
        while VIDEO.receiver_count() == 0 {
            fallback = false;
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        let requested = settings().0;
        if !requested {
            fallback = false;
        }
        let hevc = requested && !fallback;
        let result = pump(&bus, &mut seq, hevc, fallback).await;
        READY.store(false, Ordering::Relaxed);
        bus.property(input());
        bus.property(info());
        if let Err(e) = result {
            tracing::warn!("SG2002 video unavailable: {e:#}");
            fallback |= hevc;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}
