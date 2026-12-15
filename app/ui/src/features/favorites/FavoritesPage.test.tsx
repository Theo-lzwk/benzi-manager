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
  const history = nav.getByRole("button", { name: "阅读历史" });
  const favorites = nav.getByRole("button", { name: "收藏" });
  expect(history.nextElementSibling).toBe(favorites);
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
    { ...item, id: 9, available: false, workTitle: "合成离线" },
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
  fireEvent.click(screen.getByText("合成收藏"));
  expect(await screen.findByText("该收藏页已不存在或已被删除")).toBeTruthy();
  expect(openViewer).not.toHaveBeenCalled();
  expect(container.querySelector("img")).toBeNull();
  await act(async () => notify?.(false));
  expect(container.querySelector("img")).toBeNull();
  fireEvent.contextMenu(screen.getByText("合成离线"));
  fireEvent.click(screen.getByRole("menuitem", { name: "打开作品详情" }));
  expect(openDetail).toHaveBeenCalledWith(3);
  for (const title of ["合成离线", "合成收藏"]) {
    fireEvent.click(screen.getByRole("button", { name: "收藏操作 " + title }));
    fireEvent.click(screen.getByRole("menuitem", { name: "取消收藏" }));
    await waitFor(() => expect(screen.queryByText(title)).toBeNull());
  }
  expect(screen.getByText("还没有收藏。阅读时按 B 收藏当前页。")).toBeTruthy();
});
