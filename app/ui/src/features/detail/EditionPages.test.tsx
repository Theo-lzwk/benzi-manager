import { sampleQuery } from "../../mocks/desktop";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { EditionPages } from "../../components/EditionPages";
import {
  invalidateThumbs,
  setThumbLoadingPaused,
} from "../../components/thumbCache";
import { usePreloadSeconds } from "../../state/uiPrefs";

afterEach(() => {
  cleanup();
  setThumbLoadingPaused(false);
  invalidateThumbs({ reset: true, added: [], removed: [], updated: [] });
  clearMocks();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  localStorage.clear();
});

test.each(["summary", "detail"] as const)(
  "%s 随宽度重算，正好三行时没有渐变或按钮",
  async (mode) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: false }));
    mockIPC(async () => ({ pageCount: 15, rev: "1" }));
    let resize!: () => void;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          resize = callback;
        }
        observe() {}
        disconnect() {}
      },
    );
    const width = vi
      .spyOn(HTMLElement.prototype, "clientWidth", "get")
      .mockReturnValue(360);
    render(<EditionPages id={1} mode={mode} open={vi.fn()} />);
    const pages = () => screen.getAllByRole("button", { name: /^打开第/ });
    await screen.findByRole("button", { name: /显示全部/ });
    expect(pages()).toHaveLength(9);
    width.mockReturnValue(mode === "summary" ? 454 : 592);
    act(resize);
    expect(pages()).toHaveLength(15);
    expect(screen.queryByRole("button", { name: /显示全部/ })).toBeNull();
    expect(document.querySelector(".preview-fade")).toBeNull();
    width.mockReturnValue(240);
    act(resize);
    expect(pages()).toHaveLength(6);
    fireEvent.click(screen.getByRole("button", { name: /显示全部/ }));
    expect(pages()).toHaveLength(15);
  },
);

function Detail({ id }: { id: number }) {
  const [seconds] = usePreloadSeconds();
  return (
    <EditionPages
      mode="detail"
      id={id}
      preloadSeconds={seconds}
      open={vi.fn()}
    />
  );
}

async function mount(previewDelay = 0) {
  vi.useFakeTimers();
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(120);
  const invoke = vi.fn(async (name: string) => {
    expect(name).toBe("edition_preview");
    if (previewDelay)
      await new Promise((resolve) => setTimeout(resolve, previewDelay));
    return { workId: 42, pageCount: 5, rev: "1" };
  });
  mockIPC(invoke);
  // 暂不触发可见回调，单独观察后台读取。
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  const requests: {
    src: string;
    signal: AbortSignal;
    finish: (ok?: boolean) => void;
  }[] = [];
  const fetchMock = vi.fn(
    (src: string, { signal }: { signal: AbortSignal }) =>
      new Promise((resolve) =>
        requests.push({
          src,
          signal,
          finish: (ok = true) => resolve({ ok, blob: async () => new Blob() }),
        }),
      ),
  );
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(URL, "createObjectURL").mockImplementation(() => "blob:test");
  vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const view = render(<Detail id={1} />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
  return { invoke, requests, fetchMock, ...view };
}

test("默认三秒才预加载，按页序最多并发两张，失败继续，离开停止", async () => {
  const { invoke, requests, unmount } = await mount();
  vi.advanceTimersByTime(2999);
  expect(requests).toHaveLength(0);
  vi.advanceTimersByTime(1);
  expect(requests).toHaveLength(2);
  requests[1].finish();
  requests[0].finish(false);
  await vi.advanceTimersByTimeAsync(0);
  expect(requests.map((image) => image.src.split("/thumb/")[1])).toEqual([
    "1/0/128?v=1" + sampleQuery,
    "1/1/128?v=1" + sampleQuery,
    "1/2/128?v=1" + sampleQuery,
    "1/3/128?v=1" + sampleQuery,
  ]);
  unmount();
  expect(requests[2].signal.aborted).toBe(true);
  requests[2].finish();
  await vi.advanceTimersByTimeAsync(30000);
  expect(requests).toHaveLength(4);
  expect(invoke.mock.calls.map(([name]) => name)).toEqual(["edition_preview"]);
});

test("等待版本信息的时间计入详情页停留时间", async () => {
  const { requests } = await mount(2000);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(2000);
  });
  vi.advanceTimersByTime(999);
  expect(requests).toHaveLength(0);
  vi.advanceTimersByTime(1);
  expect(requests).toHaveLength(2);
});

test("关闭时不预加载", async () => {
  localStorage.setItem("benzi.ui.detail.preloadSeconds", "0");
  const { requests } = await mount();
  vi.advanceTimersByTime(31000);
  expect(requests).toHaveLength(0);
});

