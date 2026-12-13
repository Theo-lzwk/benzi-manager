import { displaySize } from "../components/displays";
import { useState } from "react";
import {
  SettingsGroup,
  SettingsRow,
  SettingsSwitch,
} from "../components/SettingsCards";
import { ConfirmDialog } from "../components/Feedback";
import {
  commands,
  pickFolder,
  toIpcError,
  type BackupSettings,
  type BackupPreview,
} from "../ipc";
import { pickBackup } from "../ipc/dialog";
import { useResource } from "../state/useResource";
import { exportPreferences } from "./backupPreferences";

export function BackupSettingsGroup() {
  const resource = useResource(commands.backupSettings);
  const settings = resource.value;
  const [preview, setPreview] = useState<BackupPreview>();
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
        error.code === "path_not_allowed"
          ? "备份位置不能在资料库根目录内"
          : error.detail || error.message,
      );
    } finally {
      setPending(undefined);
    }
  }
  async function save(change: Partial<BackupSettings>) {
    if (!settings) return;
    const result = await commands.backupConfigure({ ...settings, ...change });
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
            description="备份不含作品文件、在线词表、日志和缓存"
          >
            <button
              disabled={disabled}
              onClick={() =>
                void run("正在备份…", async () => {
                  const result =
                    await commands.backupCreate(exportPreferences());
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
                  if (path) setPreview(await commands.backupPreview({ path }));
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
        <ConfirmDialog
          title="从备份恢复"
          message={`备份时间 ${preview.createdAt} · 版本 ${preview.version} · ${preview.works} 部作品。恢复后程序会重启。恢复前会先把当前数据备份一次。`}
          action="确认恢复"
          onCancel={() => setPreview(undefined)}
          onConfirm={() => {
            setPreview(undefined);
            void run("正在备份当前数据并准备重启…", () =>
              commands
                .backupRestore({
                  token: preview.token,
                  preferences: exportPreferences(),
                })
                .then(() => {}),
            );
          }}
        />
      )}
    </SettingsGroup>
  );
}
