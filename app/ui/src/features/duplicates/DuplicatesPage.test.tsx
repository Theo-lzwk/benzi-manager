import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { LibraryStore } from "../../state/libraryStore";
import { App } from "../../App";
import { EVENTS, type DuplicateGroup } from "../../ipc";
import { emitMockEvent } from "../../ipc/mockEvents";
import { samplePrefix } from "../../mocks/desktop";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";
let lifetime: AbortController;
async function mount(count = 6, fail?: string) {
  lifetime = new AbortController();
  const mock = createLibraryMock(count, lifetime.signal);
  let third = fail === "triple";
  const invoke = vi.fn(async (...args: Parameters<typeof mock>) => {
    if (args[0] === fail)
      throw {
        code: "busy",
        message: "文件被占用",
        detail: null,
        retryable: true,
      };
    if (third && args[0] === "edition_trash") {
      third = false;
      return null;
    }
    const result = await mock(...args);
    if (third && args[0] === "duplicates_list") {
      const group = (result as DuplicateGroup[])[0];
      group.members.push({
        ...group.members[0],
        editionId: 7,
        title: "合成第三版",
      });
      group.memberIds.push(7);
    }
    if (
      args[0] === "edition_preview" &&
      fail === "second" &&
      (result as { editionId: number }).editionId === 2
    )
      throw {
        code: "root_offline",
        message: "根目录离线",
        detail: null,
        retryable: true,
      };
    if (args[0] === "edition_preview")
      return { ...(result as object), pageCount: 300 };
    return result;
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  fireEvent.click(
    await screen.findByRole("button", {
      name: count ? /重复作品\s*3/ : "重复作品",
    }),
  );
  await screen.findByRole("tab", {
    name: count ? "完全相同（1）" : "完全相同（0）",
  });
  return invoke;
}
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  lifetime.abort();
  cleanup();
  clearMocks();
  localStorage.clear();
});
test("切换为减少动态效果时停止旋转，仍可刷新重复作品", async () => {
  const preference = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", () => preference);
  const invoke = await mount();
  const refresh = screen.getByRole("button", { name: "刷新" });

  fireEvent.click(refresh);
  expect(refresh.dataset.spinning).toBe("true");
  act(() => {
    preference.matches = true;
    preference.dispatchEvent(
      Object.assign(new Event("change"), { matches: true }),
    );
  });
  expect(refresh.dataset.spinning).toBe("false");

  invoke.mockClear();
  fireEvent.click(refresh);
  expect(refresh.dataset.spinning).toBe("false");
  await waitFor(() =>
    expect(invoke.mock.calls.some(([name]) => name === "duplicates_list")).toBe(
      true,
    ),
  );
});

test("刷新图标重新加载重复作品", async () => {
  const invoke = await mount();
  expect(screen.getByRole("button", { name: "刷新" }).title).toBe("刷新");
  expect(
    screen.getByRole("button", { name: "刷新" }).querySelector("svg")?.dataset
      .icon,
  ).toBe("refresh");

  invoke.mockClear();
  const refresh = screen.getByRole("button", { name: "刷新" });
  fireEvent.click(refresh);
  expect(refresh.dataset.spinning).toBe("true");
  const firstIcon = refresh.querySelector("svg");
  fireEvent.click(refresh);
  expect(refresh.querySelector("svg")).not.toBe(firstIcon);
  expect(refresh.dataset.spinning).toBe("true");
  fireEvent.animationEnd(refresh.querySelector("svg")!);
  expect(refresh.dataset.spinning).toBe("false");
  await waitFor(() =>
    expect(invoke.mock.calls.some(([name]) => name === "duplicates_list")).toBe(
      true,
    ),
  );
});
test("分类、建议、忽略和撤销更新待处理数", async () => {
  const invoke = await mount();
  expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual([
    "完全相同（1）",
    "同一作品的多个版本（1）",
    "疑似重复（1）",
  ]);
  fireEvent.click(screen.getByRole("tab", { name: "疑似重复（1）" }));
  expect(screen.getAllByText("建议保留")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "不是重复" }).title).toBe(
    "不是重复",
  );
  expect(
    screen.getByRole("button", { name: "不是重复" }).querySelector("svg")
      ?.dataset.icon,
  ).toBe("close");
  fireEvent.click(screen.getByRole("button", { name: "不是重复" }));
  await screen.findByText("已忽略（1）");
  expect(invoke).toHaveBeenCalledWith("duplicates_ignore", {
    args: { kind: "suspected", key: "suspected", members: [5, 6] },
  });
  expect(screen.getByRole("button", { name: /重复作品\s*2/ })).toBeTruthy();
  fireEvent.click(screen.getByText("已忽略（1）"));
  expect(screen.getByRole("button", { name: "撤销忽略" }).title).toBe(
    "撤销忽略",
  );
  expect(
    screen.getByRole("button", { name: "撤销忽略" }).querySelector("svg")
      ?.dataset.icon,
  ).toBe("rotate");
  fireEvent.click(screen.getByRole("button", { name: "撤销忽略" }));
  await screen.findByText("疑似重复（1）");
  expect(invoke).toHaveBeenCalledWith("duplicates_unignore", {
    args: { kind: "suspected", key: "suspected", members: [5, 6] },
  });
});
test("打开位置与详情对应所选版本", async () => {
  const invoke = await mount();
  expect(
    screen.getAllByRole("button", { name: "在资源管理器中显示" })[1].title,
  ).toBe("在资源管理器中显示");
  expect(
    screen
      .getAllByRole("button", { name: "在资源管理器中显示" })[1]
      .querySelector("svg")?.dataset.icon,
  ).toBe("folder");
  expect(screen.getAllByRole("button", { name: "删除" })[0].title).toBe("删除");
  expect(
    screen.getAllByRole("button", { name: "删除" })[0].querySelector("svg")
      ?.dataset.icon,
  ).toBe("trash");
  fireEvent.click(
    screen.getAllByRole("button", { name: "在资源管理器中显示" })[1],
  );
  fireEvent.click(screen.getAllByText("详情")[1]);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("work_get", { args: { workId: 2 } }),
  );
  expect(invoke).toHaveBeenCalledWith("edition_reveal", {
    args: { editionId: 2 },
  });
});
test("封面首次加载失败后在该版本就绪时重试", async () => {
  await mount();
  const member = screen.getAllByText("阅读")[0].closest(".duplicate-member")!;
  fireEvent.error(member.querySelector("img")!);
  expect(member.querySelector("img")).toBeNull();
  await act(() =>
    emitMockEvent(EVENTS.thumbReady, { items: [{ editionId: 1, rev: "2a" }] }),
  );
  expect(member.querySelector("img")).not.toBeNull();
});

