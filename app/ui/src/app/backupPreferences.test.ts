import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import type { UiPreferences } from "../ipc";
import { sampleDesktop, sampleLibrary } from "../mocks/desktop";
import { readUiPref, resetUiPrefs } from "../state/uiPrefs";
import {
  exportPreferences,
  importPreferences,
  startBackups,
} from "./backupPreferences";

const uid = "a".repeat(32);
const other = "b".repeat(32);
const theme = `benzi.ui.library.${uid}.theme`;
const query = `benzi.ui.library.${uid}.libraryQuery`;
const rule = `benzi.ui.ruleConfirm.${uid}.block.屏蔽`;
const view = `benzi.ui.library.${uid}.libraryView`;
const owner = "benzi.ui.legacyOwner";
const legacyTheme = "benzi.ui.theme";
const foreignTheme = `benzi.ui.library.${other}.theme`;
const globalKey = "benzi.ui.app.autoCheckUpdate";
const retained = [
  globalKey,
  foreignTheme,
  `benzi.ui.ruleConfirm.${other}.map.记住对照`,
  `benzi.ui.library.${uid}.unknown`,
  `benzi.ui.library.${uid}.edition.confirmDelete`,
  "other",
];

function seed() {
  for (const key of [
    ...retained,
    theme,
    rule,
    legacyTheme,
    "benzi.ui.libraryView",
  ])
    localStorage.setItem(key, "original");
}

function values() {
  return Object.fromEntries(
    Object.keys(localStorage).map((key) => [key, localStorage.getItem(key)]),
  );
}

function startup(preferences: UiPreferences | null, failAck = false) {
  const invoke = vi.fn((name: string, payload?: unknown) => {
    if (name === "backup_startup") return { preferences, failed: false };
    if (name === "local_import_status") return { libraryUid: uid };
    if (name === "backup_preferences" && failAck) throw new Error("ack");
    return payload;
  });
  mockIPC(invoke);
  return invoke;
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  clearMocks();
  localStorage.clear();
});

test("原库首次启动收到空包，完成认领但不重新带回旧记录", async () => {
  vi.useFakeTimers();
  seed();
  const previous = values();
  const invoke = startup({ entries: [] });
  await startBackups();
  delete previous[theme];
  delete previous[rule];
  delete previous[legacyTheme];
  delete previous["benzi.ui.libraryView"];
  previous[owner] = uid;
  expect(values()).toEqual(previous);
  expect(invoke).toHaveBeenCalledWith("backup_preferences", {
    args: { entries: [] },
  });
});

test("三类免删除确认只由原库认领，不入包、不影响新库的默认或重置", async () => {
  vi.useFakeTimers();
  const names = [
    "edition.confirmDelete",
    "ads.confirmDelete",
    "duplicates.confirmDelete",
  ] as const;
  for (const name of names) localStorage.setItem("benzi.ui." + name, "false");
  const invoke = startup(null);
  vi.resetModules();
  const { bindDesktop, retireDesktop } = await import("../ipc/desktop");
  bindDesktop({
    ...sampleDesktop,
    context: { ...sampleLibrary, libraryUid: other, selectionEpoch: "2" },
    legacy: false,
  });
  const managed = await import("../state/uiPrefs");
  const backups = await import("./backupPreferences");
  await backups.startBackups();
  expect(localStorage.getItem(owner)).toBeNull();
  for (const name of names) {
    expect(localStorage.getItem("benzi.ui." + name)).toBe("false");
    expect(managed.readUiPref(name)).toBe("true");
  }
  await startBackups();
  expect(localStorage.getItem(owner)).toBe(uid);
  expect(invoke).toHaveBeenLastCalledWith("backup_preferences", {
    args: { entries: [] },
  });
  for (const name of names) {
    expect(localStorage.getItem("benzi.ui." + name)).toBeNull();
    expect(readUiPref(name)).toBe("false");
    expect(managed.readUiPref(name)).toBe("true");
    managed.writeUiPref(name, "false");
    for (const key of ["benzi.ui." + name, `benzi.ui.library.${uid}.${name}`])
      expect(() =>
        importPreferences({ entries: [[key, "false"]] }, uid),
      ).toThrow();
  }
  expect(backups.exportPreferences()).toEqual({ entries: [] });
  managed.resetUiPrefs();
  for (const name of names) {
    expect(managed.readUiPref(name)).toBe("true");
    expect(readUiPref(name)).toBe("false");
  }
  resetUiPrefs();
  for (const name of names) expect(readUiPref(name)).toBe("true");
  retireDesktop();
});

