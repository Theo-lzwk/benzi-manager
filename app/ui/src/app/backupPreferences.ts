import { trackWrite } from "../state/pendingWrites";
import { commands, type UiPreferences } from "../ipc";
import {
  activeLibrary,
  desktop,
  documentClosed,
  isFrozen,
} from "../ipc/desktop";
import {
  backedUpNames,
  libraryNames,
  prefKey,
  ruleKeys,
  uiPrefix,
} from "../state/preferenceKeys";

const migrated = uiPrefix + "legacyOwner";
const oldDirection = "benzi.viewer.direction";

function backupKeys() {
  return new Set([...backedUpNames.map(prefKey), ...ruleKeys()]);
}

export function exportPreferences(): UiPreferences {
  activeLibrary();
  const entries: UiPreferences["entries"] = [];
  for (const key of backupKeys()) {
    const value = localStorage.getItem(key);
    if (value !== null) entries.push([key, value]);
  }
  return { entries };
}

type Changes = Map<string, string | null>;
function write(key: string, value: string | null) {
  if (value === null) localStorage.removeItem(key);
  else localStorage.setItem(key, value);
}

function apply(changes: Changes) {
  const previous: Changes = new Map();
  const rollback = () => {
    // 按写入的相反顺序回滚，避免先恢复大值导致配额再次超限。
    for (const [key, old] of [...previous].reverse()) write(key, old);
  };
  try {
    for (const [key, value] of changes) {
      const old = localStorage.getItem(key);
      if (old === value) continue;
      write(key, value);
      previous.set(key, old);
    }
  } catch (error) {
    rollback();
    throw error;
  }
  return rollback;
}

function restore(prefs: UiPreferences, uid: string) {
  if (activeLibrary().libraryUid !== uid)
    throw new Error("恢复目标与当前资料库不符");
  const keys = backupKeys();
  const legacy = new Map<string, string>();
  if (desktop().legacy)
    for (const name of backedUpNames)
      legacy.set(uiPrefix + name, prefKey(name));
  const incoming = new Map<string, string>();
  for (const entry of prefs.entries) {
    if (
      !Array.isArray(entry) ||
      entry.length !== 2 ||
      typeof entry[0] !== "string" ||
      typeof entry[1] !== "string"
    )
      throw new Error("备份偏好格式无效");
    const key = legacy.get(entry[0]) ?? entry[0];
    if (incoming.has(key) || !keys.has(key))
      throw new Error("备份含重复或非本库的偏好键");
    incoming.set(key, entry[1]);
  }
  const changes: Changes = new Map();
  for (const key of keys) if (!incoming.has(key)) changes.set(key, null);
  for (const [key, value] of incoming) changes.set(key, value);
  return changes;
}

export function importPreferences(prefs: UiPreferences, uid: string) {
  return apply(restore(prefs, uid));
}

// 只有宿主已核实的原位旧库才能认领旧字段。成功确认前保留所有旧值。
// 恢复包（包括空包）优先，禁止重置后重新读回旧筛选或主题。
function migrate(uid: string, changes: Changes) {
  const originals: Changes = new Map();
  if (!desktop().legacy || localStorage.getItem(migrated) !== null)
    return originals;
  for (const name of libraryNames) {
    const source = uiPrefix + name;
    const target = prefKey(name);
    const old = localStorage.getItem(source);
    if (old === null) continue;
    originals.set(source, old);
    if (!changes.has(target) && localStorage.getItem(target) === null)
      changes.set(target, old);
  }
  const old = localStorage.getItem(oldDirection);
  if (old !== null) {
    originals.set(oldDirection, old);
    const target = prefKey("reader.direction");
    if (
      (old === "rtl" || old === "ltr") &&
      !changes.has(target) &&
      localStorage.getItem(target) === null
    )
      changes.set(target, old);
  }
  changes.set(migrated, uid);
  return originals;
}

let timer: number | undefined;
function stopBackups() {
  window.clearInterval(timer);
  timer = undefined;
}

documentClosed.addEventListener("abort", stopBackups);

export async function startBackups() {
  const { context, fault } = desktop();
  if (!context || fault) return null;
  stopBackups();
  const status = await commands.backupStartup();
  // 宿主已核验并回到原库。首次偏好回执会触发自动备份调度，此时不能确认空包。
  if (status.failed)
    return "备份恢复失败，已保留原有数据。本次未启动自动备份，请检查日志后重试。";
  const { libraryUid } = activeLibrary();
  const changes =
    status.preferences === null
      ? new Map<string, string | null>()
      : restore(status.preferences, libraryUid);
  const originals = migrate(libraryUid, changes);
  const rollback = apply(changes);
  let initial: UiPreferences;
  try {
    // 恢复回执须字节语义与顺序均对应宿主原包，不能改成迁移后的本机键。
    initial = status.preferences ?? exportPreferences();
    await commands.backupPreferences(initial);
  } catch (error) {
    rollback();
    throw error;
  }
  for (const [key, old] of originals) {
    try {
      if (localStorage.getItem(key) === old) localStorage.removeItem(key);
    } catch {
      // 认领已完成。清理失败也不可重复导入。
    }
  }

  // localStorage 的同文档写入不会产生 storage 事件。串行回执防止旧偏好覆盖新值。
  let previous = JSON.stringify(initial);
  let pending = false;
  timer = window.setInterval(() => {
    if (pending || isFrozen()) return;
    try {
      const prefs = exportPreferences();
      const next = JSON.stringify(prefs);
      if (previous === next) return;
      pending = true;
      void trackWrite(commands.backupPreferences(prefs))
        .then(() => {
          previous = next;
        })
        .catch(() => {})
        .finally(() => {
          pending = false;
        });
    } catch {
      // 浏览器存储暂不可用时保留上一次成功的备份，下个周期再试。
    }
  }, 10000);
  return null;
}