test("立刻加载在版本信息返回后启动并在离开时取消", async () => {
  localStorage.setItem("benzi.ui.detail.preloadSeconds", "-1");
  const { requests, unmount } = await mount(2000);
  expect(requests).toHaveLength(0);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(2000);
  });
  vi.advanceTimersByTime(1);
  expect(requests).toHaveLength(2);
  unmount();
  expect(requests.every((request) => request.signal.aborted)).toBe(true);
  for (const request of requests) request.finish();
  await vi.advanceTimersByTimeAsync(3000);
  expect(requests).toHaveLength(2);
});

test.each([5, 300])("预加载等待 %i 秒再开始", async (seconds) => {
  localStorage.setItem("benzi.ui.detail.preloadSeconds", String(seconds));
  const { requests } = await mount();
  vi.advanceTimersByTime(seconds * 1000 - 1);
  expect(requests).toHaveLength(0);
  vi.advanceTimersByTime(1);
  expect(requests).toHaveLength(2);
});

test("切换版本取消在途请求并重新计时，加载至末页", async () => {
  localStorage.setItem("benzi.ui.detail.preloadSeconds", "1");
  const { requests, rerender } = await mount();
  vi.advanceTimersByTime(1000);
  await act(async () => {
    rerender(<Detail id={2} />);
  });
  expect(requests[0].signal.aborted).toBe(true);
  vi.advanceTimersByTime(999);
  expect(requests).toHaveLength(2);
  vi.advanceTimersByTime(1);
  for (let i = 2; i < 7; i++) {
    requests[i].finish();
    await vi.advanceTimersByTimeAsync(0);
  }
  expect(requests).toHaveLength(7);
  expect(requests[6].src).toContain("/thumb/2/4/128?v=1");
});

test("作品更新后中断在途读取，不再预加载旧版本的后续页", async () => {
  const { requests } = await mount();
  vi.advanceTimersByTime(3000);
  expect(requests).toHaveLength(2);
  invalidateThumbs({ reset: false, added: [], removed: [], updated: [42] });
  for (const request of requests) {
    expect(request.signal.aborted).toBe(true);
    request.finish();
  }
  await vi.advanceTimersByTimeAsync(10000);
  expect(requests).toHaveLength(2);
  expect(URL.createObjectURL).not.toHaveBeenCalled();
});

test("预加载完成再展开直接使用缓存，不重复读取", async () => {
  const { requests, fetchMock } = await mount();
  vi.advanceTimersByTime(3000);
  for (let i = 0; i < 5; i++) {
    requests[i].finish();
    await vi.advanceTimersByTimeAsync(0);
  }
  expect(fetchMock).toHaveBeenCalledTimes(5);
  vi.stubGlobal("IntersectionObserver", undefined);
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: /显示全部/ }));
  });
  expect(
    screen.getByRole("button", { name: "打开第 5 页" }).querySelector("img")
      ?.src,
  ).toBe("blob:test");
  expect(fetchMock).toHaveBeenCalledTimes(5);
});

test("计时结束前离开不发起图片请求", async () => {
  const { requests, unmount } = await mount();
  vi.advanceTimersByTime(2999);
  unmount();
  vi.advanceTimersByTime(30000);
  expect(requests).toHaveLength(0);
});

test.each([360, 1500])(
  "%i 页展开按外层滚动窗口挂载，调宽保持页码",
  async (pageCount) => {
    mockIPC(async () => ({ pageCount, rev: "1" }));
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        observe() {}
        disconnect() {}
      },
    );
    const open = vi.fn();
    const width = vi
      .spyOn(HTMLElement.prototype, "clientWidth", "get")
      .mockReturnValue(472);
    const { container } = render(
      <div style={{ overflowY: "auto" }}>
        <EditionPages id={1} mode="detail" open={open} />
      </div>,
    );
    const root = container.firstElementChild as HTMLElement;
    Object.defineProperty(root, "clientHeight", { value: 600 });
    const expand = await screen.findByRole("button", { name: /显示全部/ });
    const grid = container.querySelector(".preview-grid")!;
    let gridOffset = 0;
    vi.spyOn(grid, "getBoundingClientRect").mockImplementation(
      () => new DOMRect(0, gridOffset - root.scrollTop, 472, 0),
    );
    const nodes = () => grid.querySelectorAll(".page-thumbnail");
    expect(nodes()).toHaveLength(12);
    fireEvent.click(expand);
    expect(nodes()).toHaveLength(28);
    const step = 104 * 1.4 + 38;
    gridOffset = step * 8;
    fireEvent.scroll(root);
    expect(nodes()).toHaveLength(0);
    expect(parseFloat((grid as HTMLElement).style.paddingBottom)).toBeCloseTo(
      Math.ceil(pageCount / 4) * step - 8,
    );
    gridOffset = 0;
    root.scrollTop = step * 40 + 10;
    fireEvent.scroll(root);
    expect(nodes()).toHaveLength(36);
    expect(nodes()[0].getAttribute("aria-label")).toBe("打开第 153 页");
    width.mockReturnValue(712);
    fireEvent.resize(window);
    expect(root.scrollTop).toBeCloseTo(step * 26 + 10);
    expect(nodes()).toHaveLength(54);
    fireEvent.click(screen.getByRole("button", { name: "打开第 161 页" }));
    expect(open).toHaveBeenCalledWith(160);
    root.scrollTop = Math.ceil(pageCount / 6) * step - 600;
    fireEvent.scroll(root);
    fireEvent.click(
      screen.getByRole("button", { name: "打开第 " + pageCount + " 页" }),
    );
    expect(open).toHaveBeenLastCalledWith(pageCount - 1);
  },
);

