"""Adapt the pinned controller UI. Run in its root before npm run build."""
from pathlib import Path
import sys

ui = Path("ui/src")
def change(file, before, after):
    path = ui / file
    text = path.read_text(encoding="utf8")
    if before not in text:
        raise ValueError(f"missing video UI anchor in {file}: {before}")
    path.write_bytes(text.replace(before, after).encode())

change("api/webrtc.ts", "Chroma444Sink, chroma444Supported, pumpWebRtcTrack",
       "Chroma444Sink, pumpWebRtcTrack")
change("api/webrtc.ts", 'media.video && chroma444Supported("webrtc")', "false")
change("api/webrtc.ts", """    // Minimize playout buffering for the reconstruction canvas.
    if (chroma444) for (const t of videoTransceivers) t.receiver.jitterBufferTarget = 0;""",
       """    // Request immediate playout on browsers that support receiver hints.
    for (const { receiver } of videoTransceivers) {
      try {
        if ("jitterBufferTarget" in receiver) receiver.jitterBufferTarget = 0;
        const lowLatency = receiver as RTCRtpReceiver & { playoutDelayHint?: number };
        if ("playoutDelayHint" in lowLatency) lowLatency.playoutDelayHint = 0;
      } catch {
        // Some browsers expose the property but reject writes.
      }
    }""")
change("components/BitratePicker.tsx", "2000, 5000, 10000, 20000, 30000, 45000",
       "2000, 4000, 5000, 8000, 10000, 20000, 30000")
change("components/BitratePicker.tsx", "kbps > 60000", "kbps > 32767")
for locale in ("en", "zh_Hans"):
    change(f"i18n/{locale}.json", "60 Mbit/s", "32.767 Mbit/s")
page = Path(__file__).with_name("encoding.tsx").read_text(encoding="utf8")
if "--legacy" in sys.argv:
    page = page.replace("const legacy = false;", "const legacy = true;")
(ui / "routes/devices.$id.settings.encoding.tsx").write_bytes(page.encode())
