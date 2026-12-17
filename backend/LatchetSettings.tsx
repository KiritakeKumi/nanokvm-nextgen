import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@components/Button";
import { GridCard } from "@components/Card";
import { request } from "@/hooks/useKvmClient";
import { useLazyProperty } from "@/hooks/useProperty";

export default function LatchetSettings() {
  const { i18n } = useTranslation();
  const label = (zh: string, en: string) => i18n.language.startsWith("zh") ? zh : en;
  const status = useLazyProperty("latchetStatus", 3000);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const state = !status ? "…" : status.running ? label("进程运行中", "Process running")
    : status.enabled ? label("进程未运行", "Process stopped")
    : status.configured ? label("已停用", "Disabled") : label("未配置", "Not configured");

  async function apply(enabled: boolean, clear = false, joinKey = "") {
    if (status?.configured && (clear || joinKey) && !window.confirm(label(
      "将清除本机的 Latchet 密钥和节点身份，继续吗？",
      "Remove the saved Latchet key and node identity on this device?",
    ))) return;
    setBusy(true);
    try {
      const result = await request({ case: "configureLatchet", value: { enabled, clear, joinKey } });
      if (result.ok) setKey("");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="space-y-4 pt-4">
      <h2 className="text-lg font-semibold dark:text-white">Latchet</h2>
      <GridCard>
        <div className="flex flex-col gap-4 p-6 dark:text-white">
          <div role="status">{state}</div>
          <p className="text-sm text-gray-500 dark:text-gray-400">
            {label("仅在可信网络上输入加入密钥。请在 Latchet 策略中授权访问 nanokvm 的 TCP 80 端口。",
              "Enter the join key only on a trusted network. Allow TCP port 80 on nanokvm in your Latchet policy.")}
          </p>
          <label className="flex flex-col gap-2 text-sm">
            {label("加入密钥", "Join key")}
            <input type="password" autoComplete="new-password" maxLength={4096}
              className="rounded-md border border-gray-300 bg-transparent px-3 py-2 dark:border-gray-600"
              value={key} onChange={e => setKey(e.target.value)} />
          </label>
          <div className="flex flex-wrap gap-2">
            <Button size="SM" theme="primary" text={label("保存并启动", "Save and start")}
              disabled={busy || !status || !key.trim()} onClick={() => void apply(true, false, key.trim())} />
            {status?.configured && <>
              <Button size="SM" theme="light" disabled={busy || !!key}
                text={status.running ? label("停用", "Disable") : label("启动", "Start")}
                onClick={() => void apply(!status.running)} />
              {status.enabled && !status.running &&
                <Button size="SM" theme="light" disabled={busy} text={label("取消自启", "Disable autostart")}
                  onClick={() => void apply(false)} />}
              <Button size="SM" theme="danger" disabled={busy} text={label("清除凭据", "Clear credentials")}
                onClick={() => void apply(false, true)} />
            </>}
          </div>
        </div>
      </GridCard>
    </section>
  );
}
