import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pageUrl, type IpcError, type ProgressArgs } from "../../ipc";
import { Viewer } from "./Viewer";

const editionId = 17;
const pageCount = 8;
const rev = "ab";
let requests: HTMLImageElement[];

beforeEach(() => {
  localStorage.clear();
  requests = [];
  vi.spyOn(HTMLImageElement.prototype, "decode").mockImplementation(function (
    this: HTMLImageElement,
  ) {
    requests.push(this);
    return Promise.resolve();
  });
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function open(startPage = 3, onClose = vi.fn()) {
  const writes: ProgressArgs[] = [];
  mockIPC((name, payload) => {
    if (name === "edition_open") {
      expect(payload).toEqual({ args: { editionId } });
      return { editionId, pageCount, startPage, rev };
    }
    if (name === "progress_set") {
      writes.push((payload as { args: ProgressArgs }).args);
      return null;
    }
    throw new Error(name);
  });
  const viewer = render(<Viewer editionId={editionId} onClose={onClose} />);
  await act(async () => {});
  return { ...viewer, writes, onClose };
}

function press(key: string) {
  fireEvent.keyDown(document.activeElement ?? document.body, { key });
}

function expectPage(page: number) {
  expect(
    screen.getByRole("button", { name: `${page} / ${pageCount}` }),
  ).toBeTruthy();
}

test("从 startPage 打开并预加载后两页和前一页，命中时使用原解码节点", async () => {
  await open();
  expectPage(4);
  expect(requests.map((image) => image.src)).toEqual(
    [3, 4, 5, 2].map((index) => pageUrl(editionId, index, rev)),
  );
  expect(screen.getByRole("img", { name: "第 4 页" })).toBe(requests[0]);
  await act(async () => press("ArrowRight"));
  expect(screen.getByRole("img", { name: "第 5 页" })).toBe(requests[1]);
  expect(requests.slice(4).map((image) => image.src)).toEqual([
    pageUrl(editionId, 6, rev),
  ]);
});

test("跳页和关闭时清除不再需要的待解码图片地址", async () => {
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    requests.push(this);
    return new Promise(() => {});
  });
  const { unmount } = await open();
  const original = requests.slice();
  await act(async () => press("End"));
  expect(original).toHaveLength(4);
  expect(original.every((image) => !image.hasAttribute("src"))).toBe(true);
  const last = requests.slice(4);
  expect(last).toHaveLength(2);
  expect(last.every((image) => image.hasAttribute("src"))).toBe(true);
  unmount();
  expect(last.every((image) => !image.hasAttribute("src"))).toBe(true);
});

test("翻回失败页时重新解码，恢复后显示图片", async () => {
  vi.mocked(HTMLImageElement.prototype.decode).mockRejectedValueOnce(
    new Error(),
  );
  await open();
  expect(screen.getByRole("alert")).toBeTruthy();
  await act(async () => press("ArrowRight"));
  await act(async () => press("ArrowLeft"));
  expect(screen.getByRole("img", { name: "第 4 页" })).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("方向键、PageUp、PageDown、空格、点击和滚轮翻页，首尾限制在有效页内", async () => {
  await open();
  const stage = document.activeElement!;
  const actions: [() => void, number][] = [
    [() => press("ArrowRight"), 5],
    [() => press("ArrowLeft"), 4],
    [() => press("PageDown"), 5],
    [() => press("PageUp"), 4],
    [() => press(" "), 5],
    [() => fireEvent.click(screen.getByRole("button", { name: "下一页" })), 6],
    [() => fireEvent.click(screen.getByRole("button", { name: "上一页" })), 5],
    [() => fireEvent.wheel(stage, { deltaY: 120 }), 6],
    [() => fireEvent.wheel(stage, { deltaY: -120 }), 5],
    [() => press("Home"), 1],
    [() => press("ArrowLeft"), 1],
    [() => press("End"), 8],
    [() => press("ArrowRight"), 8],
  ];
  for (const [perform, page] of actions) {
    await act(async () => perform());
    expectPage(page);
  }
});

test("切换日漫方向会互换点击区域和方向键，重新打开保留选择", async () => {
  const viewer = await open();
  const left = screen.getByRole("button", { name: "上一页" });
  const right = screen.getByRole("button", { name: "下一页" });
  const toggle = screen.getByRole("button", { name: "切换阅读方向" });
  await act(async () => fireEvent.click(toggle));
  expect(toggle.textContent).toBe("右→左（日漫）");
  await act(async () => press("ArrowLeft"));
  expectPage(5);
  await act(async () => press("ArrowRight"));
  expectPage(4);
  await act(async () => fireEvent.click(left));
  expectPage(5);
  await act(async () => fireEvent.click(right));
  expectPage(4);
  viewer.unmount();
  await open();
  expect(screen.getByRole("button", { name: "切换阅读方向" }).textContent).toBe(
    "右→左（日漫）",
  );
});

test("存储不可用时默认左到右，并可在本次阅读中切换", async () => {
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
    throw new Error();
  });
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new Error();
  });
  await open();
  const toggle = screen.getByRole("button", { name: "切换阅读方向" });
  expect(toggle.textContent).toBe("左→右");
  fireEvent.click(toggle);
  expect(toggle.textContent).toBe("右→左（日漫）");
});

