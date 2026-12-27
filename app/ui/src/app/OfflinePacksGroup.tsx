import { useState } from "react";
import { ConfirmDialog } from "../components/Feedback";
import { SettingsGroup, SettingsRow } from "../components/SettingsCards";
import {
  commands,
  pickOfflinePack,
  toIpcError,
  type OfflinePackDto,
} from "../ipc";
import { useResource } from "../state/useResource";

export function OfflinePacksGroup() {
  const packs = useResource(commands.offlinePacksList);
  const [confirm, setConfirm] = useState<OfflinePackDto>();
  const [busy, setBusy] = useState("");
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  async function change(pack: OfflinePackDto, remove = false) {
    setConfirm(undefined);
    setBusy(remove ? "正在卸载…" : "正在选择文件…");
    setMessage("");
    setError("");
    try {
      const packId = pack.id;
      let saved: OfflinePackDto;
      if (remove) saved = await commands.offlinePacksUninstall({ packId });
      else {
        const path = await pickOfflinePack();
        if (!path) return;
        setBusy("正在导入并校验数据包…");
        saved = await commands.offlinePacksImport({ packId, path });
      }
      packs.update((items) => items.map((p) => (p.id === packId ? saved : p)));
      setMessage(
        remove
          ? "数据包已卸载"
          : pack.installed
            ? "数据包已更新"
            : "数据包已导入",
      );
    } catch (e) {
      setError(toIpcError(e).message);
    } finally {
      setBusy("");
    }
  }
  return (
    <SettingsGroup
      id="offline-packs"
      icon="file"
      title="离线作品数据包"
      description="从本地文件导入，关闭联网也能查找 Tag"
    >
      <p>
        作品元数据来自
        E-Hentai，归属原权利人。请使用有权使用的快照并遵守其许可条款。
      </p>
      {packs.error && (
        <p role="alert">
          {packs.error.message}{" "}
          <button onClick={packs.reload}>重试读取数据包</button>
        </p>
      )}
      {packs.value?.map((p) => (
        <SettingsRow
          key={p.id}
          title={p.name}
          description={
            p.installed ? (
              <span>
                已安装 · 版本 {p.version} · {p.itemCount.toLocaleString()}{" "}
                条作品 ·{" "}
                {(p.bytes / 1024).toLocaleString(undefined, {
                  maximumFractionDigits: 1,
                })}{" "}
                KiB · {p.sourceFormat} · 导入于{" "}
                {p.importedAt !== null &&
                  new Date(p.importedAt).toLocaleString()}
              </span>
            ) : (
              "未安装"
            )
          }
        >
          <button disabled={!!busy} onClick={() => void change(p)}>
            {p.installed ? "更新数据包…" : "导入数据包…"}
          </button>
          {p.installed && (
            <button disabled={!!busy} onClick={() => setConfirm(p)}>
              卸载数据包
            </button>
          )}
        </SettingsRow>
      ))}
      {(busy || message) && <p role="status">{busy || message}</p>}
      {error && <p role="alert">{error}</p>}
      {confirm && (
        <ConfirmDialog
          title="卸载数据包"
          message="卸载只删除离线数据包文件，已经确认的作品 Tag 会保留。"
          action="确认卸载"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => change(confirm, true)}
        />
      )}
    </SettingsGroup>
  );
}
