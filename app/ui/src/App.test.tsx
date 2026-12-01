import { invoke } from "@tauri-apps/api/core";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

afterEach(cleanup);

test("显示版本和 IPC 目录状态，并能来回切换主题", async () => {
  vi.mocked(invoke).mockResolvedValue({
    version: "9.9.9-test",
    data_dir: "テスト/数据",
    library: "テスト/汉化",
    library_readable: true,
  });

  render(<App />);

  expect(
    screen.getByRole("heading", { name: `本子管理器 v${__APP_VERSION__}` }),
  ).toBeTruthy();
  expect(
    await screen.findByRole("heading", { name: "本子管理器 v9.9.9-test" }),
  ).toBeTruthy();
  expect(await screen.findByText("テスト/数据")).toBeTruthy();
  expect(screen.getByText("✔ 可读")).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("app_info");

  const root = document.documentElement;
  expect(root.dataset.theme).toBe("dark");
  fireEvent.click(screen.getByRole("button", { name: "切换到浅色" }));
  expect(root.dataset.theme).toBe("light");
  fireEvent.click(screen.getByRole("button", { name: "切换到深色" }));
  expect(root.dataset.theme).toBe("dark");
});