test("阅读所选版本", async () => {
  const invoke = await mount();
  fireEvent.click(screen.getAllByText("阅读")[1]);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("pages_info", {
      args: { editionId: 2, page: 0 },
    }),
  );
});
test("没有重复组时不显示侧栏数字", async () => {
  await mount(0);
  await screen.findByText("暂无重复作品");
  expect(
    screen
      .getByRole("button", { name: "重复作品" })
      .querySelector(".sidebar-count"),
  ).toBeNull();
});

test("对比入口、版本信息、虚拟页面、同步滚动与三种返回方式", async () => {
  const invoke = await mount();
  const visibility = new Map<Element, (visible: boolean) => void>();
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(
        private callback: (entries: { isIntersecting: boolean }[]) => void,
      ) {}
      observe(el: Element) {
        visibility.set(el, (visible) =>
          this.callback([{ isIntersecting: visible }]),
        );
      }
      disconnect() {}
    },
  );
  const list = document.querySelector<HTMLElement>(".duplicates-page")!;
  expect(
    list.querySelectorAll(".duplicate-member > .duplicate-cover"),
  ).toHaveLength(2);
  list.scrollTop = 102;
  fireEvent.click(screen.getByText("对比"));
  const view = within(screen.getByRole("region", { name: "版本对比" }));
  expect(
    document.querySelectorAll(
      ".comparison .duplicate-member > .duplicate-cover",
    ),
  ).toHaveLength(2);
  expect(view.getAllByText("建议保留")).toHaveLength(1);
  expect(view.getAllByText(/中文.*无修正/)).toHaveLength(2);
  expect(view.getAllByText(/加入于/)).toHaveLength(2);
  expect(view.getAllByText("阅读")).toHaveLength(2);
  expect(
    view.getAllByRole("button", { name: "在资源管理器中显示" }),
  ).toHaveLength(2);
  await waitFor(() =>
    expect(document.querySelectorAll(".comparison-grid")).toHaveLength(2),
  );
  expect(invoke).toHaveBeenCalledWith("edition_preview", {
    args: { editionId: 2 },
  });
  const [a, b] = Array.from(
    document.querySelectorAll<HTMLElement>(".comparison-pages"),
  );
  for (const el of [a, b])
    Object.defineProperties(el, {
      clientHeight: { value: 200 },
      clientWidth: { value: 250 },
      scrollHeight: { value: el === a ? 30200 : 15200 },
    });
  fireEvent.scroll(a);
  expect(a.querySelector("img")).toBeNull();
  act(() => visibility.get(a)!(true));
  const first = a.querySelector("img")!;
  expect(first.hasAttribute("src")).toBe(true);
  expect(a.querySelectorAll("img")).toHaveLength(4);
  a.scrollTop = 15000;
  fireEvent.scroll(a);
  expect(b.scrollTop).toBe(7500);
  act(() => visibility.get(a)!(false));
  expect(a.querySelector("img")).toBeNull();
  act(() => visibility.get(a)!(true));
  expect(first.hasAttribute("src")).toBe(false);
  expect(a.querySelectorAll("img").length).toBeLessThan(10);
  fireEvent.click(view.getByText("同步滚动"));
  a.scrollTop = 3000;
  fireEvent.scroll(a);
  expect(b.scrollTop).toBe(7500);
  const sizes = view.getByRole("group", { name: "缩略图大小" });
  expect(
    Array.from(sizes.querySelectorAll("svg"), (svg) => svg.dataset.icon),
  ).toEqual(["gridSmall", "gridMedium", "gridLarge"]);
  fireEvent.click(view.getByRole("button", { name: "大缩略图" }));
  fireEvent.keyDown(window, { key: "Escape" });
  expect(list.hidden).toBe(false);
  expect(list.scrollTop).toBe(102);
  fireEvent.click(document.querySelector(".duplicate-group")!);
  expect(
    screen
      .getByRole("button", { name: "大缩略图" })
      .getAttribute("aria-pressed"),
  ).toBe("true");
  fireEvent.mouseDown(window, { button: 3 });
  expect(list.hidden).toBe(false);
  fireEvent.click(screen.getByText("对比"));
  expect(screen.getByRole("button", { name: "返回" }).title).toBe("返回");
  expect(
    screen.getByRole("button", { name: "返回" }).querySelector("svg")?.dataset
      .icon,
  ).toBe("previous");
  fireEvent.click(screen.getByRole("button", { name: "返回" }));
  expect(list.hidden).toBe(false);
});
test("离线列独立提示", async () => {
  await mount(6, "second");
  fireEvent.click(screen.getByText("对比"));
  await screen.findByText("根目录离线");
  expect(document.querySelectorAll(".comparison-grid")).toHaveLength(1);
});
test("取消不删除，确认后自动返回，跳过确认可在设置中恢复", async () => {
  const invoke = await mount();
  const invalidate = vi.spyOn(LibraryStore.prototype, "invalidate");
  fireEvent.click(screen.getAllByRole("button", { name: "删除" })[0]);
  const dialog = within(screen.getByRole("dialog"));
  dialog.getByRole("heading", { name: "删除重复作品" });
  dialog.getByText(/MB · \d+ 页/);
  expect(dialog.getAllByRole("button").map((b) => b.textContent)).toEqual([
    "取消",
    "移到回收站",
  ]);
  dialog.getByText(/文件会移到 Windows 回收站，可以在回收站里还原/);
  fireEvent.click(dialog.getByText("以后不再询问"));
  fireEvent.click(dialog.getByText("取消"));
  expect(invoke.mock.calls.some((c) => c[0] === "edition_trash")).toBe(false);
  fireEvent.click(screen.getByText("对比"));
  fireEvent.click(screen.getAllByRole("button", { name: "删除" })[0]);
  fireEvent.click(screen.getByText("以后不再询问"));
  fireEvent.click(screen.getByText("移到回收站"));
  await screen.findByText("已移到回收站");
  await screen.findByRole("button", { name: /重复作品\s*2/ });
  expect(invalidate).toHaveBeenCalledWith(
    expect.objectContaining({ updated: [1] }),
  );
  expect(screen.queryByRole("button", { name: "返回" })).toBeNull();
  expect(screen.getByText("完全相同（0）")).toBeTruthy();
  expect(localStorage.getItem(samplePrefix + "duplicates.confirmDelete")).toBe(
    "false",
  );
  expect(invoke).toHaveBeenCalledWith("edition_trash", {
    args: { editionId: 1 },
  });
  fireEvent.click(screen.getByText("同一作品的多个版本（1）"));
  fireEvent.click(screen.getAllByRole("button", { name: "删除" })[0]);
  await screen.findByText("同一作品的多个版本（0）");
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  fireEvent.click(
    await screen.findByRole("switch", { name: "删除重复作品前确认" }),
  );
  expect(localStorage.getItem(samplePrefix + "duplicates.confirmDelete")).toBe(
    "true",
  );
});
test("删除失败不改列表或偏好", async () => {
  await mount(6, "edition_trash");
  fireEvent.click(screen.getAllByRole("button", { name: "删除" })[0]);
  fireEvent.click(screen.getByText("以后不再询问"));
  fireEvent.click(screen.getByText("移到回收站"));
  await screen.findByText("文件被占用");
  expect(screen.getAllByRole("button", { name: "删除" })).toHaveLength(2);
  expect(
    localStorage.getItem(samplePrefix + "duplicates.confirmDelete"),
  ).not.toBe("false");
});

test("三个版本回收一个后继续对比剩下两列", async () => {
  const invoke = await mount(7, "triple");
  fireEvent.click(screen.getByText("对比"));
  const view = within(screen.getByRole("region", { name: "版本对比" }));
  expect(view.getAllByRole("button", { name: "删除" })).toHaveLength(3);
  fireEvent.click(view.getAllByRole("button", { name: "删除" })[2]);
  fireEvent.click(screen.getByText("移到回收站"));
  await screen.findByText("已移到回收站");
  expect(invoke).toHaveBeenCalledWith("edition_trash", {
    args: { editionId: 7 },
  });
  expect(view.getAllByRole("button", { name: "删除" })).toHaveLength(2);
  expect(view.queryByText("合成第三版")).toBeNull();
});