test("可通过页码输入和拖动阅读进度跳页", async () => {
  await open();
  fireEvent.click(screen.getByRole("button", { name: "4 / 8" }));
  const input = screen.getByRole("spinbutton", { name: "跳转页码" });
  fireEvent.change(input, { target: { value: "7" } });
  await act(async () => fireEvent.submit(input.closest("form")!));
  expectPage(7);
  await act(async () => {
    fireEvent.change(screen.getByRole("slider", { name: "阅读进度" }), {
      target: { value: "2" },
    });
  });
  expectPage(2);
});

test("进度在最后一次翻页后防抖 500 ms，20 秒心跳和 Esc 关闭保存", async () => {
  vi.useFakeTimers();
  const { writes, onClose, unmount } = await open();
  async function advance(ms: number) {
    await act(() => vi.advanceTimersByTimeAsync(ms));
  }
  await act(async () => press("ArrowRight"));
  await advance(300);
  await act(async () => press("ArrowRight"));
  await advance(499);
  expect(writes).toEqual([]);
  await advance(1);
  expect(writes).toEqual([{ editionId, page: 5 }]);
  await advance(19_200);
  expect(writes).toEqual([
    { editionId, page: 5 },
    { editionId, page: 5 },
  ]);
  await act(async () => {
    press("ArrowLeft");
    press("Escape");
  });
  expect(writes.at(-1)).toEqual({ editionId, page: 4 });
  expect(onClose).toHaveBeenCalledTimes(1);
  unmount();
  await advance(40_000);
  expect(writes).toHaveLength(3);
});

test.each([
  ["library_offline", "请接上示例硬盘"],
  ["not_found", "找不到示例版本"],
] as const)("打开失败 %s 时显示后端消息且可以关闭", async (code, message) => {
  mockIPC(() => {
    throw { code, message, detail: null, retryable: false } satisfies IpcError;
  });
  const close = vi.fn();
  render(<Viewer editionId={editionId} onClose={close} />);
  expect((await screen.findByRole("alert")).textContent).toBe(message);
  fireEvent.click(screen.getByRole("button", { name: "关闭" }));
  expect(close).toHaveBeenCalledWith(undefined);
});

test.each([404, 415, 503, 0])("单页错误 %i 后仍可继续翻页", async (status) => {
  vi.spyOn(HTMLImageElement.prototype, "decode").mockRejectedValueOnce(
    new Error(),
  );
  vi.spyOn(performance, "getEntriesByName").mockImplementation(() => [
    {
      startTime: performance.now(),
      responseStatus: status,
    } as PerformanceResourceTiming,
  ]);
  await open();
  expect(screen.getByRole("alert").textContent).toBe(
    `这一页无法显示（${status || "错误码不可用"}）`,
  );
  await act(async () => press("ArrowRight"));
  expect(screen.getByRole("img", { name: "第 5 页" })).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});
