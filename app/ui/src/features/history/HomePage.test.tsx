import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";
import type { HistoryPage, WorkDetail } from "../../ipc";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
});
const title = "サンプル作品 00001";
function mount(count = 20) {
  const mock = createLibraryMock(count);
  const invoke = vi.fn(
    async (name: string, payload: Parameters<typeof mock>[1]) => {
      const result = await mock(name, payload);
      if (name === "ads_pages") return [1];
      if (name === "work_get") {
        const detail = result as WorkDetail;
        return {
          ...detail,
          editions: [
            ...detail.editions,
            { ...detail.editions[0], id: 2, relPath: "第二版" },
          ],
        };
      }
      if (name === "history_list" && count) {
        const entry = (result as HistoryPage).entries[0];
        return {
          entries: [
            ...Array.from({ length: 12 }, (_, i) => ({
              ...entry,
              sessionId: 13 - i,
              workId: 12 - i,
              endedAt: Date.now() - (12 - i) * 3600000,
            })),
            { ...entry, endedAt: Date.now() - 1000 },
          ],
          next: null,
        };
      }
      return result;
    },
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  return invoke;
}
test("启动在主页，最近看过去重后倒序且限两行，查看全部后侧键返回", async () => {
  mount();
  expect(
    screen.getByRole("button", { name: "主页" }).getAttribute("aria-current"),
  ).toBe("page");
  await screen.findByRole("button", { name: title });
  const cards = screen.getAllByRole("button", { name: /サンプル作品/ });
  expect(cards).toHaveLength(8);
  expect(cards.map((c) => c.getAttribute("aria-label")?.slice(-2))).toEqual([
    "01",
    "02",
    "03",
    "04",
    "05",
    "06",
    "07",
    "08",
  ]);
  expect(screen.getByText("读到 7 / 17 页 · 刚刚")).toBeTruthy();
  fireEvent.click(screen.getByText("查看全部"));
  expect(await screen.findByRole("heading", { name: "阅读历史" })).toBeTruthy();
  fireEvent.mouseDown(window, { button: 3 });
  expect(await screen.findByRole("heading", { name: "最近看过" })).toBeTruthy();
});
test("主页空状态前往资料库", async () => {
  mount(0);
  expect(await screen.findByText("还没有看过的作品")).toBeTruthy();
  fireEvent.click(screen.getByText("去资料库"));
  expect(await screen.findByText("添加你的第一个资料库文件夹")).toBeTruthy();
});
test("主页双击直接阅读", async () => {
  mount();
  fireEvent.doubleClick(await screen.findByRole("button", { name: title }));
  expect(await screen.findByRole("dialog", { name: "查看器" })).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "作品详情" })).toBeNull();
});
async function browse() {
  vi.stubGlobal("IntersectionObserver", undefined);
  const invoke = mount();
  fireEvent.click(await screen.findByRole("button", { name: title }));
  const dialog = within(
    await screen.findByRole("dialog", { name: "作品详情" }),
  );
  const select = await dialog.findByRole("combobox", { name: "翻看版本" });
  fireEvent.change(select, { target: { value: "2" } });
  const grid = document.querySelector(".browse-pages .comparison-pages")!;
  Object.defineProperties(grid, {
    clientWidth: { value: 192 },
    clientHeight: { value: 164 },
  });
  fireEvent.scroll(grid);
  expect(
    await dialog.findByRole("button", { name: "打开第 2 页 广告" }),
  ).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("edition_preview", {
    args: { editionId: 2 },
  });
  return { invoke, dialog, grid };
}
test("主页单击详情，翻看按版本懒加载并标记广告，点击指定页才阅读", async () => {
  const { invoke, dialog, grid } = await browse();
  expect(dialog.queryByRole("button", { name: "打开第 9 页" })).toBeNull();
  grid.scrollTop = 656;
  fireEvent.scroll(grid);
  expect(dialog.queryByRole("button", { name: "打开第 1 页" })).toBeNull();
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("edition_open");
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("progress_set");
  fireEvent.click(dialog.getByRole("button", { name: "打开第 9 页" }));
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect((await viewer.findByRole<HTMLInputElement>("slider")).value).toBe("8"); // 原始第 9 页，阅读进度不计隐藏的第 2 页。
  expect(invoke).toHaveBeenCalledWith("edition_open", {
    args: { editionId: 2 },
  });
});

test("直接点击广告页时阅读器显示该页", async () => {
  const { dialog } = await browse();
  fireEvent.click(dialog.getByRole("button", { name: "打开第 2 页 广告" }));
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect((await viewer.findByRole<HTMLInputElement>("slider")).value).toBe("2");
});
