import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  pageUrl,
  type ErrorCode,
  type IpcError,
  type ProgressArgs,
} from "../../ipc";
import { writeUiPref } from "../../state/uiPrefs";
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
  writeUiPref("reader.direction", "ltr");
});

async function open(startPage = 3, probe: ErrorCode | null = null) {
  const onClose = vi.fn();
  const writes: ProgressArgs[] = [];
  const invoke = vi.fn((name, payload) => {
    if (name === "edition_open") {
      expect(payload).toEqual({ args: { editionId } });
      return { editionId, pageCount, startPage, rev };
    }
    if (name === "progress_set") {
      writes.push((payload as { args: ProgressArgs }).args);
      return null;
    }
    if (name === "page_probe") return probe;
    if (name === "window_is_fullscreen") return false;
    if (name === "window_set_fullscreen") return null;
    throw new Error(name);
  });
  mockIPC(invoke);
  const viewer = render(<Viewer editionId={editionId} onClose={onClose} />);
  await act(async () => {});
  return { ...viewer, writes, onClose, invoke };
}

function press(key: string) {
  fireEvent.keyDown(document.activeElement ?? document.body, { key });
}

function expectPage(page: number) {
  expect(
    screen.getByRole("button", { name: `${page} / ${pageCount}` }),
  ).toBeTruthy();
}

const viewport = () => screen.getByRole("region", { name: "阅读页面" });
const range = (label: string) =>
  screen.getByRole("button", { name: `${label} / 8` });

test("双页封面单独，RTL 以右页为先，预加载前后各一屏", async () => {
  writeUiPref("reader.spread", "double");
  writeUiPref("reader.direction", "rtl");
  await open(3);
  expect(range("4–5")).toBeTruthy();
  expect(viewport().getAttribute("dir")).toBe("rtl");
  expect(
    screen.getAllByRole("img").map((node) => node.getAttribute("alt")),
  ).toEqual(["第 4 页", "第 5 页"]);
  expect(requests.map((image) => image.src)).toEqual(
    [3, 4, 5, 6, 1, 2].map((index) => pageUrl(editionId, index, rev)),
  );
  await act(async () => press("ArrowLeft"));
  expect(range("6–7")).toBeTruthy();
  await act(async () => press("Home"));
  expectPage(1);
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: "封面单独" })),
  );
  expect(range("1–2")).toBeTruthy();
  await act(async () => press("ArrowLeft"));
  expect(range("3–4")).toBeTruthy();
});

test("切换单双页保留当前页，横版页确认后单独显示并从下一页配对", async () => {
  let finish!: () => void;
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    if (this.src !== pageUrl(editionId, 2, rev)) return Promise.resolve();
    Object.defineProperty(this, "naturalWidth", { value: 1200 });
    Object.defineProperty(this, "naturalHeight", { value: 800 });
    return new Promise((resolve) => {
      finish = resolve;
    });
  });
  await open(2);
  expectPage(3);
  await act(async () => press("D"));
  expect(range("2–3")).toBeTruthy();
  await act(async () => press("D"));
  expectPage(3);
  await act(async () => press("D"));
  await act(async () => finish());
  expectPage(3);
  await act(async () => press("PageDown"));
  expect(range("4–5")).toBeTruthy();
  await act(async () => press("PageUp"));
  expectPage(3);
  await act(async () => press("PageUp"));
  expectPage(2);
});

test("F 轮换三种适应方式，适应宽度到页底再翻，输入框保留按键", async () => {
  await open();
  const stage = viewport();
  expect(stage.classList.contains("viewer-fit-window")).toBe(true);
  press("f");
  expect(stage.classList.contains("viewer-fit-width")).toBe(true);
  Object.defineProperties(stage, {
    scrollHeight: { value: 420 },
    clientHeight: { value: 200 },
  });
  expect(fireEvent.wheel(stage, { deltaY: 100 })).toBe(true);
  expectPage(4);
  stage.scrollTop = 220;
  await act(async () => {
    expect(fireEvent.wheel(stage, { deltaY: 100 })).toBe(false);
  });
  expectPage(5);
  expect(stage.scrollTop).toBe(0);
  press("F");
  expect(stage.classList.contains("viewer-fit-original")).toBe(true);
  press("F");
  expect(stage.classList.contains("viewer-fit-window")).toBe(true);
  fireEvent.click(range("5"));
  const input = screen.getByRole("spinbutton", { name: "跳转页码" });
  for (const key of ["D", "F", "F11", "ArrowRight"])
    expect(fireEvent.keyDown(input, { key })).toBe(true);
  expect(screen.getByRole("button", { name: "单页" })).toBeTruthy();
  expect(stage.classList.contains("viewer-fit-window")).toBe(true);
  expect(screen.getByRole<HTMLInputElement>("slider").value).toBe("5");
});