test("修改分类的免确认只随本库导出、恢复和重置", () => {
  const key = `benzi.ui.ruleConfirm.${uid}.map.修改分类`;
  const foreign = `benzi.ui.ruleConfirm.${other}.map.修改分类`;
  localStorage.setItem(key, "true");
  localStorage.setItem(foreign, "true");
  const prefs = exportPreferences();
  expect(prefs.entries).toEqual([[key, "true"]]);
  resetUiPrefs();
  expect(localStorage.getItem(key)).toBeNull();
  expect(localStorage.getItem(foreign)).toBe("true");
  importPreferences(prefs, uid);
  expect(localStorage.getItem(key)).toBe("true");
});

test("旧包只覆盖给定项，保留未提供的旧键及其他库的同名偏好", () => {
  seed();
  importPreferences(
    {
      entries: [
        [legacyTheme, "light"],
        [query, "{}"],
      ],
    },
    uid,
  );
  expect(localStorage.getItem(legacyTheme)).toBe("original");
  expect(localStorage.getItem(theme)).toBe("light");
  expect(localStorage.getItem(query)).toBe("{}");
  expect(localStorage.getItem("benzi.ui.libraryView")).toBe("original");
  expect(localStorage.getItem(rule)).toBeNull();
  for (const key of retained)
    expect(localStorage.getItem(key)).toBe("original");
});

test("错误归属、全局、未知或重复键在写入前整包拒绝，不向宿主确认", async () => {
  seed();
  const previous = values();
  for (const key of [...retained, theme, legacyTheme]) {
    const invoke = startup({
      entries: [
        [theme, "light"],
        [key, "bad"],
      ],
    });
    await expect(startBackups()).rejects.toThrow();
    expect(values()).toEqual(previous);
    expect(
      invoke.mock.calls.some(([name]) => name === "backup_preferences"),
    ).toBe(false);
  }
  expect(() => importPreferences({ entries: [] }, "")).toThrow();
  expect(values()).toEqual(previous);
});

test("存储中途失败，恢复已覆盖和已删除的项并移除新增项", async () => {
  seed();
  const previous = values();
  const invoke = startup({
    entries: [
      [view, "list"],
      [query, "new"],
      [theme, "fail"],
    ],
  });
  const original = localStorage;
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => original.getItem(key),
    removeItem: (key: string) => original.removeItem(key),
    setItem(key: string, value: string) {
      if (value === "fail") throw new Error("quota");
      original.setItem(key, value);
    },
  });
  await expect(startBackups()).rejects.toThrow("quota");
  vi.unstubAllGlobals();
  expect(values()).toEqual(previous);
  expect(
    invoke.mock.calls.some(([name]) => name === "backup_preferences"),
  ).toBe(false);
});

test("确认写回失败回滚且不启动轮询", async () => {
  seed();
  const previous = values();
  startup(
    {
      entries: [
        [query, "new"],
        [legacyTheme, "light"],
      ],
    },
    true,
  );
  const timer = vi.spyOn(window, "setInterval");
  await expect(startBackups()).rejects.toBeDefined();
  expect(values()).toEqual(previous);
  expect(timer).not.toHaveBeenCalled();
});

test("手动导出和定时同步沿用一次核验的 UID，不发送全局与外库设置", async () => {
  vi.useFakeTimers();
  seed();
  const invoke = startup(null);
  await startBackups();
  expect(
    exportPreferences()
      .entries.map(([key]) => key)
      .sort(),
  ).toEqual([theme, rule, view].sort());
  localStorage.setItem(globalKey, "changed");
  localStorage.setItem(foreignTheme, "changed");
  await vi.advanceTimersByTimeAsync(10000);
  expect(
    invoke.mock.calls.filter(([name]) => name === "backup_preferences"),
  ).toHaveLength(1);
  localStorage.setItem(query, "new");
  await vi.advanceTimersByTimeAsync(10000);
  expect(invoke).toHaveBeenLastCalledWith("backup_preferences", {
    args: exportPreferences(),
  });
  expect(
    invoke.mock.calls.filter(([name]) => name === "local_import_status"),
  ).toHaveLength(0);
});

