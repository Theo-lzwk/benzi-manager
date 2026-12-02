import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "./App";
import type { AppInfo } from "./ipc";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("显示版本和 IPC 目录状态，并能来回切换主题", async () => {
  const info: AppInfo = {
    version: "9.9.9-test",
    dataDir: "テスト/数据",
    library: "テスト/汉化",
    libraryReadable: true,
    schemaVersion: 0,
  };
  const appInfo = vi.fn((command: string) => {
    expect(command).toBe("app_info");
    return info;
  });
  mockIPC(appInfo);

  render(<App />);

  expect(
    screen.getByRole("heading", { name: `本子管理器 v${__APP_VERSION__}` }),
  ).toBeTruthy();
  expect(
    await screen.findByRole("heading", { name: "本子管理器 v9.9.9-test" }),
  ).toBeTruthy();
  expect(await screen.findByText(info.dataDir)).toBeTruthy();
  expect(screen.getByText("✔ 可读")).toBeTruthy();
  expect(appInfo).toHaveBeenCalledExactlyOnceWith("app_info", {});

  const root = document.documentElement;
  expect(root.dataset.theme).toBe("dark");
  fireEvent.click(screen.getByRole("button", { name: "切换到浅色" }));
  expect(root.dataset.theme).toBe("light");
  fireEvent.click(screen.getByRole("button", { name: "切换到深色" }));
  expect(root.dataset.theme).toBe("dark");
});
