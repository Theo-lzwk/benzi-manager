import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, test, expect, vi } from "vitest";
import { sampleLibrary } from "../mocks/desktop";
import type { BackupSettings, BackupFile } from "../ipc";
import { BackupSettingsGroup } from "./BackupSettingsGroup";
import {
  importPreferences,
  exportPreferences,
  startBackups,
} from "./backupPreferences";

const defaults: BackupSettings = {
  directory: "synthetic/backups/manual",
  keep: 7,
  intervalDays: 0,
  thumbnails: false,
};
const libraryUid = "a".repeat(32);
afterEach(() => {
  cleanup();
  clearMocks();
  localStorage.clear();
  vi.restoreAllMocks();
});
function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

test("默认值、保存周期和保留份数、拒绝根目录内的备份位置", async () => {
  const invoke = vi.fn((name: string, payload?: unknown) => {
    if (name === "backup_settings") return defaults;
    if (name === "plugin:dialog|open") return "root/inside";
    if (name === "backup_configure") {
      const { args } = payload as { args: BackupSettings };
      if (args.directory === "root/inside")
        throw {
          code: "path_not_allowed",
          message: "路径错误",
          detail: null,
          retryable: false,
        };
      return args;
    }
  });
  mockIPC(invoke);
  render(<BackupSettingsGroup />);
  await screen.findByText(defaults.directory);
  const toggle = screen.getByRole("switch", { name: "包含缩略图库" });
  const days = screen.getByLabelText<HTMLSelectElement>("自动备份");
  const keep = screen.getByLabelText<HTMLInputElement>("保留份数");
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  expect(days.value).toBe("0");
  expect(keep.value).toBe("7");
  fireEvent.click(toggle);
  await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
  for (const value of ["1", "7", "0"]) {
    fireEvent.change(days, { target: { value } });
    await waitFor(() => expect(days.value).toBe(value));
  }
  fireEvent.change(keep, { target: { value: "3" } });
  fireEvent.blur(keep);
  await waitFor(() =>
    expect(screen.getByLabelText<HTMLInputElement>("保留份数").value).toBe("3"),
  );
  click("更改位置…");
  await screen.findByText("备份位置不能在资料库根目录内");
  expect(screen.getByText(defaults.directory)).toBeTruthy();
});

test("更改备份位置仅更新路径，不显示进度或保存提示", async () => {
  mockIPC((name, payload) => {
    if (name === "backup_settings") return defaults;
    if (name === "plugin:dialog|open") return "synthetic/new";
    if (name === "backup_configure")
      return (payload as { args: BackupSettings }).args;
  });
  render(<BackupSettingsGroup />);
  await screen.findByText(defaults.directory);
  click("更改位置…");
  expect(screen.queryByRole("progressbar")).toBeNull();
  await screen.findByText("synthetic/new");
  expect(screen.queryByRole("status")).toBeNull();
});

test("立即备份导出偏好、显示进度和文件，恢复前展示预览并要求确认", async () => {
  let finish!: (file: BackupFile) => void;
  const pending = new Promise<BackupFile>((resolve) => {
    finish = resolve;
  });
  const invoke = vi.fn((name: string, payload?: unknown) => {
    if (name === "backup_settings") return defaults;
    if (name === "backup_create") return pending;
    if (name === "plugin:dialog|open") return "sample.bzbak";
    if (name === "libraries_list")
      return {
        revision: "1",
        context: sampleLibrary,
        libraries: [{ ...sampleLibrary, appearance: { displayName: "甲库" } }],
      };
    if (name === "roots_list") return [];
    if (name === "partition_preview")
      return {
        token: "chosen",
        mode: "restore",
        name: null,
        targetUid: libraryUid,
        originalUid: libraryUid,
        originalVersion: 22,
        requiredBytes: "123",
        conflicts: [],
        impacts: [],
        retained: { works: "42", editions: "45", roots: ["甲"] },
        moved: null,
      };
    if (name === "partition_confirm") return { ticket: "approved" };
    if (name === "partition_restart")
      throw {
        code: "busy",
        message: "任务仍在进行",
        detail: null,
        retryable: true,
      };
    return payload;
  });
  localStorage.setItem("other", "ignored");
  localStorage.setItem(`benzi.ui.library.${libraryUid}.theme`, "dark");
  localStorage.setItem("benzi.ui.app.autoCheckUpdate", "true");
  localStorage.setItem(`benzi.ui.library.${"b".repeat(32)}.theme`, "ignored");
  mockIPC(invoke);
  render(<BackupSettingsGroup />);
  await screen.findByText("立即备份");
  click("立即备份");
  await screen.findByRole("progressbar");
  const preferences = {
    entries: [[`benzi.ui.library.${libraryUid}.theme`, "dark"]],
  };
  expect(invoke).toHaveBeenCalledWith("backup_create", { args: preferences });
  finish({ path: "sample.bzbak", bytes: 512 });
  await screen.findByText(/备份完成.*sample.bzbak.*<0.1 MB/);
  click("从备份恢复…");
  await screen.findByText(/42 部作品.*45 个版本/);
  expect(screen.getByText(/恢复前会先备份当前数据/)).toBeTruthy();
  expect(invoke.mock.calls.some(([name]) => name === "partition_confirm")).toBe(
    false,
  );
  click("确认并重启");
  await screen.findByText(/任务仍在进行/);
  expect(invoke.mock.calls.slice(-3)).toEqual([
    ["backup_preferences", { args: preferences }],
    [
      "partition_confirm",
      {
        args: {
          token: "chosen",
          confirmed: true,
          claimLegacy: false,
          targetUid: libraryUid,
          decisions: [],
        },
      },
    ],
    ["partition_restart", { args: { ticket: "approved" } }],
  ]);
});

test("启动恢复仅替换明确归属的偏好并在写回成功后确认", async () => {
  const preferences = { entries: [["benzi.ui.theme", "light"]] };
  const invoke = vi.fn((name: string) => {
    if (name === "backup_startup") return { preferences, failed: false };
    if (name === "local_import_status") return { libraryUid };
    return null;
  });
  mockIPC(invoke);
  vi.spyOn(window, "setInterval").mockReturnValue(1);
  localStorage.setItem("other", "keep");
  localStorage.setItem("benzi.ui.old", "unknown");
  localStorage.setItem(`benzi.ui.library.${libraryUid}.theme`, "remove");
  await startBackups();
  expect(exportPreferences()).toEqual({
    entries: [[`benzi.ui.library.${libraryUid}.theme`, "light"]],
  });
  expect(localStorage.getItem("other")).toBe("keep");
  expect(localStorage.getItem("benzi.ui.old")).toBe("unknown");
  expect(localStorage.getItem(`benzi.ui.library.${libraryUid}.theme`)).toBe(
    "light",
  );
  expect(invoke).toHaveBeenCalledWith("backup_preferences", {
    args: preferences,
  });
  expect(() =>
    importPreferences({ entries: [["other", "replace"]] }, libraryUid),
  ).toThrow();
});