test("适宽模式等待当前屏解码，滚轮才可翻页", async () => {
  writeUiPref("reader.fit", "width");
  let finish!: () => void;
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    if (this.src !== pageUrl(editionId, 4, rev)) return Promise.resolve();
    return new Promise((resolve) => {
      finish = resolve;
    });
  });
  await open();
  const stage = viewport();
  await act(async () => fireEvent.wheel(stage, { deltaY: 100 }));
  expectPage(5);
  expect(screen.getByRole("status").textContent).toBe("正在加载页面…");
  fireEvent.wheel(stage, { deltaY: 100 });
  expectPage(5);
  await act(async () => finish());
  await act(async () => fireEvent.wheel(stage, { deltaY: 100 }));
  expectPage(6);
});

test("翻页动效可关闭，快速翻页直接到目标屏", async () => {
  vi.useFakeTimers();
  await open();
  await act(async () => {
    press("ArrowRight");
    press("ArrowRight");
    press("ArrowRight");
  });
  expectPage(7);
  expect(viewport().querySelector(".viewer-slide-right")).toBeTruthy();
  expect(screen.getByRole("img", { name: "第 7 页" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "翻页动画" }));
  await act(async () => press("ArrowLeft"));
  expectPage(6);
  expect(viewport().querySelector('[class*="viewer-slide-"]')).toBeNull();
  await act(() => vi.advanceTimersByTimeAsync(150));
  expectPage(6);
});

test("原始大小可拖动，也可用 Shift 加方向键横向移动", async () => {
  writeUiPref("reader.fit", "original");
  await open();
  const stage = viewport();
  vi.spyOn(stage, "setPointerCapture").mockImplementation(() => {});
  fireEvent.pointerDown(stage, {
    pointerId: 1,
    button: 0,
    clientX: 150,
    clientY: 160,
  });
  fireEvent.pointerMove(stage, { pointerId: 1, clientX: 70, clientY: 100 });
  expect(stage.scrollLeft).toBe(80);
  expect(stage.scrollTop).toBe(60);
  fireEvent.lostPointerCapture(stage, { pointerId: 1 });
  fireEvent.pointerMove(stage, { pointerId: 1, clientX: 20, clientY: 30 });
  expect(stage.scrollLeft).toBe(80);
  fireEvent.keyDown(stage, { key: "ArrowRight", shiftKey: true });
  expect(stage.scrollLeft).toBe(160);
  expectPage(4);
});

test("系统要求减少动效时不添加翻页动画", async () => {
  const media = window.matchMedia("(prefers-reduced-motion: reduce)");
  Object.defineProperty(media, "matches", { value: true });
  vi.spyOn(window, "matchMedia").mockReturnValue(media);
  await open();
  await act(async () => press("ArrowRight"));
  expectPage(5);
  expect(viewport().querySelector('[class*="viewer-slide-"]')).toBeNull();
});

