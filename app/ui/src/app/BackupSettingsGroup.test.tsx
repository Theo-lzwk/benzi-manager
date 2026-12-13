import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, test, expect, vi } from "vitest";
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
    if (name === "backup_preview")
      return {
        createdAt: "2026-01-01",
        version: "0.2.0",
        works: 42,
        token: "chosen",
      };
    return payload;
  });
  localStorage.setItem("other", "ignored");
  localStorage.setItem("benzi.ui.theme", "dark");
  mockIPC(invoke);
  render(<BackupSettingsGroup />);
  await screen.findByText("立即备份");
  click("立即备份");
  await screen.findByRole("progressbar");
  const preferences = { entries: [["benzi.ui.theme", "dark"]] };
  expect(invoke).toHaveBeenCalledWith("backup_create", { args: preferences });
  finish({ path: "sample.bzbak", bytes: 512 });
  await screen.findByText(/备份完成.*sample.bzbak.*<0.1 MB/);
  click("从备份恢复…");
  await screen.findByText(
    /2026-01-01.*0.2.0.*42 部作品.*恢复后程序会重启。恢复前会先把当前数据备份一次。/,
  );
  expect(invoke.mock.calls.some(([name]) => name === "backup_restore")).toBe(
    false,
  );
  click("确认恢复");
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("backup_restore", {
      args: { token: "chosen", preferences },
    }),
  );
});

test("启动恢复仅替换界面偏好并在写回成功后确认", async () => {
  const preferences = { entries: [["benzi.ui.theme", "light"]] };
  const invoke = vi.fn((name: string) =>
    name === "backup_startup" ? { preferences, failed: false } : null,
  );
  mockIPC(invoke);
  vi.spyOn(window, "setInterval").mockReturnValue(1);
  localStorage.setItem("other", "keep");
  localStorage.setItem("benzi.ui.old", "remove");
  await startBackups();
  expect(exportPreferences()).toEqual(preferences);
  expect(localStorage.getItem("other")).toBe("keep");
  expect(invoke).toHaveBeenCalledWith("backup_preferences", {
    args: preferences,
  });
  expect(() =>
    importPreferences({ entries: [["other", "replace"]] }),
  ).toThrow();
});
