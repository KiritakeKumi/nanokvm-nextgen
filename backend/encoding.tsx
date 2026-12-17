import { useTranslation } from "react-i18next";
import { EncoderCodec, VideoCodec } from "@/api/gen/video_pb";
import { CODEC_LABELS } from "@/api/video-capability";
import { BitratePicker } from "@/components/BitratePicker";
import { SelectMenuBasic } from "@/components/SelectMenuBasic";
import { SettingsPageHeader } from "@/components/SettingsPageheader";
import { setProperty, useProperty } from "@/hooks/useProperty";
import { useVideoCapability } from "@/hooks/useVideoCapability";
import { SettingsItem } from "./devices.$id.settings";

const legacy = false;

export default function SettingsEncodingRoute() {
  const { t, i18n } = useTranslation();
  const text = (zh: string, en: string) => i18n.language.startsWith("zh") ? zh : en;
  const config = useProperty("encoderConfig");
  const stream = useProperty("streamInfo");
  const { capability } = useVideoCapability();
  const hevc = !legacy && capability?.codecs.includes(VideoCodec.H265);
  const row = "flex-col items-stretch gap-y-2 sm:flex-row sm:items-center [&>div:last-child]:shrink-0";
  const actual = stream?.codec === undefined ? "—" : CODEC_LABELS[stream.codec];
  return (
    <div className="space-y-6">
      <SettingsPageHeader title={t("SettingsEncoding.Title")}
        description={text("所有查看者共享硬件编码器，色度采样为 4:2:0。",
          "All viewers share a hardware encoder with 4:2:0 chroma sampling.")} />
      <SettingsItem className={row} title={t("SettingsEncoding.Bitrate.TargetTitle")}
        description={t("SettingsEncoding.Bitrate.FixedDescription")}>
        <BitratePicker value={config?.bitrateKbps}
          onChange={bitrateKbps => void setProperty("encoderConfig", { bitrateKbps })} />
      </SettingsItem>
      <SettingsItem className={row} title={t("SettingsEncoding.Codecs.Title")}
        description={legacy
          ? text("当前服务端仅支持 H.264。", "This server supports H.264 only.")
          : text("自动使用 H.264。选择 H.265 后，若有查看者不支持，将回退到 H.264。",
            "Auto uses H.264. H.265 falls back to H.264 if a viewer lacks support.")}>
        {legacy ? <span>H.264</span> :
          <SelectMenuBasic size="SM" ariaLabel={t("SettingsEncoding.Codecs.Title")}
            value={config && String(config.codec)}
            options={[
              { value: String(EncoderCodec.AUTO), label: t("SettingsEncoding.Codecs.Auto") },
              { value: String(EncoderCodec.H264), label: "H.264" },
              { value: String(EncoderCodec.H265), label: "H.265 · Wave4", disabled: !hevc },
            ]}
            onChange={e => void setProperty("encoderConfig", { codec: Number(e.target.value) as EncoderCodec })} />}
      </SettingsItem>
      <SettingsItem className={row} title={t("SettingsEncoding.InUse.Title")}
        description={t("SettingsEncoding.InUse.Description")}>
        <span>{actual} · 4:2:0{!legacy && stream?.bitrateKbps ? " · " + stream.bitrateKbps / 1000 + " Mbit/s" : ""}</span>
      </SettingsItem>
    </div>
  );
}
