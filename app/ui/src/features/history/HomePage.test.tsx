import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  waitFor,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { writeUiPref } from "../../state/uiPrefs";
import { App } from "../../App";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";
import {
  commands,
  type HistoryPage,
  type WorkDetail,
  type DesktopLibraries,
} from "../../ipc";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
});
const title = "サンプル作品 00001";
function mount(
  count = 20,
  ads: () => Promise<number[]> = async () => [1],
  missingIds: readonly number[] = [],
) {
  const mock = createLibraryMock(count);
  const invoke = vi.fn(
    async (name: string, payload: Parameters<typeof mock>[1]) => {
      const result = await mock(name, payload);
      if (name === "library_cards" && Array.isArray(result))
        return result.map((card) =>
          missingIds.includes(card.id) ? { ...card, status: "missing" } : card,
        );
      if (name === "ads_pages" || name === "ads_check") return [1];
      if (name === "ads_reasons")
        return (await ads()).map((page) => ({ page, reason: "qr" }));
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
test.each(["manga", "ebook"] as const)(
  "主页按库类型显示快捷入口与推荐占位（%s）",
  async (preset) => {
    const mock = createLibraryMock(8);
    const invoke = vi.fn(
      (name: string, payload?: Parameters<typeof mock>[1]) => {
        const result = mock(name, payload);
        if (name === "libraries_list") {
          const list = result as DesktopLibraries;
          list.libraries[0].appearance.preset = preset;
          return list;
        }
        return result;
      },
    );
    mockIPC(invoke, { shouldMockEvents: true });
    render(<App preview={previewCover} />);
    const home = within(screen.getByRole("region", { name: "主页" }));
    await home.findByRole("button", { name: title });
    if (preset === "manga") {
      await home.findByRole("heading", { name: "推荐队列" });
      expect(
        home.queryByRole("navigation", { name: "本库快捷入口" }),
      ).toBeNull();
      for (const name of ["继续阅读", "系列", "最近添加"])
        expect(home.queryByRole("button", { name })).toBeNull();
      expect(
        invoke.mock.calls.some(([name]) => name.includes("recommend")),
      ).toBe(false);
      fireEvent.click(screen.getByRole("button", { name: "系列" }));
      await screen.findByRole("heading", { name: "系列" });
    } else {
      for (const name of ["继续阅读", "作者", "分类", "最近添加"])
        expect(home.getByRole("button", { name })).toHaveProperty(
          "disabled",
          false,
        );
      expect(home.queryByRole("heading", { name: "推荐队列" })).toBeNull();
    }
  },
);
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
  expect(
    screen.getByText("读到 7 / 17 页 · 刚刚").matches(".recent-progress"),
  ).toBe(true);
  expect(cards[0].querySelector(".tile-title")).toBeTruthy();
  expect(cards[0].querySelector(".tile-meta .quick-trigger")).toBeTruthy();
  expect(cards[0].querySelector(".recent-progress")).toBeNull();
  fireEvent.click(screen.getByText("查看全部 ›"));
  expect(await screen.findByRole("heading", { name: "阅读历史" })).toBeTruthy();
  fireEvent.mouseDown(window, { button: 3 });
  expect(await screen.findByRole("heading", { name: "最近看过" })).toBeTruthy();
});
test("最近看过按偏好隐藏失效卡片", async () => {
  writeUiPref("hideMissing", "true");
  mount(20, undefined, [2]);
  await screen.findByRole("button", { name: title });
  expect(screen.getAllByRole("button", { name: /サンプル作品/ })).toHaveLength(
    7,
  );
  await act(async () => writeUiPref("hideMissing", "false"));
  expect(screen.getAllByRole("button", { name: /サンプル作品/ })).toHaveLength(
    8,
  );
});
test("最近卡片全部隐藏时仍保留查看历史的入口", async () => {
  writeUiPref("hideMissing", "true");
  mount(20, undefined, [1, 2, 3, 4, 5, 6, 7, 8]);
  expect(await screen.findByText("最近作品已按设置隐藏")).toBeTruthy();
  fireEvent.click(screen.getByText("查看全部 ›"));
  expect(await screen.findByRole("heading", { name: "阅读历史" })).toBeTruthy();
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
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
});
async function browse() {
  vi.stubGlobal("IntersectionObserver", undefined);
  const invoke = mount();
  fireEvent.click(await screen.findByRole("button", { name: title }));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const dialog = within(
    await screen.findByRole("region", { name: "作品详情" }),
  );
  const select = await dialog.findByRole("combobox", { name: "翻看版本" });
  fireEvent.change(select, { target: { value: "2" } });

  expect(
    await dialog.findByRole("button", { name: "打开第 2 页 广告" }),
  ).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("edition_preview", {
    args: { editionId: 2 },
  });
  return { invoke, dialog };
}
test("主页单击详情，翻看按版本懒加载并标记广告，点击指定页才阅读", async () => {
  const { invoke, dialog } = await browse();
  expect(
    dialog
      .getByRole("button", { name: "打开第 9 页" })
      .querySelector("img")
      ?.getAttribute("loading"),
  ).toBe("lazy");

  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("edition_open");
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("progress_set");
  fireEvent.click(dialog.getByRole("button", { name: "打开第 9 页" }));
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  const slider = await viewer.findByRole<HTMLInputElement>("slider");
  // 原始第 9 页，阅读进度不计隐藏的第 2 页；广告页列表异步到达，等它换算完。
  await waitFor(() => expect(slider.value).toBe("8"));
  expect(invoke).toHaveBeenCalledWith("edition_open", {
    args: { editionId: 2 },
  });
}, 20_000); // 翻看和阅读器都要挂载，全量并行跑时较慢。

test("直接点击广告页时阅读器显示该页", async () => {
  const { dialog } = await browse();
  fireEvent.click(dialog.getByRole("button", { name: "打开第 2 页 广告" }));
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect((await viewer.findByRole<HTMLInputElement>("slider")).value).toBe("2");
}, 20_000); // 翻看和阅读器都要挂载，全量并行跑时较慢。

test("离开主页后停止请求后续历史和卡片", async () => {
  const mock = createLibraryMock(20);
  let finish!: (page: HistoryPage) => void;
  const first = new Promise<HistoryPage>((resolve) => {
    finish = resolve;
  });
  const history = vi
    .fn()
    .mockReturnValueOnce(first)
    .mockResolvedValue({ entries: [], next: null });
  const cards = vi.fn();
  mockIPC(
    async (name, payload) => {
      if (name === "history_list") return history();
      if (name === "library_cards") cards();
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  const app = render(<App preview={previewCover} />);
  await waitFor(() => expect(history).toHaveBeenCalledTimes(1));
  app.unmount();
  await act(async () => {
    const page = (await mock("history_list", {})) as HistoryPage;
    finish({ entries: page.entries.slice(0, 1), next: { endedAt: 1, id: 1 } });
  });
  expect(history).toHaveBeenCalledTimes(1);
  expect(cards).not.toHaveBeenCalled();
});

test("广告列表未就绪时不能误开隐藏页，失败后可重试翻看", async () => {
  let fail!: (e: Error) => void;
  const pending = new Promise<number[]>((_, reject) => {
    fail = reject;
  });
  const invoke = mount(
    20,
    vi.fn().mockReturnValueOnce(pending).mockResolvedValue([1]),
  );
  fireEvent.click(await screen.findByRole("button", { name: title }));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  expect(await screen.findByText("正在读取广告页…")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /打开第/ })).toBeNull();
  const previews = invoke.mock.calls.filter(
    ([name]) => name === "edition_preview",
  ).length;

  fail(new Error("读取失败"));
  fireEvent.click(
    await screen.findByRole("button", { name: "重试读取广告页" }),
  );
  await waitFor(() =>
    expect(
      invoke.mock.calls.filter(([name]) => name === "edition_preview").length,
    ).toBeGreaterThan(previews),
  );
});

test("最近看过确认移到回收站后刷新卡片", async () => {
  const invoke = mount();
  fireEvent.contextMenu(await screen.findByRole("button", { name: title }));
  fireEvent.click(screen.getByRole("menuitem", { name: "移到回收站" }));
  const dialog = within(screen.getByRole("dialog", { name: "移到回收站" }));
  fireEvent.click(dialog.getByRole("button", { name: "移到回收站" }));
  await screen.findByText("已移到回收站");
  expect(invoke).toHaveBeenCalledWith("edition_trash", {
    args: { editionId: 1 },
  });
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: title })).toBeNull(),
  );
});

