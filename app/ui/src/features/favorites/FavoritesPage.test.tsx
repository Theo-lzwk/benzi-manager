import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
  waitFor,
  act,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { createLibraryMock } from "../../mocks/libraryMock";
import { type FavoriteDto } from "../../ipc";
import { FavoritesPage } from "./FavoritesPage";

const lifetime = new AbortController();
afterEach(() => {
  cleanup();
  clearMocks();
  lifetime.abort();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
});

test("从侧栏收藏打开指定页，收藏菜单返回收藏页", async () => {
  const mock = createLibraryMock(3, lifetime.signal);
  const invoke = vi.fn(mock);
  mockIPC(invoke, { shouldMockEvents: true });
  vi.spyOn(HTMLImageElement.prototype, "decode").mockResolvedValue(undefined);
  render(<App />);
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  const favorites = nav.getByRole("button", { name: "收藏" });
  const links = nav.getAllByRole("button");
  const order = ["主页", "资料库", "阅读历史", "系列", "合集", "收藏"].map(
    (name) => links.indexOf(nav.getByRole("button", { name })),
  );
  expect(order).toEqual([...order].sort((a, b) => a - b));
  fireEvent.click(favorites);
  fireEvent.click(
    await screen.findByRole("button", { name: /00001.*第 7 页/ }),
  );
  const reader = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect(await reader.findByText("[7/17]")).toBeTruthy();
  fireEvent.click(reader.getByRole("button", { name: "收藏" }));
  fireEvent.click(reader.getByRole("menuitem", { name: "打开收藏页" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("progress_set", {
      args: { editionId: 1, page: 6 },
    }),
  );
  expect(screen.getByRole("region", { name: "收藏" })).toBeTruthy();
});

test("旧请求晚到不会把已刷新的第二页重置到第一页", async () => {
  let finish!: () => void;
  const stale = new Promise((resolve) => {
    finish = () => resolve({ total: 60, items: [] });
  });
  const invoke = vi
    .fn()
    .mockResolvedValueOnce({ total: 61, items: [] })
    .mockReturnValueOnce(stale)
    .mockResolvedValue({ total: 62, items: [] });
  mockIPC(invoke);
  const props = { openViewer: vi.fn(), openDetail: vi.fn() };
  const { rerender } = render(<FavoritesPage revision={0} {...props} />);
  fireEvent.click(await screen.findByRole("button", { name: "下一页" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
  rerender(<FavoritesPage revision={1} {...props} />);
  await screen.findByText("2 / 2");
  await act(async () => finish());
  expect(screen.getByText("2 / 2")).toBeTruthy();
  expect(invoke).toHaveBeenCalledTimes(3);
});

test("交错收藏按作品首次出现顺序归并，长标题打开详情，单页可阅读和取消", async () => {
  const { styles, loadCss } = await vi.importActual<{
    styles: string;
    loadCss: (url: URL) => string;
  }>("../../styles/loadCss.mjs");
  const { URL: FileURL } = await vi.importActual<{ URL: typeof URL }>(
    "node:url",
  );
  const favorites = loadCss(new FileURL("./favorites.css", import.meta.url));
  const title = "合成长标题".repeat(30) + "abc".repeat(60);
  const first: FavoriteDto = {
    id: 8,
    workId: 3,
    editionId: 1,
    workTitle: title,
    page: 6,
    pageName: "7.jpg",
    createdAt: 3,
    available: true,
  };
  let items = [
    first,
    { ...first, id: 9, workId: 1, workTitle: "另一部", editionId: 2 },
    { ...first, id: 10, editionId: 3, page: 1, pageName: "2.jpg" },
    { ...first, id: 11, workId: 2, editionId: 4 },
  ];
  mockIPC((name, payload) => {
    if (name === "favorites_list") return { total: items.length, items };
    const { id } = (payload as { args: { id: number } }).args;
    if (name === "favorites_open") return items.find((item) => item.id === id);
    if (name === "favorites_remove")
      items = items.filter((item) => item.id !== id);
    return null;
  });
  const openViewer = vi.fn();
  const openDetail = vi.fn();
  const { container } = render(
    <>
      <style>{styles + favorites}</style>
      <FavoritesPage
        revision={0}
        openViewer={openViewer}
        openDetail={openDetail}
      />
    </>,
  );
  await screen.findByText("共 2 页");
  const groups = container.querySelectorAll<HTMLElement>(".favorite-group");
  expect(groups).toHaveLength(3);
  expect(within(groups[1]).getByText("另一部")).toBeTruthy();
  expect(within(groups[2]).getByText(title)).toBeTruthy();
  fireEvent.click(within(groups[2]).getByText(title));
  expect(openDetail).toHaveBeenCalledWith(2);
  const group = within(groups[0]);
  const heading = group.getByText(title);
  expect(getComputedStyle(heading).whiteSpace).toBe("normal");
  expect(getComputedStyle(heading).overflowWrap).toBe("anywhere");
  expect(getComputedStyle(heading).textOverflow).not.toBe("ellipsis");
  expect(getComputedStyle(heading).fontSize).toBe("13px");
  fireEvent.click(heading);
  expect(openDetail).toHaveBeenCalledWith(3);
  const cards = group.getAllByRole("article");
  expect(cards.map((card) => card.textContent)).toEqual(["第 7 页", "第 2 页"]);
  expect(getComputedStyle(group.getByText("第 2 页")).fontSize).toBe("11px");
  fireEvent.click(group.getByRole("button", { name: title + " 第 2 页" }));
  await waitFor(() => expect(openViewer).toHaveBeenCalledWith(3, title, 1));
  const name = "收藏操作 第 2 页 · " + title;
  const action = group.getByRole("button", { name });
  expect(getComputedStyle(action).minHeight).toBe("24px");
  expect(getComputedStyle(action).minWidth).toBe("24px");
  expect(getComputedStyle(action).height).toBe("24px");
  expect(getComputedStyle(action).width).toBe("24px");
  expect(action.querySelector("svg")?.getAttribute("width")).toBe("14");
  expect(action.querySelector("svg")?.getAttribute("height")).toBe("14");
  fireEvent.contextMenu(cards[1]);
  const menu = within(screen.getByRole("menu", { name }));
  fireEvent.click(menu.getByRole("menuitem", { name: "取消收藏" }));
  await group.findByText("共 1 页");
  expect(group.getByRole("article").textContent).toBe("第 7 页");
});

test("仅在接近视口时取图，不可用可打开详情、取消收藏并显示空状态", async () => {
  let notify: ((visible: boolean) => void) | undefined;
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
        notify = (visible) => cb([{ isIntersecting: visible }]);
      }
      observe() {}
      disconnect() {}
    },
  );
  const item: FavoriteDto = {
    id: 8,
    workId: 3,
    editionId: 1,
    workTitle: "合成收藏",
    page: 2,
    pageName: "3.jpg",
    createdAt: 1,
    available: true,
  };
  let items = [
    item,
    { ...item, id: 9, workId: 4, available: false, workTitle: "合成离线" },
  ];
  const invoke = vi.fn((name, payload) => {
    if (name === "favorites_list") return { total: items.length, items };
    if (name === "favorites_open") return { editionId: 2, page: 0 };
    if (name === "favorites_remove")
      items = items.filter(
        (f) => f.id !== (payload as { args: { id: number } }).args.id,
      );
    return null;
  });
  mockIPC(invoke);
  const openDetail = vi.fn();
  const openViewer = vi.fn();
  const { container } = render(
    <FavoritesPage
      revision={0}
      openViewer={openViewer}
      openDetail={openDetail}
    />,
  );
  await screen.findByText("找不到这一页");
  expect(container.querySelector("img")).toBeNull();
  await waitFor(() => expect(notify).toBeDefined());
  expect(invoke.mock.calls.some(([name]) => name === "favorites_open")).toBe(
    false,
  );
  await act(async () => notify?.(true));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("favorites_open", { args: { id: 8 } }),
  );
  await waitFor(() => expect(container.querySelector("img")).toBeTruthy());
  expect(container.querySelector("img")?.src).toContain("/page/2/0?");
  expect(
    screen.getByRole("button", { name: /合成收藏.*第 1 页/ }),
  ).toBeTruthy();
  invoke.mockReturnValueOnce(null);
  fireEvent.click(screen.getByRole("button", { name: "合成收藏 第 1 页" }));
  expect(await screen.findByText("该收藏页已不存在或已被删除")).toBeTruthy();
  expect(openViewer).not.toHaveBeenCalled();
  expect(container.querySelector("img")).toBeNull();
  await act(async () => notify?.(false));
  expect(container.querySelector("img")).toBeNull();
  fireEvent.contextMenu(screen.getByText("第 3 页"));
  fireEvent.click(screen.getByRole("menuitem", { name: "打开作品详情" }));
  expect(openDetail).toHaveBeenCalledWith(4);
  for (const title of ["合成离线", "合成收藏"]) {
    const group = within(screen.getByText(title).closest("section")!);
    fireEvent.click(group.getByRole("button", { name: /^收藏操作/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "取消收藏" }));
    await waitFor(() => expect(screen.queryByText(title)).toBeNull());
  }
  expect(screen.getByText("还没有收藏。阅读时按 B 收藏当前页。")).toBeTruthy();
});