test("已选库的备份入口缺失或异常均向主入口报告，不启动轮询", async () => {
  seed();
  const previous = values();
  const timer = vi.spyOn(window, "setInterval");
  let code = "not_found";
  const invoke = vi.fn(() => {
    throw { code, message: "unavailable", detail: null, retryable: false };
  });
  mockIPC(invoke);
  await expect(startBackups()).rejects.toMatchObject({ code });
  expect(invoke).toHaveBeenCalledTimes(1);
  code = "database";
  await expect(startBackups()).rejects.toMatchObject({ code });
  expect(values()).toEqual(previous);
  expect(timer).not.toHaveBeenCalled();
});

test("恢复失败但原库已验证时只提醒，不确认空包、轮询或认领旧键", async () => {
  seed();
  const original = values();
  const invoke = vi.fn(() => ({ failed: true, preferences: null }));
  mockIPC(invoke);
  const timer = vi.spyOn(window, "setInterval");
  expect(await startBackups()).toContain("备份恢复失败");
  expect(invoke).toHaveBeenCalledExactlyOnceWith("backup_startup", {});
  expect(values()).toEqual(original);
  expect(timer).not.toHaveBeenCalled();
});

test.each([
  ["rtl", null, "rtl"],
  ["rtl", "ltr", "ltr"],
  ["invalid", null, "ltr"],
] as const)(
  "旧阅读方向 %s 仅首次迁移，当前值 %s 优先",
  async (old, current, expected) => {
    vi.useFakeTimers();
    startup(null);
    localStorage.setItem("benzi.viewer.direction", old);
    if (current) localStorage.setItem("benzi.ui.reader.direction", current);
    await startBackups();
    expect(readUiPref("reader.direction")).toBe(expected);
    expect(localStorage.getItem("benzi.viewer.direction")).toBeNull();
    expect(localStorage.getItem("benzi.ui.reader.direction")).toBeNull();
    expect(localStorage.getItem(owner)).toBe(uid);
    resetUiPrefs();
    localStorage.setItem("benzi.viewer.direction", "rtl");
    await startBackups();
    expect(readUiPref("reader.direction")).toBe("ltr");
  },
);

test("首次认领只迁移白名单，确认失败不丢旧值，重试后不导出路径和授权", async () => {
  vi.useFakeTimers();
  localStorage.setItem(legacyTheme, "light");
  localStorage.setItem("benzi.ui.reader.copyDir", "synthetic");
  localStorage.setItem("benzi.ui.display.katakanaGloss", "true");
  localStorage.setItem(globalKey, "false");
  const original = values();
  startup(null, true);
  await expect(startBackups()).rejects.toBeDefined();
  expect(values()).toEqual(original);
  const invoke = startup(null);
  await startBackups();
  expect(localStorage.getItem(legacyTheme)).toBeNull();
  expect(localStorage.getItem(globalKey)).toBe("false");
  expect(localStorage.getItem(`benzi.ui.library.${uid}.reader.copyDir`)).toBe(
    "synthetic",
  );
  expect(readUiPref("display.katakanaGloss")).toBe("true");
  expect(invoke).toHaveBeenLastCalledWith("backup_preferences", {
    args: { entries: [[theme, "light"]] },
  });
});

test("旧包按原顺序回执，后续只发带库身份的新键", async () => {
  vi.useFakeTimers();
  const preferences: UiPreferences = {
    entries: [
      ["benzi.ui.libraryView", "list"],
      [legacyTheme, "light"],
    ],
  };
  const invoke = startup(preferences);
  await startBackups();
  expect(invoke).toHaveBeenLastCalledWith("backup_preferences", {
    args: preferences,
  });
  expect(readUiPref("theme")).toBe("light");
  expect(localStorage.getItem(view)).toBe("list");
  await vi.advanceTimersByTimeAsync(10000);
  expect(invoke).toHaveBeenLastCalledWith("backup_preferences", {
    args: {
      entries: [
        [theme, "light"],
        [view, "list"],
      ],
    },
  });
});
