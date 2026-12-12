import { commands, type UiPreferences } from "../ipc";

export function exportPreferences(): UiPreferences {
  return {
    entries: Object.keys(localStorage)
      .filter((k) => k.startsWith("benzi.ui."))
      .map((k) => [k, localStorage.getItem(k) ?? ""]),
  };
}

export function importPreferences(prefs: UiPreferences) {
  if (prefs.entries.some(([key]) => !key.startsWith("benzi.ui.")))
    throw new Error("偏好键无效");
  const previous = exportPreferences();
  const replace = (value: UiPreferences) => {
    for (const [key] of exportPreferences().entries)
      localStorage.removeItem(key);
    for (const [key, item] of value.entries) localStorage.setItem(key, item);
  };
  try {
    replace(prefs);
  } catch (error) {
    replace(previous);
    throw error;
  }
}

export async function startBackups() {
  const status = await commands.backupStartup();
  if (status.preferences) importPreferences(status.preferences);
  const initial = status.preferences ?? exportPreferences();
  await commands.backupPreferences(initial);
  // 同一 WebView 中的 localStorage 写入不会触发 storage 事件。
  let previous = JSON.stringify(initial);
  window.setInterval(() => {
    const prefs = exportPreferences();
    const next = JSON.stringify(prefs);
    if (next !== previous)
      void commands
        .backupPreferences(prefs)
        .then(() => {
          previous = next;
        })
        .catch(() => {});
  }, 10000);
  return status.failed ? "备份恢复失败，已保留原有数据。" : null;
}
