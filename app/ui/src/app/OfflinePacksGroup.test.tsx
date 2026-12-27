import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { createLibraryMock } from "../mocks/libraryMock";
import { OfflinePacksGroup } from "./OfflinePacksGroup";
afterEach(() => {
  cleanup();
  clearMocks();
});
test("本地导入、更新失败保留旧状态，确认后才卸载", async () => {
  const mock = createLibraryMock(0);
  const calls: string[] = [];
  mockIPC((name, args) => {
    if (name === "offline_packs_import") {
      expect(args).toMatchObject({
        args: { packId: "offline_eh", path: "example.json" },
      });
      if (calls.includes(name))
        throw {
          code: "corrupt_file",
          message: "数据包损坏",
          detail: null,
          retryable: false,
        };
    }
    calls.push(name);
    if (name === "plugin:dialog|open") return "example.json";
    return mock(name, args);
  });
  render(<OfflinePacksGroup />);
  const toggle = screen.getByRole("button", { name: /离线作品数据包/ });
  if (toggle.getAttribute("aria-expanded") === "false") fireEvent.click(toggle);
  await screen.findByText("未安装");
  const click = async (name: string) =>
    fireEvent.click(await screen.findByRole("button", { name }));
  await click("导入数据包…");
  await screen.findByText(/已安装.*v1.*2 条作品/);
  expect(calls).toContain("plugin:dialog|open");
  await click("更新数据包…");
  await screen.findByText("数据包损坏");
  expect(screen.getByText(/已安装.*v1/)).toBeTruthy();
  await click("卸载数据包");
  await screen.findByText(/已经确认的作品 Tag 会保留/);
  expect(calls).not.toContain("offline_packs_uninstall");
  await click("确认卸载");
  await waitFor(() => expect(calls).toContain("offline_packs_uninstall"));
  await screen.findByText("未安装");
});
