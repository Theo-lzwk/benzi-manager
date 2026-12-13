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
import { usePreloadSeconds } from "../../state/uiPrefs";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  localStorage.clear();
});

test.each(["summary", "detail"] as const)(
  "%s 随宽度重算，正好三行时没有渐变或按钮",
  async (mode) => {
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
    return { pageCount: 5, rev: "1" };
  });
  mockIPC(invoke);
  const requests: HTMLImageElement[] = [];
  vi.stubGlobal(
    "Image",
    class {
      constructor() {
        const image = document.createElement("img");
        requests.push(image);
        return image;
      }
    },
  );
  const view = render(<Detail id={1} />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
  return { invoke, requests, ...view };
}

test("默认三秒才预加载，按页序最多并发两张，失败继续，离开停止", async () => {
  const { invoke, requests, unmount } = await mount();
  vi.advanceTimersByTime(2999);
  expect(requests).toHaveLength(0);
  vi.advanceTimersByTime(1);
  expect(requests).toHaveLength(2);
  fireEvent.load(requests[1]);
  fireEvent.error(requests[0]);
  expect(requests.map((image) => image.src.split("/page/")[1])).toEqual([
    "1/0?v=1",
    "1/1?v=1",
    "1/2?v=1",
    "1/3?v=1",
  ]);
  unmount();
  expect(requests[2].hasAttribute("src")).toBe(false);
  fireEvent.load(requests[2]);
  vi.advanceTimersByTime(30000);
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

test("切换版本取消在途请求并重新计时，加载至末页", async () => {
  localStorage.setItem("benzi.ui.detail.preloadSeconds", "1");
  const { requests, rerender } = await mount();
  vi.advanceTimersByTime(1000);
  await act(async () => {
    rerender(<Detail id={2} />);
  });
  expect(requests[0].hasAttribute("src")).toBe(false);
  vi.advanceTimersByTime(999);
  expect(requests).toHaveLength(2);
  vi.advanceTimersByTime(1);
  for (let i = 2; i < 7; i++) fireEvent.load(requests[i]);
  expect(requests).toHaveLength(7);
  expect(requests[6].src).toContain("/page/2/4?v=1");
});

test("计时结束前离开不发起图片请求", async () => {
  const { requests, unmount } = await mount();
  vi.advanceTimersByTime(2999);
  unmount();
  vi.advanceTimersByTime(30000);
  expect(requests).toHaveLength(0);
});