test("阅读器控件与指针一起隐藏并唤醒，Tab 聚焦控件时保持显示", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const toolbar = container.querySelector(".viewer-toolbar");
  const progress = container.querySelector(".viewer-progress");
  const layout = container.querySelector(".viewer-layout");
  const expectHidden = (hidden: boolean) => {
    for (const element of [toolbar, progress, layout])
      expect(element?.getAttribute("data-hidden")).toBe(String(hidden));
  };
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  await advance(1999);
  expectHidden(false);
  await advance(1);
  expectHidden(true);
  fireEvent.mouseMove(viewport());
  expectHidden(false);
  // Happy DOM 不执行 Tab 的默认焦点移动，用 focus 模拟浏览器的结果。
  fireEvent.keyDown(viewport(), { key: "Tab", shiftKey: true });
  const button = screen.getByRole("button", { name: "关闭" });
  act(() => button.focus());
  await advance(2000);
  expectHidden(false);
  fireEvent.keyDown(button, { key: "Tab" });
  act(() => screen.getByRole("slider").focus());
  await advance(2000);
  expectHidden(false);
  act(() => viewport().focus());
  await advance(2000);
  expectHidden(true);
  await act(async () => press("ArrowRight"));
  expectHidden(false);
});

test("窗口模式下点击按钮或拖完进度条后，控件在 2 秒后一起隐藏", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const toolbar = container.querySelector(".viewer-toolbar");
  const progress = container.querySelector(".viewer-progress");
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  const animation = screen.getByRole("button", { name: "翻页动画" });
  act(() => animation.focus());
  fireEvent.click(animation, { detail: 1 });
  expect(document.activeElement).toBe(viewport());
  expect(animation.getAttribute("aria-pressed")).toBe("false");
  await advance(1999);
  expect(toolbar?.getAttribute("data-hidden")).toBe("false");
  await advance(1);
  expect(toolbar?.getAttribute("data-hidden")).toBe("true");
  expect(progress?.getAttribute("data-hidden")).toBe("true");

  fireEvent.mouseMove(viewport());
  const slider = screen.getByRole("slider");
  fireEvent.pointerDown(slider, { pointerId: 1, button: 0 });
  act(() => slider.focus());
  fireEvent.change(slider, { target: { value: "6" } });
  await advance(2000);
  expect(progress?.getAttribute("data-hidden")).toBe("false");
  fireEvent.pointerUp(window, { pointerId: 1 });
  expectPage(6);
  expect(document.activeElement).toBe(viewport());
  await advance(2000);
  expect(toolbar?.getAttribute("data-hidden")).toBe("true");
  expect(progress?.getAttribute("data-hidden")).toBe("true");
});

test("进入全屏即隐藏，上下边缘独立显示，指针在页面静止 1 秒后隐藏", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const layout = container.querySelector<HTMLElement>(".viewer-layout")!;
  const toolbar = layout.querySelector<HTMLElement>(".viewer-toolbar")!;
  const progress = layout.querySelector(".viewer-progress")!;
  vi.spyOn(layout, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 900, 600),
  );
  vi.spyOn(toolbar, "offsetHeight", "get").mockReturnValue(52);
  const state = () =>
    [toolbar, progress, layout].map((element) =>
      element.getAttribute("data-hidden"),
    );

  const button = screen.getByRole("button", { name: "全屏" });
  act(() => button.focus());
  await act(async () => fireEvent.click(button, { detail: 1 }));
  expect(state()).toEqual(["true", "true", "true"]);

  fireEvent.mouseMove(viewport(), { clientY: 51 });
  expect(state()).toEqual(["false", "true", "false"]);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(state()).toEqual(["false", "true", "false"]);
  fireEvent.mouseMove(viewport(), { clientY: 52 });
  expect(state()).toEqual(["true", "true", "false"]);

  fireEvent.mouseMove(viewport(), { clientY: 552 });
  expect(state()).toEqual(["true", "false", "false"]);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(state()).toEqual(["true", "false", "false"]);
  fireEvent.mouseMove(viewport(), { clientY: 551 });
  expect(state()).toEqual(["true", "true", "false"]);
  await act(() => vi.advanceTimersByTimeAsync(999));
  expect(state()).toEqual(["true", "true", "false"]);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(state()).toEqual(["true", "true", "true"]);
});