test("滚离立即取消，重入后不接受旧结果", async () => {
  const callbacks: ((entries: { isIntersecting: boolean }[]) => void)[] = [];
  mockIPC(async () => ({ pageCount: 1, rev: "1" }));
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(fn: (typeof callbacks)[number]) {
        callbacks.push(fn);
      }
      observe() {}
      disconnect() {}
    },
  );
  const requests: { signal: AbortSignal; finish: () => void }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn((_src: string, { signal }: { signal: AbortSignal }) => {
      return new Promise((resolve) =>
        requests.push({
          signal,
          finish: () => resolve({ ok: true, blob: async () => new Blob() }),
        }),
      );
    }),
  );
  render(<EditionPages id={1} mode="detail" open={vi.fn()} />);
  await screen.findByRole("button", { name: "打开第 1 页" });
  callbacks[0]([{ isIntersecting: true }]);
  callbacks[0]([{ isIntersecting: false }]);
  expect(requests[0].signal.aborted).toBe(true);
  callbacks[0]([{ isIntersecting: true }]);
  await act(async () => requests[0].finish());
  expect(requests[1].signal.aborted).toBe(false);
  expect(document.querySelector(".page-thumbnail img[src]")).toBeNull();
  expect(document.querySelector("[data-failed]")).toBeNull();
  await act(async () => requests[1].finish());
  expect(document.querySelector(".page-thumbnail img[src]")).not.toBeNull();
});

test("缩略图失败后仍观察卡片，滚回时可以重新加载", async () => {
  mockIPC(async () => ({ pageCount: 1, rev: "1" }));
  const observe = vi.fn();
  let visibility!: (entries: { isIntersecting: boolean }[]) => void;
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(callback: typeof visibility) {
        visibility = callback;
      }
      observe = observe;
      disconnect() {}
    },
  );
  const fetchThumb = vi
    .fn()
    .mockResolvedValueOnce({ ok: false })
    .mockResolvedValue({
      ok: true,
      blob: async () => new Blob(),
    });
  vi.stubGlobal("fetch", fetchThumb);
  render(<EditionPages id={1} mode="summary" open={vi.fn()} />);
  const card = await screen.findByRole("button", { name: "打开第 1 页" });
  expect(observe).toHaveBeenCalledWith(card);
  await act(async () => visibility([{ isIntersecting: true }]));
  expect(card.querySelector("img[data-failed]")).not.toBeNull();
  await act(async () => {
    visibility([{ isIntersecting: false }]);
    visibility([{ isIntersecting: true }]);
  });
  expect(fetchThumb).toHaveBeenCalledTimes(2);
  expect(card.querySelector("img[src]:not([data-failed])")).not.toBeNull();
});

test("阅读器暂停期间预加载不推进，关闭后恢复原任务", async () => {
  const { requests } = await mount();
  vi.advanceTimersByTime(3000);
  expect(requests).toHaveLength(2);
  setThumbLoadingPaused(true);
  for (const job of requests) {
    expect(job.signal.aborted).toBe(true);
    job.finish();
  }
  await vi.advanceTimersByTimeAsync(5000);
  expect(requests).toHaveLength(2);
  setThumbLoadingPaused(false);
  expect(requests.slice(2).map((job) => job.src)).toEqual(
    requests.slice(0, 2).map((job) => job.src),
  );
  requests[2].finish();
  await vi.advanceTimersByTimeAsync(0);
  expect(requests[4].src).toContain("/thumb/1/2/128?v=1");
});
