import { displaySize } from "../components/displays";
import { useState } from "react";
import {
  SettingsGroup,
  SettingsRow,
  SettingsSwitch,
} from "../components/SettingsCards";
import { Modal } from "../components/Feedback";
import { commands, pickFolder, toIpcError, type BackupSettings } from "../ipc";
import { TransferPanel } from "../features/libraries/TransferPanel";
import {
  previewTransfer,
  type Plan,
} from "../features/libraries/transfer/transaction";
import { trackWrite } from "../state/pendingWrites";
import { pickBackup } from "../ipc/dialog";
import { useResource } from "../state/useResource";
import { exportPreferences } from "./backupPreferences";

export function BackupSettingsGroup() {
  const resource = useResource(commands.backupSettings);
  const settings = resource.value;
  const [preview, setPreview] = useState<Plan>();
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<string>();
  const [failure, setFailure] = useState("");
  const [message, setMessage] = useState("");
  const disabled = pending !== undefined;
  async function run(label: string, operation: () => Promise<void>) {
    setPending(label);
    setFailure("");
    setMessage("");
    try {
      await operation();
    } catch (e) {
      const error = toIpcError(e);
      setFailure(
        error.code === "path_not_allowed" && !error.detail && label === ""
          ? "备份位置不能在资料库根目录内"
          : e instanceof Error
            ? e.message
            : error.detail || error.message,
      );
    } finally {
      setPending(undefined);
    }
  }
  async function save(change: Partial<BackupSettings>) {
    if (!settings) return;
    const result = await trackWrite(
      commands.backupConfigure({ ...settings, ...change }),
    );
    resource.update(() => result);
  }
  function update(change: Partial<BackupSettings>) {
    void run("正在保存设置…", () => save(change));
  }
  return (
    <SettingsGroup
      id="backup"
      title="备份"
      icon="folder"
      description="备份资料库数据和界面偏好，或从备份恢复"
    >
      {resource.error && (
        <button type="button" onClick={resource.reload}>
          重新读取备份设置
        </button>
      )}
      {settings && (
        <>
          <SettingsRow title="备份位置" description={settings.directory}>
            <button
              disabled={disabled}
              onClick={() =>
                void run("", async () => {
                  const directory = await pickFolder();
                  if (directory) await save({ directory });
                })
              }
            >
              更改位置…
            </button>
          </SettingsRow>
          <SettingsRow
            title="包含缩略图库"
            description="缩略图可重新生成，包含后备份会更大"
          >
            <SettingsSwitch
              label="包含缩略图库"
              checked={settings.thumbnails}
              disabled={disabled}
              onChange={(thumbnails) => update({ thumbnails })}
            />
          </SettingsRow>
          <SettingsRow
            title="自动备份"
            description="程序启动时和每小时检查一次"
            htmlFor="backup-days"
          >
            <select
              id="backup-days"
              disabled={disabled}
              value={settings.intervalDays}
              onChange={(event) =>
                update({ intervalDays: Number(event.target.value) })
              }
            >
              <option value={0}>关闭</option>
              <option value={1}>每天</option>
              <option value={7}>每周</option>
            </select>
          </SettingsRow>
          <SettingsRow
            title="保留份数"
            description="只清理当前位置中本程序生成的自动备份"
            htmlFor="backup-keep"
          >
            <input
              key={settings.keep}
              id="backup-keep"
              type="number"
              min={1}
              max={4294967295}
              defaultValue={settings.keep}
              disabled={disabled}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.currentTarget.blur();
              }}
              onBlur={(event) => {
                const input = event.currentTarget;
                const keep = input.valueAsNumber;
                input.value = String(settings.keep);
                if (
                  Number.isInteger(keep) &&
                  keep > 0 &&
                  keep <= 4294967295 &&
                  keep !== settings.keep
                )
                  update({ keep });
              }}
            />
          </SettingsRow>
          <SettingsRow
            title="备份与恢复"
            description="立即备份会导出本库的可迁移备份包，不含作品文件、在线词表、日志和缓存。要另存为新库，请打开资料库管理中的「拆分与恢复」。"
          >
            <button
              disabled={disabled}
              onClick={() =>
                void run("正在备份…", async () => {
                  const result = await trackWrite(
                    commands.backupCreate(exportPreferences()),
                  );
                  setMessage(
                    "备份完成 · " +
                      result.path +
                      " · " +
                      displaySize(result.bytes),
                  );
                })
              }
            >
              立即备份
            </button>
            <button
              disabled={disabled}
              onClick={() =>
                void run("正在校验备份…", async () => {
                  const path = await pickBackup();
                  if (path)
                    setPreview(
                      await previewTransfer({
                        mode: "restore",
                        path,
                        name: null,
                        roots: [],
                      }),
                    );
                })
              }
            >
              从备份恢复…
            </button>
          </SettingsRow>
        </>
      )}
      {pending && (
        <p role="status">
          <progress aria-label={pending} />
          {pending}
        </p>
      )}
      {message && <p role="status">{message}</p>}
      {failure && <p role="alert">{failure}</p>}
      {preview && (
        <Modal
          title="从备份恢复"
          className="transfer-dialog"
          onClose={() => {
            if (!busy) setPreview(undefined);
          }}
        >
          <h2>从备份恢复</h2>
          <TransferPanel
            currentName={preview.source.current}
            initialPlan={preview}
            onBusyChange={setBusy}
            onCancel={() => setPreview(undefined)}
            onBackupSettings={() => setPreview(undefined)}
          />
          <div className="dialog-actions">
            <button
              type="button"
              disabled={busy}
              onClick={() => setPreview(undefined)}
            >
              关闭
            </button>
          </div>
        </Modal>
      )}
    </SettingsGroup>
  );
}