test("最近看过右键使用作品菜单并能打开详情页", async () => {
  mount();
  fireEvent.contextMenu(await screen.findByRole("button", { name: title }));
  expect(screen.getByRole("menu", { name: "作品操作" })).toBeTruthy();
  fireEvent.click(screen.getByRole("menuitem", { name: "作品详情" }));
  expect(await screen.findByRole("heading", { name: "作品详情" })).toBeTruthy();
});

test("侧栏收起时保留可访问名称，切换状态写入偏好", async () => {
  mount();
  await screen.findByRole("button", { name: title });
  fireEvent.click(screen.getByRole("button", { name: "收起侧栏" }));
  expect(localStorage.getItem("benzi.ui.sidebar.collapsed")).toBe("true");
  const sidebar = document.querySelector(".sidebar")!;
  expect(
    sidebar.querySelector(
      "[aria-expanded]:not(.remote-trigger):not(.status-trigger)",
    ),
  ).toBeNull();
  for (const item of sidebar.querySelectorAll("button")) {
    expect(item.getAttribute("aria-label")).toBeTruthy();
    if (item.classList.contains("status-trigger")) {
      expect(item.title).toBeTruthy();
    } else {
      expect(item.title).toBe(item.getAttribute("aria-label"));
    }
  }
  fireEvent.click(screen.getByRole("button", { name: "展开侧栏" }));
  expect(localStorage.getItem("benzi.ui.sidebar.collapsed")).toBe("false");
  expect(screen.getByRole("button", { name: "文件夹" })).toBeTruthy();
});