test("全屏时键盘焦点和页码输入保留相应控件，拖动期间保留进度条", async () => {
  const { container } = await open();
  const toolbar = container.querySelector(".viewer-toolbar");
  const progress = container.querySelector(".viewer-progress");
  await act(async () => press("F11"));

  const pin = screen.getByRole("button", { name: "固定工具栏" });
  act(() => pin.focus());
  expect(toolbar?.getAttribute("data-hidden")).toBe("false");
  expect(progress?.getAttribute("data-hidden")).toBe("true");
  const slider = screen.getByRole("slider");
  act(() => slider.focus());
  expect(toolbar?.getAttribute("data-hidden")).toBe("true");
  expect(progress?.getAttribute("data-hidden")).toBe("false");
  fireEvent.pointerDown(slider, { pointerId: 1, button: 0 });
  act(() => viewport().focus());
  expect(progress?.getAttribute("data-hidden")).toBe("false");
  fireEvent.pointerUp(window, { pointerId: 1 });
  expect(progress?.getAttribute("data-hidden")).toBe("true");

  press("2");
  expect(screen.getByRole("spinbutton", { name: "跳转页码" })).toBeTruthy();
  expect(toolbar?.getAttribute("data-hidden")).toBe("false");
  act(() => viewport().focus());
  expect(toolbar?.getAttribute("data-hidden")).toBe("true");
});

test("全屏隐藏进度条后，它仍与阅读区同在阅读器布局中", async () => {
  const { container } = await open();
  const layout = container.querySelector(".viewer-layout");
  const progress = container.querySelector(".viewer-progress");
  expect(progress?.previousElementSibling).toBe(viewport().parentElement);
  expect(progress?.parentElement).toBe(layout);
  await act(async () => press("F11"));
  expect(progress?.getAttribute("data-hidden")).toBe("true");
  expect(progress?.parentElement).toBe(layout);
});

test("固定工具栏后两处控件保持显示，图标按钮均有提示和可访问名称", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const layout = container.querySelector(".viewer-layout");
  const toolbar = container.querySelector(".viewer-toolbar");
  const progress = container.querySelector(".viewer-progress");
  const iconButtons = Array.from(
    toolbar?.querySelectorAll("button") ?? [],
  ).filter((button) => button.querySelector("svg"));
  expect(iconButtons).toHaveLength(8);
  for (const button of iconButtons) {
    expect(button.getAttribute("aria-label")).toBeTruthy();
    expect(button.title).toBeTruthy();
  }
  const pin = screen.getByRole("button", { name: "固定工具栏" });
  expect(pin.getAttribute("aria-pressed")).toBe("false");
  fireEvent.click(pin);
  expect(pin.getAttribute("aria-pressed")).toBe("true");
  expect(layout?.getAttribute("data-pinned")).toBe("true");
  expect(localStorage.getItem("benzi.ui.reader.pinned")).toBe("true");
  await act(async () => press("F11"));
  fireEvent.mouseLeave(layout!);
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(toolbar?.getAttribute("data-hidden")).toBe("false");
  expect(progress?.getAttribute("data-hidden")).toBe("false");
  fireEvent.click(screen.getByRole("button", { name: "取消固定" }));
  expect(layout?.getAttribute("data-pinned")).toBe("false");
  expect(toolbar?.getAttribute("data-hidden")).toBe("true");
  expect(progress?.getAttribute("data-hidden")).toBe("true");
});

test("F11 调用全屏，第一次 Esc 退出全屏，第二次 Esc 才关闭", async () => {
  const { invoke, onClose } = await open();
  await act(async () => press("F11"));
  expect(invoke).toHaveBeenCalledWith("window_set_fullscreen", {
    args: { fullscreen: true },
  });
  expect(screen.getByRole("button", { name: "退出全屏" })).toBeTruthy();
  await act(async () => press("Escape"));
  expect(invoke).toHaveBeenCalledWith("window_set_fullscreen", {
    args: { fullscreen: false },
  });
  expect(onClose).not.toHaveBeenCalled();
  await act(async () => press("Escape"));
  expect(onClose).toHaveBeenCalledOnce();
});