test("最近看过的旧评分请求完成时不关闭新卡片评分浮层", async () => {
  mount();
  let finish = () => {};
  const pending = new Promise<null>((resolve) => {
    finish = () => resolve(null);
  });
  const save = vi.spyOn(commands, "workSetRating").mockReturnValue(pending);
  const first = await screen.findByRole("button", { name: title });
  const second = await screen.findByRole("button", {
    name: "サンプル作品 00002",
  });
  fireEvent.click(within(first).getByRole("button", { name: "快捷评分" }));
  fireEvent.click(screen.getByRole("button", { name: "清除评分" }));
  expect(save).toHaveBeenCalledWith({ workId: 1, rating: null });
  fireEvent.click(within(second).getByRole("button", { name: "快捷评分" }));
  expect(
    within(second)
      .getByRole("button", { name: "快捷评分" })
      .getAttribute("aria-expanded"),
  ).toBe("true");
  await act(async () => finish());
  expect(screen.getByRole("group", { name: "快捷评分" })).toBeTruthy();
});
test("首页与资料库共用显示设置，Ctrl 滚轮分档且最近看过最多两行", async () => {
  mount();
  await screen.findByRole("button", { name: title });
  const home = screen.getByRole("region", { name: "主页" });
  fireEvent.click(within(home).getByRole("button", { name: "更多" }));
  const menu = within(screen.getByRole("dialog", { name: "更多" }));
  expect(menu.getByRole("switch", { name: "片假名终结者" })).toBeTruthy();
  fireEvent.click(menu.getByRole("switch", { name: /净化标题/ }));
  fireEvent.click(menu.getByLabelText("完整显示"));
  fireEvent.click(menu.getByLabelText("中（约 3×6）"));
  await waitFor(() =>
    expect(home.querySelectorAll(".cover-tile")).toHaveLength(12),
  );
  const wheel = (ctrlKey: boolean, deltaY: number) => {
    const event = new WheelEvent("wheel", {
      deltaY,
      cancelable: true,
      bubbles: true,
    });
    // happy-dom 的 WheelEvent 构造函数忽略 ctrlKey。
    Object.defineProperty(event, "ctrlKey", { value: ctrlKey });
    return fireEvent(home.closest(".home-scroll")!, event);
  };
  expect(wheel(false, -100)).toBe(true);
  expect(wheel(true, 100)).toBe(false);
  expect(menu.getByLabelText<HTMLInputElement>("小（约 4×8）").checked).toBe(
    true,
  );
  expect(wheel(true, 100)).toBe(false);
  expect(wheel(true, -100)).toBe(false);
  expect(menu.getByLabelText<HTMLInputElement>("中（约 3×6）").checked).toBe(
    true,
  );
  expect(wheel(true, -100)).toBe(false);
  expect(wheel(true, -100)).toBe(false);
  await waitFor(() =>
    expect(home.querySelectorAll(".cover-tile")).toHaveLength(10),
  );
  expect(home.querySelector(".cover-fit-contain")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(await screen.findByRole("button", { name: "更多" }));
  expect(screen.getByLabelText<HTMLInputElement>("大（约 2×5）").checked).toBe(
    true,
  );
  expect(screen.getByLabelText<HTMLInputElement>("完整显示").checked).toBe(
    true,
  );
});