test("从 startPage 打开并预加载前后各两页，命中时使用原解码节点", async () => {
  await open();
  expectPage(4);
  expect(requests.map((image) => image.src)).toEqual(
    [3, 4, 5, 2, 1].map((index) => pageUrl(editionId, index, rev)),
  );
  expect(screen.getByRole("img", { name: "第 4 页" })).toBe(requests[0]);
  await act(async () => press("ArrowRight"));
  expect(screen.getByRole("img", { name: "第 5 页" })).toBe(requests[1]);
  expect(requests.slice(5).map((image) => image.src)).toEqual([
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
  expect(original).toHaveLength(5);
  expect(original.map((image) => image.hasAttribute("src"))).toEqual([
    false,
    false,
    true,
    false,
    false,
  ]);
  const last = requests.slice(5);
  expect(last).toHaveLength(2);
  expect(last.every((image) => image.hasAttribute("src"))).toBe(true);
  unmount();
  expect(last.every((image) => !image.hasAttribute("src"))).toBe(true);
  expect(original[2].hasAttribute("src")).toBe(false);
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
  expect(toggle.title).toContain("从右到左");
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
  expect(screen.getByRole("button", { name: "切换阅读方向" }).title).toContain(
    "从右到左",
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
  expect(toggle.title).toContain("从左到右");
  fireEvent.click(toggle);
  expect(toggle.title).toContain("从右到左");
});

test("数字键可跳页，RTL 滑块拖动只预览且松开时才跳转", async () => {
  writeUiPref("reader.direction", "rtl");
  await open();
  press("7");
  const input = screen.getByRole("spinbutton", { name: "跳转页码" });
  expect(input).toHaveProperty("value", "7");
  await act(async () => fireEvent.submit(input.closest("form")!));
  expectPage(7);
  const slider = screen.getByRole("slider", { name: "阅读进度" });
  expect(slider.getAttribute("dir")).toBe("rtl");
  fireEvent.pointerDown(slider, { pointerId: 1, button: 0 });
  fireEvent.change(slider, { target: { value: "2" } });
  expect(screen.getByLabelText("跳转预览").textContent).toBe("2 / 8");
  expectPage(7);
  await act(async () => fireEvent.pointerUp(document.body, { pointerId: 1 }));
  expectPage(2);
  expect(screen.queryByLabelText("跳转预览")).toBeNull();
  await act(async () => {
    fireEvent.change(slider, { target: { value: "3" } });
  });
  expectPage(3);
});

test("拖动进度时取消或窗口失焦会撤销预览", async () => {
  await open();
  const slider = screen.getByRole("slider", { name: "阅读进度" });
  fireEvent.pointerDown(slider, { pointerId: 1, button: 0 });
  fireEvent.change(slider, { target: { value: "2" } });
  fireEvent.pointerCancel(window, { pointerId: 1 });
  expect(screen.queryByLabelText("跳转预览")).toBeNull();
  expectPage(4);

  fireEvent.pointerDown(slider, { pointerId: 2, button: 0 });
  fireEvent.change(slider, { target: { value: "6" } });
  expect(screen.getByLabelText("跳转预览").textContent).toBe("6 / 8");
  fireEvent.blur(window);
  fireEvent.pointerUp(window, { pointerId: 2 });
  expect(screen.queryByLabelText("跳转预览")).toBeNull();
  expectPage(4);
  await act(async () => fireEvent.change(slider, { target: { value: "3" } }));
  expectPage(3);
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

test.each([
  ["library_offline", "磁盘未连接"],
  ["root_missing", "找不到资料库根目录"],
  ["unsupported_format", "不支持此页面的格式"],
  ["corrupt_file", "文件已损坏"],
  ["not_found", "找不到这一页（文件可能已被移动或删除）"],
  ["io", "读取页面失败"],
  [null, "图像解码失败"],
] as const)("坏页探测 %s，点击重试可恢复", async (code, message) => {
  vi.mocked(HTMLImageElement.prototype.decode).mockRejectedValueOnce(
    new Error(),
  );
  const { invoke } = await open(3, code);
  expect(invoke).toHaveBeenCalledWith("page_probe", {
    args: { editionId, index: 3 },
  });
  expect(screen.getByRole("alert").textContent).toBe(
    `这一页无法显示：${message}`,
  );
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: "重试" })),
  );
  expect(screen.getByRole("img", { name: "第 4 页" })).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(
    invoke.mock.calls.filter(([name]) => name === "page_probe"),
  ).toHaveLength(1);
});
