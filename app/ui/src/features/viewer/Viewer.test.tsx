import { App } from "../../App";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";
import { emitMockEvent } from "../../ipc/mockEvents";
import * as desktop from "../../ipc/desktop";
import { samplePrefix } from "../../mocks/desktop";
import { finishWrites } from "../../state/pendingWrites";
import { withDeparture } from "../../state/departure";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  commands,
  EVENTS,
  pageUrl,
  type ErrorCode,
  type IpcError,
  type ProgressArgs,
  type ReadingSnapshot,
} from "../../ipc";
import { buildPerfSummary, resetPerfStats } from "../../state/perfDiag";
import { writeUiPref } from "../../state/uiPrefs";
import { LibraryStore } from "../../state/libraryStore";
import { createRef, useMemo, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { createModalStack, FeedbackContext } from "../../state/feedback";
import { Toasts, type Notice } from "../../components/Feedback";
import { Viewer, type ViewerHandle } from "./Viewer";
import { WindowButtons } from "./ReaderWindow";

const editionId = 17;
const pageCount = 8;
const rev = "ab";
const removedRev = "cd";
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
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  writeUiPref("diag.perfEnabled", "false");
  resetPerfStats();
  writeUiPref("reader.direction", "ltr");
});

// 沿用 AppFrame 的弹窗栈，把实际通知渲染到当前可交互的对话框。
function ReaderFeedback({ children }: { children: ReactNode }) {
  const [host, setHost] = useState<HTMLElement>();
  const [notices, setNotices] = useState<Notice[]>([]);
  const feedback = useMemo(
    () => ({
      report: vi.fn(),
      notify: (message: string) => setNotices([{ id: 1, message }]),
      ...createModalStack(setHost),
    }),
    [],
  );
  return (
    <FeedbackContext.Provider value={feedback}>
      {children}
      {host &&
        createPortal(
          <Toasts notices={notices} dismiss={() => setNotices([])} />,
          host,
        )}
    </FeedbackContext.Provider>
  );
}

async function open(
  startPage = 3,
  probe: ErrorCode | null = null,
  pageCount = 8,
  allowCopy = false,
  failFavorite = false,
  failWorkOnce = false,
  ads: number[] = [],
  check?: Promise<number[]>,
  saveAd?: Promise<number[]>,
) {
  const onClose = vi.fn();
  let rating: number | null = null;
  const drawer = {
    store: new LibraryStore(vi.fn()),
    refresh: 0,
    openDetail: vi.fn(),

    onChanged: vi.fn(),
    onFilterTag: vi.fn(),
  };
  const writes: ProgressArgs[] = [];
  let saved: number | undefined;
  let currentRev = rev;
  const invoke = vi.fn((name, payload) => {
    if (name === "app_window_decorations") return null;
    if (name === "plugin:window|is_maximized") return false;
    if (
      name === "plugin:window|minimize" ||
      name === "plugin:window|toggle_maximize"
    )
      return null;
    if (name === "work_get" && failWorkOnce) {
      failWorkOnce = false;
      throw new Error("读取失败");
    }
    if (name === "work_get")
      return {
        card: {
          id: 71,
          title: "合成作品",
          coverRev: "ab",
          primaryEditionId: editionId,
          format: "folder",
          status: "ok",
          pageCount,
          addedAt: 0,
          lastReadAt: null,
          rating,
        },
        editions: [
          {
            id: editionId,
            status: "ok",
            format: "folder",
            pageCount,
            sizeBytes: 0,
          },
        ],
        tags: [
          {
            tag: { id: 10, name: "示例", namespace: "author" },
            source: "folder",
          },
        ],
        series: [],
        folderPath: [],
      };
    if (name === "reading_tags_get")
      return {
        workId: 71,
        revision: "reader",
        formal: [
          {
            id: 10,
            name: "示例",
            namespace: "author",
            source: "folder",
            confirmed: true,
          },
        ],
        candidates: [
          {
            id: "trip",
            namespace: "content",
            name: "旅行",
            targetId: null,
            rawTags: ["旅行"],
            pendingIds: [],
            state: "manual",
            reason: "",
            actions: ["add", "ignore"],
            singleOnly: false,
          },
        ],
        counts: { content: 1 },
        remaining: 1,
        mode: "manual",
        canAutomatic: false,
        status: "ready",
        issues: [],
        suggestions: [],
      } satisfies ReadingSnapshot;
    if (name === "suggestions_for_work") return [];
    if (name === "work_set_rating") {
      rating = (payload as { args: import("../../ipc").SetRatingArgs }).args
        .rating;
      return null;
    }
    if (name === "favorites_of_edition")
      return saved === undefined ? [] : [{ id: 1, page: saved }];
    if (name === "favorites_add") {
      if (failFavorite) throw new Error("保存失败");
      saved = (payload as { args: ProgressArgs }).args.page;
      return { id: 1, page: saved };
    }
    if (name === "favorites_remove") {
      saved = undefined;
      return null;
    }
    if (name === "ads_removal_preview")
      return {
        editionId,
        path: "样本.cbz",
        folder: false,
        pages: ads,
        revision: rev,
      };
    if (name === "ads_remove_pages") {
      const count = ads.length;
      if (saved !== undefined) {
        const page = saved;
        saved = ads.includes(page)
          ? undefined
          : page - ads.filter((ad) => ad < page).length;
      }
      pageCount -= count;
      currentRev = removedRev;
      ads = [];
      return count;
    }
    if (name === "ads_check" && check)
      return check.then((pages) => (ads = [...ads, ...pages]));
    if (name === "ads_check" || name === "ads_pages") return ads;
    if (name === "ads_mark" || name === "ads_unmark") {
      if (saveAd) return saveAd;
      const { page } = (payload as { args: ProgressArgs }).args;
      ads =
        name === "ads_mark" ? [...ads, page] : ads.filter((p) => p !== page);
      return ads;
    }
    if (name === "edition_preview")
      return { editionId, workId: 71, pageCount, startPage, rev: currentRev };
    if (name === "edition_open") {
      expect(payload).toEqual({ args: { editionId } });
      return { editionId, workId: 71, pageCount, startPage, rev };
    }
    if (name === "progress_set") {
      writes.push((payload as { args: ProgressArgs }).args);
      return null;
    }
    if (name === "pages_info")
      return {
        name:
          "dir/" +
          String((payload as { args: ProgressArgs }).args.page + 1) +
          ".jpg",
        format: "jpeg",
        bytes: 10,
        modifiedAt: null,
      };
    if (name === "pages_reveal") return null;
    if (name === "edition_trash") return null;
    if (name === "plugin:dialog|open") return "synthetic";
    if (name === "pages_open_copy_dir") return null;
    if (name === "pages_copy_to" && allowCopy)
      return { path: "synthetic/4.jpg" };
    if (name === "pages_copy_to")
      throw {
        code: "target_in_library",
        message: "refused",
        detail: null,
        retryable: false,
      };
    if (name === "page_probe") return probe;
    if (name === "window_is_fullscreen") return false;
    if (name === "window_set_fullscreen") return null;
    throw new Error(name);
  });
  mockWindows("main");
  mockIPC(invoke, { shouldMockEvents: true });
  const handle = createRef<ViewerHandle>();
  const viewer = render(
    <Viewer
      ref={handle}
      drawer={drawer}
      editionId={editionId}
      onClose={onClose}
    />,
    { wrapper: ReaderFeedback },
  );
  await act(async () => {});
  return {
    ...viewer,
    handle,
    writes,
    onClose,
    invoke,
    drawer,
    rescan() {
      currentRev = removedRev;
      viewer.rerender(
        <Viewer
          ref={handle}
          drawer={{ ...drawer, refresh: 1 }}
          editionId={editionId}
          onClose={onClose}
        />,
      );
    },
  };
}

test("末尾页最多等两秒，迟到的检查仍会隐藏广告", async () => {
  vi.useFakeTimers();
  let finish!: (pages: number[]) => void;
  const check = new Promise<number[]>((resolve) => {
    finish = resolve;
  });
  await open(12, null, 13, false, false, false, [], check);
  await act(() => vi.advanceTimersByTimeAsync(1999));
  expect(screen.queryByText("正在检查广告页…")).toBeNull();
  expect(screen.getByText("正在加载页面…").className).toBe("viewer-loading");
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(screen.queryByText("正在检查广告页…")).toBeNull();
  await act(async () => finish([12]));
  expect(screen.getByText("[12/12]")).toBeTruthy();
});

test("末尾广告检查阻塞翻页时，呈现计时包含检查等待", async () => {
  vi.useFakeTimers();
  writeUiPref("diag.perfEnabled", "true");
  let finish!: (pages: number[]) => void;
  const check = new Promise<number[]>((resolve) => {
    finish = resolve;
  });
  await open(0, null, 20, false, false, false, [], check);
  resetPerfStats();
  press("End");
  expect(screen.getByRole("img", { name: "第 1 页" })).toBeTruthy();
  await act(() => vi.advanceTimersByTimeAsync(500));
  expect(JSON.parse(buildPerfSummary()).displayMs.count).toBe(0);
  await act(async () => finish([]));
  expect(screen.getByRole("img", { name: "第 20 页" })).toBeTruthy();
  expect(JSON.parse(buildPerfSummary()).displayMs).toMatchObject({
    count: 1,
    max: 500,
  });
});

test("标记命令返回前即隐藏当前页，不等待末尾检查", async () => {
  let finish!: (pages: number[]) => void;
  const save = new Promise<number[]>((resolve) => {
    finish = resolve;
  });
  await open(0, null, 8, false, false, false, [], new Promise(() => {}), save);
  press("a");
  expect(screen.getByText("[1/7]")).toBeTruthy();
  expect(screen.queryByText("正在检查广告页…")).toBeNull();
  await act(async () => finish([0]));
  expect(screen.getByText("[1/7]")).toBeTruthy();
});

test("标记失败后回到原页，恢复总页数", async () => {
  let fail!: (error: Error) => void;
  const save = new Promise<number[]>((_, reject) => {
    fail = reject;
  });
  await open(2, null, 8, false, false, false, [], undefined, save);
  press("a");
  expect(screen.getByText("[3/7]")).toBeTruthy();
  expect(await screen.findByRole("img", { name: "第 4 页" })).toBeTruthy();
  await act(async () => fail(new Error("保存失败")));
  expect(screen.getByText("[3/8]")).toBeTruthy();
  expect(await screen.findByRole("img", { name: "第 3 页" })).toBeTruthy();
});

test("取消广告标记立即生效，失败时恢复原标记", async () => {
  let fail!: (error: Error) => void;
  const save = new Promise<number[]>((_, reject) => {
    fail = reject;
  });
  await open(0, null, 8, false, false, false, [1], undefined, save);
  fireEvent.click(viewOption("显示广告页"));
  await act(async () => press("ArrowRight"));
  expect(screen.getByText("广告").className).toBe("viewer-ad-badge");
  press("a");
  expect(screen.queryByText("广告")).toBeNull();
  expect(screen.queryByText("正在检查广告页…")).toBeNull();
  await act(async () => fail(new Error("保存失败")));
  expect(screen.getByText("广告").className).toBe("viewer-ad-badge");
});

test("检查期间手动标记后仍隐藏后台新识别的其他广告", async () => {
  let finish!: (pages: number[]) => void;
  const check = new Promise<number[]>((resolve) => {
    finish = resolve;
  });
  await open(0, null, 8, false, false, false, [], check);
  await act(async () => press("a"));
  expect(screen.getByText("[1/7]")).toBeTruthy();
  expect(screen.queryByText("正在检查广告页…")).toBeNull();
  await act(async () => finish([7]));
  expect(screen.getByText("[1/6]")).toBeTruthy();
});

test("跳过广告、原始页收藏、页面列表和 A 切换标记", async () => {
  const { invoke } = await open(0, null, 8, false, false, false, [1]);
  expect(screen.getByText("[1/7]")).toBeTruthy();
  press("ArrowRight");
  expect(screen.getByText("[2/7]")).toBeTruthy();
  await act(async () => press("b"));
  expect(invoke).toHaveBeenCalledWith("favorites_add", {
    args: { editionId, page: 2 },
  });
  press("g");
  expect(screen.getByText("广告").closest("button")?.style.opacity).toBe(
    "0.55",
  );
  press("Escape");
  fireEvent.click(viewOption("显示广告页"));
  expectPage(3);
  await act(async () => press("ArrowLeft"));
  expect(screen.getByText("广告").className).toBe("viewer-ad-badge");
  await act(async () => press("A"));
  expect(invoke).toHaveBeenCalledWith("ads_unmark", {
    args: { editionId, page: 1 },
  });
  expect(screen.queryByText("广告")).toBeNull();
  await act(async () => press("a"));
  expect(invoke).toHaveBeenCalledWith("ads_mark", {
    args: { editionId, page: 1 },
  });
  expect(screen.getByText("广告").className).toBe("viewer-ad-badge");
  fireEvent.click(viewOption("显示广告页"));
  expect(screen.getByText("[2/7]")).toBeTruthy();
});

test("隐藏广告后的进度条、保存进度和双页使用正确的索引", async () => {
  vi.useFakeTimers();
  const { writes, container } = await open(
    0,
    null,
    8,
    false,
    false,
    false,
    [0, 2, 7],
  );
  const slider = screen.getByRole("slider", { name: "阅读进度" });
  expect(slider.getAttribute("max")).toBe("5");
  expect(screen.getByText("[1/5]")).toBeTruthy();
  press("ArrowRight");
  await act(async () => vi.advanceTimersByTimeAsync(501));
  expect(writes).toContainEqual({ editionId, page: 3 });
  await act(async () => press("d"));
  await act(async () => press("d"));
  expect(screen.getByText("[2-3/5]")).toBeTruthy();
  expect(
    Array.from(container.querySelectorAll(".viewer-page img"), (img) =>
      img.getAttribute("src"),
    ),
  ).toEqual([pageUrl(editionId, 3, rev), pageUrl(editionId, 4, rev)]);
});

test("收藏菜单和 B 切换收藏、显示实心图标并从本作品收藏跳页", async () => {
  const { invoke } = await open();
  fireEvent.click(button("收藏"));
  fireEvent.click(screen.getByRole("menuitem", { name: /收藏这一页/ }));
  const mark = await screen.findByRole("img", { name: "已收藏" });
  expect(mark.getAttribute("fill")).toBe("currentColor");
  expect(invoke).toHaveBeenCalledWith("favorites_add", {
    args: { editionId, page: 3 },
  });
  press("End");
  expectPage(8);
  fireEvent.click(button("收藏"));
  fireEvent.click(screen.getByRole("menuitem", { name: "第 4 页" }));
  expectPage(4);
  fireEvent.click(button("收藏"));
  fireEvent.click(screen.getByRole("menuitem", { name: /取消收藏/ }));
  await act(async () => {});
  expect(screen.queryByRole("img", { name: "已收藏" })).toBeNull();
  await act(async () => press("b"));
  expect(screen.getByRole("img", { name: "已收藏" })).toBeTruthy();
  await act(async () => press("B"));
  expect(screen.queryByRole("img", { name: "已收藏" })).toBeNull();
});

function press(key: string) {
  fireEvent.keyDown(document.activeElement ?? document.body, { key });
}

function button(name: string) {
  return screen.getByRole("button", { name });
}
function viewOption(name: string) {
  fireEvent.click(context().getByRole("menuitem", { name: "视图" }));
  return screen.getByRole("menuitemcheckbox", { name });
}
function expectPage(page: number) {
  expect(screen.getByText("[" + page + "/" + pageCount + "]")).toBeTruthy();
}
const viewport = () => screen.getByRole("region", { name: "阅读页面" });
const range = (label: string) =>
  screen.getByText("[" + label.replace("–", "-") + "/8]");

test("双页从第二页恢复时 B 收藏阅读方向的第一页", async () => {
  writeUiPref("reader.spread", "double");
  writeUiPref("reader.direction", "rtl");
  const { invoke } = await open(4);
  await act(async () => press("b"));
  expect(invoke).toHaveBeenCalledWith("favorites_add", {
    args: { editionId, page: 3 },
  });
});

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
  const cover = viewOption("封面单独");
  await act(async () => fireEvent.click(cover));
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
  expect(range("3–4")).toBeTruthy();
  await act(async () => press("D"));
  expect(range("2–3")).toBeTruthy();
  await act(async () => press("D"));
  expectPage(3);
  await act(async () => press("D"));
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
  fireEvent.click(button("页面列表"));
  const input = screen.getByRole("spinbutton", { name: "跳转页码" });
  for (const key of ["D", "F", "F11", "ArrowRight"])
    expect(fireEvent.keyDown(input, { key })).toBe(true);
  expectPage(5);
  expect(stage.classList.contains("viewer-fit-window")).toBe(true);
  expect(screen.getByRole<HTMLInputElement>("slider").value).toBe("5");
});

test("适宽模式等待当前屏解码，滚轮才可翻页", async () => {
  vi.useFakeTimers();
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
  await act(() => vi.advanceTimersByTimeAsync(300));
  expect(screen.getByRole("status").textContent).toBe(
    "正在加载第 5 页… 当前显示第 4 页",
  );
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
  fireEvent.click(viewOption("翻页动画"));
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

test.each([false, true])(
  "全屏状态 %s 下四边独立悬停，移出 600ms 隐藏，静止 1 秒隐藏指针",
  async (full) => {
    vi.useFakeTimers();
    const { container } = await open();
    const layout = container.querySelector<HTMLElement>(".viewer-layout")!;
    vi.spyOn(layout, "getBoundingClientRect").mockReturnValue(
      new DOMRect(0, 0, 900, 600),
    );
    const visible = () =>
      Array.from(
        layout.querySelectorAll<HTMLElement>(
          '[data-edge][data-hidden="false"]',
        ),
        (item) => item.dataset.edge,
      );
    const wait = (n: number) => act(() => vi.advanceTimersByTimeAsync(n));
    const move = (clientX: number, clientY: number) =>
      fireEvent.mouseMove(viewport(), { clientX, clientY });
    // 打开后控件立即隐藏，不再先显示 2 秒。
    expect(visible()).toEqual([]);
    expect(
      layout.querySelectorAll(
        '[data-hidden="true"] button,button[data-hidden="true"],[data-hidden="true"] input',
      ).length,
    ).toBeGreaterThan(10);
    if (full) await act(async () => press("F11"));
    for (const [x, y, edge] of [
      [450, 47, "top"],
      [450, 520, "bottom"],
      [63, 300, "left"],
      [837, 300, "right"],
    ] as const) {
      move(x, y);
      await wait(1200);
      expect(visible()).toEqual([edge]);
      expect(layout.dataset.hidden).toBe("false");
      move(450, 300);
      await wait(599);
      expect(visible()).toEqual([edge]);
      await wait(1);
      expect(visible()).toEqual([]);
      await wait(399);
      expect(layout.dataset.hidden).toBe("false");
      await wait(1);
      expect(layout.dataset.hidden).toBe("true");
    }
    fireEvent.keyDown(viewport(), { key: "Tab", shiftKey: true });
    act(() => button("关闭").focus());
    await wait(2500);
    expect(visible()).toEqual(["top"]);
    act(() => screen.getByRole("slider").focus());
    await wait(2000);
    expect(visible()).toEqual(["bottom"]);
    act(() => viewport().focus());
    expect(visible()).toEqual([]);
    fireEvent.click(button("文件"));
    act(() => viewport().focus());
    await wait(2000);
    expect(visible()).toEqual(["top"]);
    press("Escape");
    expect(visible()).toEqual([]);
  },
);

test("鼠标点击后不保留焦点，拖动期间保留进度条，跳页面板可关闭", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const toolbar = container.querySelector(".viewer-toolbar")!;
  const progress = container.querySelector(".viewer-progress")!;
  const animation = viewOption("翻页动画");
  act(() => animation.focus());
  fireEvent.click(animation, { detail: 1 });
  expect(document.activeElement).toBe(viewport());
  expect(localStorage.getItem(samplePrefix + "reader.animation")).toBe("false");
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(toolbar.getAttribute("data-hidden")).toBe("true");
  await act(async () => press("F11"));
  const slider = screen.getByRole("slider");
  fireEvent.pointerDown(slider, { pointerId: 1, button: 0 });
  act(() => slider.focus());
  fireEvent.change(slider, { target: { value: "6" } });
  act(() => viewport().focus());
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(progress.getAttribute("data-hidden")).toBe("false");
  await act(async () => fireEvent.pointerUp(window, { pointerId: 1 }));
  expectPage(6);
  expect(document.activeElement).toBe(viewport());
  expect(progress.getAttribute("data-hidden")).toBe("true");
  press("2");
  expect(screen.getByRole("spinbutton")).toBeTruthy();
  expect(progress.getAttribute("data-hidden")).toBe("false");
  press("Escape");
  expect(progress.getAttribute("data-hidden")).toBe("true");
  expect(progress.parentElement).toBe(
    container.querySelector(".viewer-layout"),
  );
});

test("底栏顺序、实际比例缩放、滚轮、旋转和拖动不翻页", async () => {
  const { container } = await open();
  const footer = container.querySelector("footer")!;
  expect(
    Array.from(footer.querySelectorAll("button,input"), (item) =>
      item.getAttribute("aria-label"),
    ),
  ).toEqual([
    "打开所在位置",
    "页面列表",
    "缩小",
    "切换适应方式，当前适应窗口",
    "放大",
    "旋转",
    "单双页，当前单页",
    "阅读方向，当前从左到右",
    "收藏这一页",
    "评分",
    "上一页",
    "下一页",
    "阅读进度",
  ]);
  const stage = viewport();
  stage.dataset.scale = "72";
  const ctrl = (key: string) =>
    fireEvent.keyDown(stage, { key, ctrlKey: true });
  ctrl("=");
  expect(footer.textContent).toContain("75%");
  ctrl("-");
  expect(footer.textContent).toContain("67%");
  const wheel = new WheelEvent("wheel", { deltaY: -100, cancelable: true });
  Object.defineProperty(wheel, "ctrlKey", { value: true });
  fireEvent(stage, wheel);
  expect(footer.textContent).toContain("75%");
  press("r");
  expect(
    container.querySelector(".viewer-frame")?.getAttribute("data-rotation"),
  ).toBe("90");
  vi.spyOn(stage, "setPointerCapture").mockImplementation(() => {});
  fireEvent.pointerDown(stage, { button: 0, pointerId: 1, clientX: 100 });
  fireEvent.pointerMove(stage, { pointerId: 1, clientX: 60 });
  fireEvent.lostPointerCapture(stage, { pointerId: 1 });
  fireEvent.click(stage, { clientX: 400 });
  expectPage(4);
  await act(async () => press("ArrowRight"));
  expectPage(5);
  expect(footer.textContent).toContain("75%");
  ctrl("0");
  expect(footer.textContent).toContain("适应窗口");
});

test("300 页列表只加载当前范围，滚动取消旧地址，点选跳页", async () => {
  const { container } = await open(120, null, 300);
  press("g");
  const strip = container.querySelector<HTMLElement>(".viewer-strip")!;
  expect(strip.querySelectorAll("img")).toHaveLength(21);
  expect(strip.querySelector('[aria-current="page"]')?.textContent).toBe("121");
  const first = strip.querySelector("img")!;
  strip.scrollLeft = 132 * 250;
  fireEvent.scroll(strip);
  expect(first.hasAttribute("src")).toBe(false);
  await act(async () => fireEvent.click(button("251")));
  expect(screen.queryByRole("spinbutton")).toBeNull();
  expect(screen.getByText("[251/300]")).toBeTruthy();
  fireEvent.click(button("页面列表"));
  fireEvent.click(container.querySelector(".viewer-dismiss")!);
  expect(screen.queryByRole("spinbutton")).toBeNull();
});

test("页名、双页首图、菜单键盘选择、信息、复制拒绝", async () => {
  const { invoke, container } = await open();
  expect(container.querySelector("h2")?.title).toBe("查看器 › 4.jpg [4/8]");
  await act(async () => press("d"));
  await act(async () => press("d"));
  expect(container.querySelector("h2")?.title).toBe("查看器 › 4.jpg [4-5/8]");
  fireEvent.click(button("文件"));
  expect(document.activeElement?.textContent).toBe("打开所在位置");
  await act(async () => fireEvent.click(document.activeElement!));
  expect(invoke).toHaveBeenCalledWith("pages_reveal", {
    args: { editionId, page: 3 },
  });
  press("i");
  expect(screen.getByRole("region", { name: "图像信息" })).toBeTruthy();
  expect(screen.getByText("jpeg")).toBeTruthy();
  press("Escape");
  fireEvent.click(button("文件"));
  press("End");
  press("ArrowUp");
  expect(document.activeElement?.textContent).toBe("移到回收站");
  press("ArrowUp");
  expect(document.activeElement?.textContent).toBe("复制到…");
  await act(async () => fireEvent.click(document.activeElement!));
  expect(invoke).toHaveBeenCalledWith("pages_copy_to", {
    args: { editionId, page: 3, dir: "synthetic" },
  });
  expect(screen.getByText("不能复制到资料库里面")).toBeTruthy();
  expect(localStorage.getItem(samplePrefix + "reader.copyDir")).toBe(
    "synthetic",
  );
});
test("固定工具栏后两处控件保持显示，图标按钮均有提示和可访问名称", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const layout = container.querySelector(".viewer-layout");
  const toolbar = container.querySelector(".viewer-toolbar");
  const progress = container.querySelector(".viewer-progress");
  const iconButtons = Array.from(
    layout?.querySelectorAll("button") ?? [],
  ).filter((button) => button.querySelector("svg"));
  expect(iconButtons).toHaveLength(19);
  for (const button of iconButtons) {
    expect(button.getAttribute("aria-label")).toBeTruthy();
    expect(button.title || button.querySelector(".viewer-hint")).toBeTruthy();
  }
  const pin = screen.getByRole("button", { name: "固定工具栏" });
  expect(pin.getAttribute("aria-pressed")).toBe("false");
  fireEvent.click(pin);
  expect(pin.getAttribute("aria-pressed")).toBe("true");
  expect(layout?.getAttribute("data-pinned")).toBe("true");
  expect(localStorage.getItem(samplePrefix + "reader.pinned")).toBe("true");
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

test("适应比例超出手动档位时，缩放不会反向跳档", async () => {
  await open();
  const stage = viewport();
  stage.dataset.scale = "12";
  fireEvent.click(button("缩小"));
  expect(button("切换适应方式，当前适应窗口")).toBeTruthy();
  fireEvent.click(button("放大"));
  expect(button("切换适应方式，当前25%")).toBeTruthy();
  press("f");
  stage.dataset.scale = "500";
  fireEvent.click(button("放大"));
  expect(button("切换适应方式，当前适应窗口")).toBeTruthy();
  fireEvent.click(button("缩小"));
  expect(button("切换适应方式，当前400%")).toBeTruthy();
});

test("进度条有焦点时保留方向键，F11 和 Esc 仍可用", async () => {
  const { onClose } = await open();
  const slider = screen.getByRole("slider");
  act(() => slider.focus());
  expect(fireEvent.keyDown(slider, { key: "ArrowRight" })).toBe(true);
  await act(async () => press("F11"));
  expect(button("退出全屏")).toBeTruthy();
  await act(async () => press("Escape"));
  expect(button("全屏")).toBeTruthy();
  expect(onClose).not.toHaveBeenCalled();
  await act(async () => press("Escape"));
  expect(onClose).toHaveBeenCalledOnce();
});

test("全屏按钮与 F11 进入后双击标题退出，中键阻止自动滚屏且仅切换一次", async () => {
  const { invoke, container } = await open();
  const title = container.querySelector(".viewer-toolbar h2")!;
  for (const enter of [
    () => fireEvent.click(button("全屏")),
    () => press("F11"),
  ]) {
    await act(async () => {
      enter();
    });
    fireEvent.doubleClick(button("退出全屏"));
    expect(button("退出全屏")).toBeTruthy();
    await act(async () => {
      fireEvent.doubleClick(title);
    });
    expect(invoke).toHaveBeenCalledWith("window_set_fullscreen", {
      args: { fullscreen: false },
    });
    expect(button("全屏")).toBeTruthy();
  }
  for (const label of ["退出全屏", "全屏"]) {
    await act(async () => {
      expect(fireEvent.mouseDown(viewport(), { button: 1 })).toBe(false);
      fireEvent(
        viewport(),
        new MouseEvent("auxclick", { button: 1, bubbles: true }),
      );
    });
    expect(button(label)).toBeTruthy();
  }
});

test("混合分辨率双页等比等高，原始大小清除归一化，手动缩放恢复", async () => {
  writeUiPref("reader.spread", "double");
  await open();
  const images = viewport().querySelectorAll("img");
  expect(images).toHaveLength(2);
  images.forEach((image, i) =>
    Object.defineProperties(image, {
      naturalWidth: { value: i ? 600 : 2400 },
      naturalHeight: { value: i ? 900 : 3600 },
    }),
  );
  fireEvent.load(images[1]);
  const sizes = () =>
    Array.from(images, (image) => [image.style.width, image.style.height]);
  const aligned = [
    ["2400px", "3600px"],
    ["2400px", "3600px"],
  ];
  expect(sizes()).toEqual(aligned);
  press("f");
  expect(sizes()).toEqual(aligned);
  press("f");
  expect(sizes()).toEqual([
    ["", ""],
    ["", ""],
  ]);
  fireEvent.click(button("放大"));
  expect(sizes()).toEqual(aligned);
});

test("F11 调用全屏，第一次 Esc 退出全屏，第二次 Esc 才关闭", async () => {
  const { invoke, onClose, container } = await open();
  await act(async () => press("F11"));
  expect(invoke).toHaveBeenCalledWith("window_set_fullscreen", {
    args: { fullscreen: true },
  });
  expect(screen.getByRole("button", { name: "退出全屏" })).toBeTruthy();
  expect(container.querySelector("header[data-tauri-drag-region]")).toBeNull();
  expect(screen.queryByRole("button", { name: "最小化" })).toBeNull();
  expect(screen.queryByRole("button", { name: "最大化" })).toBeNull();
  await act(async () => press("Escape"));
  expect(invoke).toHaveBeenCalledWith("window_set_fullscreen", {
    args: { fullscreen: false },
  });
  expect(
    container.querySelector("header[data-tauri-drag-region]"),
  ).toBeTruthy();
  expect(button("最小化")).toBeTruthy();
  expect(button("最大化")).toBeTruthy();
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
    [() => fireEvent.click(button("右侧下一页")), 6],
    [() => fireEvent.click(button("左侧上一页")), 5],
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
  const left = button("左侧上一页");
  const right = button("右侧下一页");
  expect(viewOption("从左到右").getAttribute("aria-checked")).toBe("true");
  fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "从右到左" }));
  expect(viewport().dir).toBe("rtl");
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
  expect(viewport().dir).toBe("rtl");
});

test("存储不可用时默认左到右，并可在本次阅读中切换", async () => {
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
    throw new Error();
  });
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new Error();
  });
  await open();
  expect(viewOption("从左到右").getAttribute("aria-checked")).toBe("true");
  fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "从右到左" }));
  expect(viewport().dir).toBe("rtl");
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
  expect(screen.getByLabelText("跳转预览").textContent).toBe("2/8");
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
  expect(screen.getByLabelText("跳转预览").textContent).toBe("6/8");
  fireEvent.blur(window);
  fireEvent.pointerUp(window, { pointerId: 2 });
  expect(screen.queryByLabelText("跳转预览")).toBeNull();
  expectPage(4);
  await act(async () => fireEvent.change(slider, { target: { value: "3" } }));
  expectPage(3);
});

test("切库进度失败保留阅读器和当前页，重试写入成功才继续", async () => {
  const { writes, onClose } = await open();
  const next = vi.fn(async () => {});
  vi.spyOn(commands, "progressSet").mockRejectedValueOnce(
    new Error("进度写入失败"),
  );
  await act(async () => press("ArrowRight"));
  await act(async () => {
    await expect(withDeparture(next)).rejects.toThrow("阅读进度未保存");
  });
  expect(next).not.toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog", { name: "查看器" })).toBeTruthy();
  await act(async () => {
    expect(await withDeparture(next)).toBe(true);
  });
  expect(next).toHaveBeenCalledTimes(1);
  expect(writes.at(-1)).toEqual({ editionId, page: 4 });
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

test("按双页整体旋转适配，缩放从测得比例开始", async () => {
  writeUiPref("reader.spread", "double");
  await open();
  const stage = viewport();
  const spread = stage.querySelector<HTMLElement>(".viewer-spread")!;
  Object.defineProperties(stage, {
    clientWidth: { value: 900 },
    clientHeight: { value: 600 },
  });
  Object.defineProperties(spread, {
    offsetWidth: { value: 1200 },
    offsetHeight: { value: 800 },
  });
  press("r");
  expect(stage.dataset.scale).toBe("50");
  expect(spread.parentElement?.style.width).toBe("400px");
  expect(spread.parentElement?.style.height).toBe("600px");
  expect(spread.style.transform).toContain("rotate(90deg)");
  fireEvent.click(button("放大"));
  expect(button("切换适应方式，当前67%")).toBeTruthy();
  fireEvent.click(button("切换适应方式，当前67%"));
  expect(stage.dataset.scale).toBe("50");
  press("r");
  expect(stage.dataset.scale).toBe("75");
});

test("双页复制首图为 PNG，复制到目录后能打开并记住位置", async () => {
  writeUiPref("reader.spread", "double");
  writeUiPref("reader.direction", "rtl");
  const { invoke } = await open(4, null, 8, true);
  const first = screen.getByRole("img", { name: "第 4 页" });
  Object.defineProperties(first, {
    naturalWidth: { value: 800 },
    naturalHeight: { value: 1200 },
  });
  const drawImage = vi.fn();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    drawImage,
  } as unknown as CanvasRenderingContext2D);
  const png = new Blob(["synthetic"], { type: "image/png" });
  vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation(
    (callback, type) => {
      expect(type).toBe("image/png");
      callback(png);
    },
  );
  const write = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal(
    "ClipboardItem",
    class {
      constructor(public data: Record<string, Blob>) {}
    },
  );
  vi.spyOn(navigator, "clipboard", "get").mockReturnValue({
    write,
  } as unknown as Clipboard);
  fireEvent.click(button("文件"));
  await act(async () =>
    fireEvent.click(screen.getByRole("menuitem", { name: "复制图片" })),
  );
  expect(drawImage).toHaveBeenCalledWith(first, 0, 0);
  expect(write).toHaveBeenCalledWith([{ data: { "image/png": png } }]);
  expect(screen.getByText("已复制图片")).toBeTruthy();
  for (let i = 0; i < 2; i++) {
    fireEvent.click(button("文件"));
    await act(async () =>
      fireEvent.click(screen.getByRole("menuitem", { name: "复制到…" })),
    );
  }
  expect(invoke).toHaveBeenCalledWith("plugin:dialog|open", {
    options: { directory: true, multiple: false, defaultPath: "synthetic" },
  });
  expect(invoke).toHaveBeenCalledWith("pages_copy_to", {
    args: { editionId, page: 3, dir: "synthetic" },
  });
  await act(async () => fireEvent.click(button("打开文件夹")));
  expect(invoke).toHaveBeenCalledWith("pages_open_copy_dir", {
    args: { path: "synthetic/4.jpg" },
  });
});

test("双页等待 300 ms 才显示一个加载提示", async () => {
  vi.useFakeTimers();
  writeUiPref("reader.spread", "double");
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(
    () => new Promise(() => {}),
  );
  const { container } = await open();
  expect(container.querySelectorAll(".viewer-page")).toHaveLength(2);
  await act(() => vi.advanceTimersByTimeAsync(299));
  expect(screen.queryByText("正在加载页面…")).toBeNull();
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(screen.getAllByText("正在加载页面…")).toHaveLength(1);
});

test("顶栏保留图钉，底栏直接切换，提示当前及下一项", async () => {
  const { container } = await open();
  const top = within(container.querySelector("header")!);
  const bottom = within(container.querySelector("footer")!);
  expect(top.getByRole("button", { name: "固定工具栏" })).toBeTruthy();
  expect(
    top.queryByRole("button", { name: /适应方式|单双页|阅读方向/ }),
  ).toBeNull();
  expect(bottom.queryByRole("button", { name: "视图" })).toBeNull();
  for (const [name, text, key] of [
    ["切换适应方式，当前适应窗口", "当前：适应窗口，点击切换为 适应宽度", "F"],
    ["单双页，当前单页", "当前：单页，点击切换为 双页", "D"],
    ["阅读方向，当前从左到右", "当前：从左到右，点击切换为 从右到左", ""],
  ]) {
    const node = bottom.getByRole("button", { name });
    expect(node.textContent).toContain(text);
    if (key) expect(node.querySelector("kbd")?.textContent).toBe(key);
  }
  fireEvent.click(button("单双页，当前单页"));
  expect(range("3-4")).toBeTruthy();
});

test("星形收藏成功、取消和两秒提示", async () => {
  vi.useFakeTimers();
  const { invoke } = await open();
  await act(async () => fireEvent.click(button("收藏这一页")));
  expect(invoke).toHaveBeenCalledWith("favorites_add", {
    args: { editionId, page: 3 },
  });
  expect(button("取消收藏").getAttribute("aria-pressed")).toBe("true");
  expect(screen.getByText("已收藏这一页")).toBeTruthy();
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.queryByText("已收藏这一页")).toBeNull();
  await act(async () => fireEvent.click(button("取消收藏")));
  expect(screen.getByText("已取消收藏")).toBeTruthy();
  expect(button("收藏这一页").getAttribute("aria-pressed")).toBe("false");
});
test("收藏失败恢复空心星形", async () => {
  const { invoke } = await open(3, null, 8, false, true);
  await act(async () => fireEvent.click(button("收藏这一页")));
  expect(invoke).toHaveBeenCalledWith("favorites_add", {
    args: { editionId, page: 3 },
  });
  expect(button("收藏这一页").getAttribute("aria-pressed")).toBe("false");
  expect(button("收藏这一页").querySelector("svg")?.dataset.icon).toBe(
    "bookmark",
  );
  expect(screen.queryByRole("img", { name: "已收藏" })).toBeNull();
  expect(screen.queryByText("已收藏这一页")).toBeNull();
});

test("标签面板只在打开时读取，关闭后保留双页、缩放、滚动和阅读焦点", async () => {
  writeUiPref("reader.spread", "double");
  const { invoke, onClose } = await open(3);
  const reads = () =>
    invoke.mock.calls.filter(([name]) => name === "reading_tags_get");
  await act(async () => press("ArrowRight"));
  expect(range("6–7")).toBeTruthy();
  expect(reads()).toHaveLength(0);

  fireEvent.click(button("放大"));
  const zoom = screen
    .getByRole("button", { name: /切换适应方式，当前\d+%/u })
    .getAttribute("aria-label")!;
  const stage = viewport();
  stage.scrollTop = 97;
  stage.scrollLeft = 65;
  await act(async () => fireEvent.click(button("作品标签"), { detail: 1 }));
  const panel = screen.getByRole("dialog", { name: "作品标签" });
  expect(reads()).toEqual([["reading_tags_get", { args: { workId: 71 } }]]);
  expect(
    within(panel).queryByRole("button", { name: "进入详情页" }),
  ).toBeNull();
  const close = button("关闭标签");
  close.focus();
  press("ArrowLeft");
  press("d");
  fireEvent.keyDown(close, { key: "-", ctrlKey: true });
  fireEvent.wheel(panel, { deltaY: 100 });
  fireEvent.wheel(stage, { deltaY: 100, ctrlKey: true });
  fireEvent.click(stage, { clientX: 200 });
  press("Escape");
  expect(panel.isConnected).toBe(false);
  expect(document.activeElement).toBe(stage);
  expect(stage.scrollTop).toBe(97);
  expect(stage.scrollLeft).toBe(65);
  expect(button(zoom)).toBeTruthy();
  expect(range("6–7")).toBeTruthy();
  expect(onClose).not.toHaveBeenCalled();
  await act(async () => press("ArrowLeft"));
  expect(range("4–5")).toBeTruthy();
  expect(reads()).toHaveLength(1);
  expect(
    invoke.mock.calls.some(([name]) => name === "reading_tags_submit"),
  ).toBe(false);
});

test("关闭标签后再收到可自动采纳的快照，不提交或打断下一页", async () => {
  const { invoke, onClose } = await open();
  const get = commands.readingTagsGet;
  let resolve!: () => void;
  const pending = new Promise<void>((done) => {
    resolve = done;
  });
  const read = vi
    .spyOn(commands, "readingTagsGet")
    .mockImplementationOnce(async (args) => {
      const snapshot = await get(args);
      await pending;
      return { ...snapshot, mode: "learning", canAutomatic: true };
    });
  await act(async () => fireEvent.click(button("作品标签")));
  expect(read).toHaveBeenCalledOnce();
  fireEvent.click(button("关闭标签"));
  await act(async () => press("ArrowRight"));
  await act(async () => resolve());
  expectPage(5);
  expect(screen.queryByRole("dialog", { name: "作品标签" })).toBeNull();
  expect(read).toHaveBeenCalledOnce();
  expect(
    invoke.mock.calls.some(([name]) => name === "reading_tags_submit"),
  ).toBe(false);
  expect(onClose).not.toHaveBeenCalled();
});

test("保存标签时可继续阅读，离库仍要等待这次写入并处理失败", async () => {
  const { onClose } = await open();
  vi.spyOn(desktop, "boundLibrary").mockReturnValue({
    ...desktop.boundLibrary(),
  });
  let fail!: () => void;
  const write = vi.spyOn(commands, "readingTagsSubmit").mockImplementationOnce(
    () =>
      new Promise<never>((_, reject) => {
        fail = () => reject(new Error("合成保存失败"));
      }),
  );
  await act(async () => fireEvent.click(button("作品标签")));
  fireEvent.click(screen.getByRole("button", { name: /作品自带标签/u }));
  fireEvent.click(button("添加 旅行"));
  expect(write).toHaveBeenCalledOnce();
  fireEvent.click(button("关闭标签"));
  const saved = finishWrites();
  await act(async () => press("ArrowRight"));
  expectPage(5);
  fail();
  await expect(saved).rejects.toThrow("合成保存失败");
  expect(screen.queryByRole("dialog", { name: "作品标签" })).toBeNull();
  expect(onClose).not.toHaveBeenCalled();
  expect(write).toHaveBeenCalledOnce();
});

async function pendingReaderTag() {
  const { onClose } = await open();
  vi.spyOn(desktop, "boundLibrary").mockReturnValue({
    ...desktop.boundLibrary(),
  });
  const snapshot = await commands.readingTagsGet({ workId: 71 });
  const saved = {
    snapshot: {
      ...snapshot,
      revision: "saved",
      formal: [
        ...snapshot.formal,
        {
          id: 11,
          name: "旅行",
          namespace: "content" as const,
          source: "manual",
          confirmed: true,
        },
      ],
      remaining: 0,
      counts: {},
      candidates: [],
    },
    applied: "committed" as const,
    prompts: [],
  };
  let fail!: () => void;
  let succeed!: () => void;
  const write = vi
    .spyOn(commands, "readingTagsSubmit")
    .mockImplementationOnce(
      () =>
        new Promise<typeof saved>((resolve, reject) => {
          fail = () =>
            reject({
              code: "timeout",
              retryable: true,
              message: "合成写入超时",
              detail: null,
            } satisfies IpcError);
          succeed = () => resolve(saved);
        }),
    )
    .mockResolvedValue(saved);
  await act(async () => fireEvent.click(button("作品标签")));
  fireEvent.click(screen.getByRole("button", { name: /作品自带标签/u }));
  fireEvent.click(button("添加 旅行"));
  expect(write).toHaveBeenCalledOnce();
  fireEvent.click(button("关闭标签"));
  await act(async () => press("ArrowRight"));
  expectPage(5);
  expect(onClose).not.toHaveBeenCalled();
  return { write, fail, succeed, snapshot };
}

test("关闭面板后保存失败在阅读器提示，重开同作由用户按原操作号重试", async () => {
  const { write, fail } = await pendingReaderTag();
  const original = structuredClone(write.mock.calls[0][0]);
  expect(original.operationId).toBeTruthy();
  await act(async () => fail());
  const reader = screen.getByRole("dialog", { name: "查看器" });
  const notices = within(reader).getByLabelText("通知");
  expect(within(notices).getByRole("status").textContent).toContain(
    "标签未能保存",
  );
  expectPage(5);
  await act(async () => fireEvent.click(button("作品标签")));
  expect(write).toHaveBeenCalledOnce();
  const panel = within(screen.getByRole("dialog", { name: "作品标签" }));
  expect(panel.getByRole("alert").textContent).toContain("上次标签保存未确认");
  await act(async () => fireEvent.click(button("重试保存")));
  expect(write).toHaveBeenCalledTimes(2);
  expect(write.mock.calls[1][0]).toEqual(original);
  expect(screen.queryByRole("button", { name: "重试保存" })).toBeNull();
  expect(
    within(panel.getByLabelText("通知")).getByText(/已添加到本作/u),
  ).toBeTruthy();
  expect(panel.getAllByText(/已添加到本作/u)).toHaveLength(1);
  expect(panel.queryByRole("region", { name: "作品自带标签" })).toBeNull();
  fireEvent.click(button("关闭标签"));
  expectPage(5);
});

test("同作保存未决时重开，显示保存中并阻止重复自动提交", async () => {
  const { write, succeed, snapshot } = await pendingReaderTag();
  vi.spyOn(commands, "readingTagsGet").mockResolvedValue({
    ...snapshot,
    mode: "learning",
    canAutomatic: true,
  });
  await act(async () => fireEvent.click(button("作品标签")));
  expect(screen.getByText(/正在保存标签/u)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "重试保存" })).toBeNull();
  expect(write).toHaveBeenCalledOnce();
  await act(async () => succeed());
  expect(screen.queryByText(/正在保存标签/u)).toBeNull();
  expect(write).toHaveBeenCalledOnce();
  fireEvent.click(button("关闭标签"));
  expectPage(5);
});

test("侧键翻页模式下标签抽屉优先处理返回，点击关闭也不会翻页", async () => {
  writeUiPref("reader.sideButtons", "page");
  const { onClose } = await open();
  await act(async () => fireEvent.click(button("作品标签")));
  sideButton(4);
  const close = button("关闭标签");
  fireEvent.click(screen.getByRole("button", { name: /作品自带标签/u }));
  fireEvent.click(screen.getByRole("button", { name: /更多操作.*旅行/u }));
  const menu = screen.getByRole("menu", { name: "标签操作" });
  expect(menu.closest("dialog")?.getAttribute("aria-label")).toBe("作品标签");
  sideButton(3);
  expect(menu.isConnected).toBe(false);
  expect(document.activeElement).toBe(button("更多操作 · 旅行"));
  fireEvent.click(button("批量选择"));
  close.focus();
  sideButton(3);
  expect(button("批量选择")).toBeTruthy();
  expect(close.isConnected).toBe(true);
  sideButton(3);
  expect(close.isConnected).toBe(false);
  expectPage(4);
  await act(async () => fireEvent.click(button("作品标签")));
  fireEvent.click(button("关闭标签"));
  expect(document.activeElement).toBe(viewport());
  expectPage(4);
  expect(onClose).not.toHaveBeenCalled();
  sideButton(4);
  expectPage(5);
});

test("工具栏立即保存作品评分，摘要同步显示，Esc 逐层关闭", async () => {
  const { invoke, onClose } = await open();
  fireEvent.click(button("评分"));
  await act(async () => fireEvent.click(button("4 颗心")));
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 71, rating: 8 },
  });
  expect(button("评分").textContent).toContain("8");
  press("Escape");
  await act(async () => fireEvent.click(button("详情")));
  const detail = screen.getByRole("dialog", { name: "作品摘要" });
  expect(
    within(detail).queryByRole("button", { name: "删除 Tag 示例" }),
  ).toBeNull();
  expect(
    within(detail).getByRole("button", { name: "进入详情页" }),
  ).toBeTruthy();
  expect(within(detail).getByText("8 / 10")).toBeTruthy();
  fireEvent.keyDown(button("关闭摘要"), { key: "Escape" });
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  expect(onClose).not.toHaveBeenCalled();
  press("Escape");
  expect(onClose).toHaveBeenCalledOnce();
});
test("版本信息不可用时两个菜单都拒绝移到回收站", async () => {
  const { invoke, onClose } = await open(3, null, 8, false, false, true);
  const item = context().getByRole("menuitem", {
    name: "移到回收站",
    description: "版本不可用",
  });
  expect(item.getAttribute("aria-disabled")).toBe("true");
  fireEvent.keyDown(item, { key: "Escape" });
  fireEvent.click(button("文件"));
  fireEvent.click(
    screen.getByRole("menuitem", { name: "移到回收站（版本不可用）" }),
  );
  expect(screen.queryByRole("dialog", { name: "移到回收站" })).toBeNull();
  expect(invoke.mock.calls.some(([name]) => name === "edition_trash")).toBe(
    false,
  );
  expect(onClose).not.toHaveBeenCalled();
});

test("作品读取失败后可以在浮层重试并评分", async () => {
  const { invoke } = await open(3, null, 8, false, false, true);
  fireEvent.click(button("评分"));
  await act(async () => fireEvent.click(button("重试加载评分")));
  await act(async () => fireEvent.click(button("4 颗心")));
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 71, rating: 8 },
  });
});

test("详情筛选标签先关闭阅读器", async () => {
  const { drawer, onClose } = await open();
  await act(async () => fireEvent.click(button("详情")));
  fireEvent.click(button("筛选 Tag 示例"));
  expect(onClose).toHaveBeenCalledBefore(drawer.onFilterTag);
  expect(drawer.onFilterTag).toHaveBeenCalledWith(
    expect.objectContaining({ id: 10 }),
  );
});

async function confirmRemoval() {
  fireEvent.click(context().getByRole("menuitem", { name: "文件" }));
  await act(async () =>
    fireEvent.click(
      screen.getByRole("menuitem", { name: "删除这个版本的广告页" }),
    ),
  );
  await act(async () => fireEvent.click(screen.getByText("确认删除")));
}

test.each(["删除中", "等待预览"])(
  "%s时心跳、防抖和关闭均不写旧进度",
  async (phase) => {
    vi.useFakeTimers();
    const { writes, handle } = await open(3, null, 8, false, false, false, [1]);
    if (phase === "删除中")
      vi.spyOn(commands, "adsRemovePages").mockReturnValueOnce(
        new Promise(() => {}),
      );
    else
      vi.spyOn(commands, "editionPreview").mockReturnValueOnce(
        new Promise(() => {}),
      );
    await act(async () => press("ArrowRight"));
    await confirmRemoval();
    await act(() => vi.advanceTimersByTimeAsync(21000));
    expect(handle.current).toBeTruthy();
    await handle.current?.saveProgress();
    expect(writes).toEqual([]);
  },
);

test("中途回收失败按实际减少页数刷新阅读进度", async () => {
  const { writes, handle } = await open(
    3,
    null,
    8,
    false,
    false,
    false,
    [0, 1],
  );
  vi.spyOn(commands, "adsRemovePages").mockRejectedValueOnce(
    new Error("已移入回收站 1 / 2 张"),
  );
  vi.spyOn(commands, "editionPreview").mockResolvedValueOnce({
    editionId,
    workId: 71,
    pageCount: 7,
    startPage: 0,
    rev: removedRev,
  });
  vi.spyOn(commands, "adsCheck").mockResolvedValueOnce([]);
  await confirmRemoval();
  expect(screen.getByText("[3/7]")).toBeTruthy();
  await handle.current?.saveProgress();
  expect(writes).toEqual([{ editionId, page: 2 }]);
});

test("删页后预览失败清空旧画面，重试成功才恢复新页码保存", async () => {
  vi.useFakeTimers();
  const { writes, invoke } = await open(3, null, 8, false, false, false, [1]);
  vi.spyOn(commands, "editionPreview").mockRejectedValueOnce(
    new Error("模拟失败"),
  );
  await confirmRemoval();
  expect(screen.getByRole("alert").textContent).toContain("刷新版本失败");
  expect(screen.queryByAltText("第 4 页")).toBeNull();
  await act(() => vi.advanceTimersByTimeAsync(21000));
  expect(writes).toEqual([]);
  await act(async () => fireEvent.click(screen.getByText("重试")));
  expect(screen.getByText("[3/7]")).toBeTruthy();
  expect(
    invoke.mock.calls.filter(([name]) => name === "ads_remove_pages"),
  ).toHaveLength(1);
  await act(() => vi.advanceTimersByTimeAsync(20000));
  expect(writes).toEqual([{ editionId, page: 2 }]);
});

test("阅读器删除广告页后刷新图片并同步页码和收藏", async () => {
  const { invoke } = await open(3, null, 8, false, false, false, [1]);
  await act(async () => fireEvent.click(button("收藏这一页")));
  expect(button("取消收藏").getAttribute("aria-pressed")).toBe("true");
  expect(
    requests.some((image) => image.src === pageUrl(editionId, 2, rev)),
  ).toBe(true);
  invoke.mockClear();
  fireEvent.click(context().getByRole("menuitem", { name: "文件" }));
  await act(async () =>
    fireEvent.click(
      screen.getByRole("menuitem", { name: "删除这个版本的广告页" }),
    ),
  );
  expect(screen.getByText("样本.cbz")).toBeTruthy();
  await act(async () => fireEvent.click(screen.getByText("确认删除")));
  expect(
    invoke.mock.calls.filter(([name]) => name === "ads_remove_pages"),
  ).toHaveLength(1);
  expect(invoke).toHaveBeenCalledWith("edition_preview", {
    args: { editionId },
  });
  expect(screen.getByText("[3/7]")).toBeTruthy();
  expect(screen.getByAltText("第 3 页").getAttribute("src")).toBe(
    pageUrl(editionId, 2, removedRev),
  );
  expect(button("取消收藏").getAttribute("aria-pressed")).toBe("true");
  expect(invoke).toHaveBeenCalledWith("favorites_of_edition", {
    args: { editionId },
  });
});
function context() {
  fireEvent.contextMenu(viewport(), { clientX: 900, clientY: 600 });
  return within(screen.getByRole("menu", { name: "阅读器菜单" }));
}
test.each(["右键", "文件"])(
  "%s菜单确认移到回收站后关闭阅读器",
  async (source) => {
    const { invoke, onClose } = await open();
    if (source === "右键") context();
    else fireEvent.click(button("文件"));
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "移到回收站" }),
    );
    const dialog = within(screen.getByRole("dialog", { name: "移到回收站" }));
    expect(dialog.getByText(/合成作品.*Windows 回收站/)).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(dialog.getByRole("button", { name: "移到回收站" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(invoke).toHaveBeenCalledWith("edition_trash", {
      args: { editionId },
    });
  },
);

test("右键菜单完整、组合键分开显示、键盘选择与执行", async () => {
  const { onClose, invoke } = await open();
  const menu = context();
  const hidden = () => {
    for (const node of document.querySelectorAll(
      ".viewer-toolbar,.viewer-progress",
    ))
      expect(node.getAttribute("data-hidden")).toBe("true");
  };
  hidden();
  expect(
    Array.from(screen.getByRole("menu").querySelectorAll("button"), (node) =>
      node.getAttribute("aria-label"),
    ),
  ).toEqual([
    "页面列表",
    "收藏这一页",
    "评分",
    "标记为广告页",
    "跳转",
    "视图",
    "文件",
    "作品详情",
    "全屏",
    "固定控件",
    "移到回收站",
    "关闭阅读器",
  ]);
  const view = menu.getByRole("menuitem", { name: "视图" });
  vi.useFakeTimers();
  fireEvent.mouseEnter(view);
  fireEvent.mouseLeave(view, {
    relatedTarget: menu.getAllByRole("separator")[0],
  });
  await act(() => vi.advanceTimersByTimeAsync(150));
  expect(screen.getAllByRole("menu")).toHaveLength(1);
  fireEvent.mouseEnter(view);
  await act(() => vi.advanceTimersByTimeAsync(149));
  expect(screen.getAllByRole("menu")).toHaveLength(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  vi.useRealTimers();
  const sub = within(screen.getByRole("menu", { name: "视图" }));
  const singleItem = sub.getByRole("menuitemcheckbox", { name: "单页" });
  expect(singleItem.getAttribute("aria-checked")).toBe("true");
  expect(singleItem.querySelector('svg[data-icon="checkSharp"]')).toBeTruthy();
  expect(
    Array.from(
      sub.getByRole("menuitem", { name: "回到适应" }).querySelectorAll("kbd"),
      (k) => k.textContent,
    ),
  ).toEqual(["Ctrl", "0"]);
  fireEvent.mouseMove(sub.getByText("单页"), { clientY: 1 });
  hidden();
  press("ArrowRight");
  expect(document.activeElement).toBe(
    sub.getByRole("menuitemcheckbox", { name: "适应窗口" }),
  );
  press("ArrowLeft");
  expect(document.activeElement).toBe(view);
  expect(screen.getAllByRole("menu")).toHaveLength(1);
  press("ArrowRight");
  press("Escape");
  expect(document.activeElement).toBe(view);
  press("ArrowUp");
  press("ArrowRight");
  press("ArrowDown");
  press("Enter");
  expectPage(5);
  hidden();
  const favorite = context().getByRole("menuitem", { name: "收藏这一页" });
  await act(async () => fireEvent.click(favorite));
  expect(invoke).toHaveBeenCalledWith("favorites_add", {
    args: { editionId, page: 4 },
  });
  fireEvent.click(viewOption("双页"));
  expect(range("5-6")).toBeTruthy();
  fireEvent.click(viewOption("单页"));
  expectPage(5);
  fireEvent.click(context().getByRole("menuitem", { name: "评分" }));
  await act(async () =>
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "★4" })),
  );
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 71, rating: 8 },
  });
  expect(screen.queryByRole("button", { name: "4 颗心" })).toBeNull();
  hidden();
  fireEvent.click(context().getByRole("menuitem", { name: "评分" }));
  expect(
    screen
      .getByRole("menuitemcheckbox", { name: "★4" })
      .getAttribute("aria-checked"),
  ).toBe("true");
  await act(async () =>
    fireEvent.click(screen.getByRole("menuitem", { name: "清除评分" })),
  );
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 71, rating: null },
  });
  hidden();
  context();
  press("Escape");
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.click(context().getByRole("menuitem", { name: "关闭阅读器" }));
  expect(onClose).toHaveBeenCalledOnce();
});

async function openWindowPromptReader(mode: "back" | "page") {
  writeUiPref("reader.sideButtons", mode);
  writeUiPref("closeAction", "ask");
  mockIPC(createLibraryMock(24), { shouldMockEvents: true });
  const local = await commands.localImportStatus();
  await commands.localImportSave({
    libraryUid: local.libraryUid,
    enabled: true,
    onScan: false,
    confirmAuto: false,
    rules: { ...local.rules, content: "pending" },
  });
  const close = vi.spyOn(commands, "appWindowClose");
  render(<App preview={previewCover} />);
  fireEvent.click(button("资料库"));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  fireEvent.click(await screen.findByRole("button", { name: "阅读" }));
  const reader = await screen.findByRole("dialog", { name: "查看器" });
  const progress = await within(reader).findByRole<HTMLInputElement>("slider", {
    name: "阅读进度",
  });
  const save = vi.spyOn(commands, "progressSet");
  const ask = async () => {
    await act(() => emitMockEvent(EVENTS.appCloseRequested, null));
    return screen.findByRole("dialog", { name: "关闭窗口时" });
  };
  return { reader, progress, save, close, ask };
}

test.each(["back", "page"] as const)(
  "关窗询问遮住阅读器，%s 侧键不翻页、不退出、不写进度",
  async (mode) => {
    const { reader, progress, save, close, ask } =
      await openWindowPromptReader(mode);
    const page = progress.value;
    const prompt = await ask();
    const cancel = within(prompt).getByRole("button", { name: "取消" });
    cancel.focus();
    cancel.blur();
    sideButton(4);
    expect(progress.value).toBe(page);
    expect(close).not.toHaveBeenCalled();
    sideButton(3);
    await act(async () => {});
    expect(reader.isConnected).toBe(true);
    expect(progress.value).toBe(page);
    expect(save).not.toHaveBeenCalled();
    expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
    expect(prompt.isConnected).toBe(false);
  },
);

test("关窗询问遮住原词编辑与内层确认，侧键逐层返回保留输入", async () => {
  const { reader, ask, close } = await openWindowPromptReader("page");
  const save = vi.spyOn(commands, "localMappingSave");
  fireEvent.click(within(reader).getByRole("button", { name: "作品标签" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "作品自带标签（4）" }),
  );
  fireEvent.click(button("更多操作 · 旅行"));
  fireEvent.click(screen.getByRole("menuitem", { name: "识别为…" }));
  const map = within(
    await screen.findByRole("dialog", { name: "修改次级 Tag" }),
  );
  fireEvent.change(await map.findByLabelText("请选择分类"), {
    target: { value: "content" },
  });
  const field = await map.findByLabelText<HTMLInputElement>("Tag 名称");
  fireEvent.change(field, { target: { value: "远行" } });
  field.focus();
  fireEvent.click(button("保存次级 Tag"));
  const confirm = await screen.findByRole("dialog", { name: "保存次级 Tag" });
  const prompt = await ask();
  await act(async () => sideButton(3));
  expect(confirm.isConnected).toBe(true);
  expect(prompt.isConnected).toBe(false);
  sideButton(3);
  expect(confirm.isConnected).toBe(false);
  expect(field.isConnected).toBe(true);
  await ask();
  sideButton(4);
  sideButton(3);
  expect(field.isConnected).toBe(true);
  expect(field.value).toBe("远行");
  expect(close).toHaveBeenCalledTimes(2);
  expect(save).not.toHaveBeenCalled();
});

test.each(["标签", "切库"])(
  "关窗询问遮住%s菜单，点击取消只关闭顶层",
  async (kind) => {
    const { reader, ask, close } = await openWindowPromptReader("page");
    const library = within(reader).getByRole("button", { name: "切换资料库" });
    if (kind === "标签") {
      fireEvent.click(within(reader).getByRole("button", { name: "作品标签" }));
      fireEvent.click(
        await screen.findByRole("button", { name: "作品自带标签（4）" }),
      );
      fireEvent.click(button("更多操作 · 旅行"));
    } else fireEvent.click(library);
    const menu = await screen.findByRole("menu");
    const prompt = await ask();
    const cancel = within(prompt).getByRole("button", { name: "取消" });
    cancel.focus();
    fireEvent.pointerDown(cancel, { button: 0 });
    fireEvent.click(cancel);
    expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
    expect(menu.isConnected).toBe(true);
    fireEvent.pointerDown(reader, { button: 4 });
    sideButton(4);
    expect(menu.isConnected).toBe(true);
    sideButton(3);
    expect(menu.isConnected).toBe(false);
    if (kind === "切库") expect(document.activeElement === library).toBe(true);
    expect(reader.isConnected).toBe(true);
  },
);

function sideButton(button: number) {
  for (const type of ["mousedown", "mouseup", "auxclick"]) {
    const event = new MouseEvent(type, {
      button,
      cancelable: true,
      bubbles: true,
    });
    fireEvent(document, event);
    expect(event.defaultPrevented).toBe(true);
  }
}
test("侧键阻止默认导航，后退逐层关闭，前进忽略", async () => {
  const { onClose } = await open();
  context();
  fireEvent.pointerDown(document, { button: 3 });
  sideButton(3);
  expect(screen.queryByRole("menu")).toBeNull();
  fireEvent.click(button("评分"));
  sideButton(3);
  expect(screen.queryByRole("group", { name: "评分" })).toBeNull();
  await act(async () => fireEvent.click(button("详情")));
  expect(screen.queryByRole("button", { name: "删除 Tag 示例" })).toBeNull();

  expect(screen.getByRole("dialog", { name: "作品摘要" })).toBeTruthy();
  sideButton(3);
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  sideButton(4);
  expectPage(4);
  expect(onClose).not.toHaveBeenCalled();
  sideButton(3);
  expect(onClose).toHaveBeenCalledOnce();
});
test.each(["ltr", "rtl"] as const)(
  "侧键依阅读方向 %s 翻页",
  async (direction) => {
    writeUiPref("reader.sideButtons", "page");
    writeUiPref("reader.direction", direction);
    const { onClose } = await open();
    sideButton(3);
    expectPage(direction === "ltr" ? 3 : 5);
    sideButton(4);
    expectPage(4);
    expect(onClose).not.toHaveBeenCalled();
  },
);
test.each([null, "true", "false", "invalid"])(
  "无边框窗口下，历史标题栏偏好 %s 不影响窗口化阅读器拖动和窗口控制",
  async (legacyValue) => {
    if (legacyValue !== null)
      localStorage.setItem("benzi.ui.reader.hideTitleBar", legacyValue);
    const { invoke, unmount, container } = await open();
    expect(
      container.querySelector("header[data-tauri-drag-region]"),
    ).toBeTruthy();
    fireEvent.click(button("最小化"));
    fireEvent.click(button("最大化"));
    unmount();
    const calls = invoke.mock.calls.map(([name]) => name);
    expect(calls).toEqual(
      expect.arrayContaining([
        "plugin:window|minimize",
        "plugin:window|toggle_maximize",
      ]),
    );
    expect(calls).not.toContain("app_window_decorations");
  },
);

test("非 Tauri 环境不挂载阅读器窗口按钮", () => {
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  const { container } = render(<WindowButtons />);
  expect(container.querySelector("button")).toBeNull();
});

test("阅读器跟随原生窗口尺寸变化，忽略过期的最大化状态", async () => {
  let resolveOld!: (maximized: boolean) => void;
  const old = new Promise<boolean>((resolve) => {
    resolveOld = resolve;
  });
  const maximized = vi.fn().mockReturnValueOnce(old).mockReturnValue(true);
  mockWindows("main");
  mockIPC(
    (command) => {
      expect(command).toBe("plugin:window|is_maximized");
      return maximized();
    },
    { shouldMockEvents: true },
  );
  const { unmount } = render(<WindowButtons />);
  await waitFor(() => expect(maximized).toHaveBeenCalledTimes(1));

  const resize = () =>
    getCurrentWindow().emit("tauri://resize", { width: 1200, height: 800 });
  await act(resize);
  expect(screen.getByRole("button", { name: "还原" })).toBeTruthy();
  await act(async () => resolveOld(false));
  expect(screen.getByRole("button", { name: "还原" })).toBeTruthy();

  await act(async () => unmount());
  await act(resize);
  expect(maximized).toHaveBeenCalledTimes(2);
});

test("后退按下即卸载后仍然拦截松开和辅助点击", async () => {
  const { unmount } = await open();
  fireEvent.mouseDown(document, { button: 3 });
  unmount();
  for (const type of ["mouseup", "auxclick"]) {
    const event = new MouseEvent(type, {
      button: 3,
      bubbles: true,
      cancelable: true,
    });
    fireEvent(document, event);
    expect(event.defaultPrevented).toBe(true);
  }
});

test("打开评分浮层时只显示底部，不带出顶栏", async () => {
  vi.useFakeTimers();
  const { container } = await open();
  const toolbar = container.querySelector(".viewer-toolbar")!;
  const progress = container.querySelector(".viewer-progress")!;
  expect(toolbar.getAttribute("data-hidden")).toBe("true");
  fireEvent.click(button("评分"));
  expect(progress.getAttribute("data-hidden")).toBe("false");
  expect(toolbar.getAttribute("data-hidden")).toBe("true");
});

test("鼠标点击禁用项后仍能用键盘返回父菜单", async () => {
  await open();
  const disabled = viewOption("封面单独");
  fireEvent.mouseEnter(disabled);
  fireEvent.click(disabled, { detail: 1 });
  expect(document.activeElement).toBe(disabled);
  press("Escape");
  expect(document.activeElement).toBe(
    screen.getByRole("menuitem", { name: "视图" }),
  );
});

test("底部三个按钮直接切换，F、D 与按钮顺序一致", async () => {
  await open();
  for (const key of ["", "F"]) {
    for (const mode of ["适应窗口", "适应宽度", "原始大小"]) {
      const node = button("切换适应方式，当前" + mode);
      expect(node.textContent).toContain("点击切换为");
      if (key) press(key);
      else fireEvent.click(node);
    }
    expect(button("切换适应方式，当前适应窗口")).toBeTruthy();
  }
  for (const key of ["", "D"]) {
    for (const mode of ["单页", "双页", "双页（封面单独）"]) {
      const node = button("单双页，当前" + mode);
      if (key) press(key);
      else fireEvent.click(node);
    }
    expect(button("单双页，当前单页")).toBeTruthy();
  }
  fireEvent.click(button("阅读方向，当前从左到右"));
  expect(viewport().getAttribute("dir")).toBe("rtl");
  fireEvent.click(button("阅读方向，当前从右到左"));
  expect(viewport().getAttribute("dir")).toBe("ltr");
  expect(screen.queryByRole("menu")).toBeNull();
});

test("右键打开页面列表、图像信息和作品详情时只显示对应面板，关闭恢复固定控件", async () => {
  const { container } = await open();
  fireEvent.click(button("固定工具栏"));
  const controls = () =>
    Array.from(
      container.querySelectorAll(".viewer-toolbar,.viewer-progress"),
      (node) => node.getAttribute("data-hidden"),
    );
  expect(controls()).toEqual(["false", "false"]);
  const menu = context();
  expect(controls()).toEqual(["true", "true"]);
  fireEvent.click(menu.getByRole("menuitem", { name: "页面列表" }));
  expect(screen.getByRole("spinbutton", { name: "跳转页码" })).toBeTruthy();
  expect(controls()).toEqual(["true", "true"]);
  expect(container.querySelectorAll("[data-edge][inert]")).toHaveLength(4);
  press("Escape");
  expect(container.querySelector("[data-edge][inert]")).toBeNull();
  expect(controls()).toEqual(["false", "false"]);
  fireEvent.click(context().getByRole("menuitem", { name: "文件" }));
  expect(
    screen
      .getByRole("menuitem", { name: "删除这个版本的广告页" })
      .getAttribute("aria-disabled"),
  ).toBe("true");
  fireEvent.click(screen.getByRole("menuitem", { name: "图像信息" }));
  expect(screen.getByRole("region", { name: "图像信息" })).toBeTruthy();
  expect(controls()).toEqual(["true", "true"]);
  press("Escape");
  const details = context().getByRole("menuitem", { name: "作品详情" });
  await act(async () => fireEvent.click(details));
  expect(screen.getByRole("dialog", { name: "作品摘要" })).toBeTruthy();
  expect(controls()).toEqual(["true", "true"]);
  fireEvent.keyDown(button("关闭摘要"), { key: "Escape" });
  expect(controls()).toEqual(["false", "false"]);
});

test("慢翻页保留旧图，收藏、复制和广告标记随显示页一起切换", async () => {
  writeUiPref("reader.showAds", "true");
  let finish!: () => void;
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    if (this.src !== pageUrl(editionId, 4, rev)) return Promise.resolve();
    return new Promise((resolve) => {
      finish = resolve;
    });
  });
  const { invoke } = await open(3, null, 8, true);
  const old = screen.getByRole("img", { name: "第 4 页" });
  await act(async () => press("ArrowRight"));
  expectPage(5);
  expect(screen.getByRole("status").textContent).toBe(
    "正在加载第 5 页… 当前显示第 4 页",
  );
  expect(screen.getByRole("img", { name: "第 4 页" })).toBe(old);
  async function operate(page: number) {
    invoke.mockClear();
    await act(async () => press("b"));
    await act(async () => press("a"));
    fireEvent.click(button("文件"));
    await act(async () =>
      fireEvent.click(screen.getByRole("menuitem", { name: "复制到…" })),
    );
    for (const command of ["favorites_add", "ads_mark", "pages_copy_to"]) {
      expect(
        invoke.mock.calls
          .filter(([name]) => name === command)
          .map(([, payload]) => payload),
      ).toEqual([{ args: expect.objectContaining({ editionId, page }) }]);
    }
  }
  await operate(3);
  expect(screen.getByRole("img", { name: "第 4 页" })).toBe(old);
  await act(async () => finish());
  expect(screen.queryByRole("img", { name: "第 4 页" })).toBeNull();
  expect(screen.getByRole("img", { name: "第 5 页" }).getAttribute("src")).toBe(
    pageUrl(editionId, 4, rev),
  );
  await operate(4);
});

test("快速连翻后反向，过时解码不能覆盖最终双页，整屏同时更新", async () => {
  writeUiPref("reader.spread", "double");
  const pending = new Map<number, () => void>();
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    requests.push(this);
    for (const page of [6, 8])
      if (this.src === pageUrl(editionId, page, rev))
        return new Promise((resolve) => pending.set(page, resolve));
    return Promise.resolve();
  });
  await open(3, null, 20);
  const pages = () =>
    screen.getAllByRole("img").map((img) => img.getAttribute("alt"));
  for (const key of ["ArrowRight", "ArrowRight", "ArrowLeft"])
    await act(async () => press(key));
  expect(screen.getByText("[6-7/20]")).toBeTruthy();
  expect(pages()).toEqual(["第 4 页", "第 5 页"]);
  await act(async () => pending.get(6)!());
  expect(pages()).toEqual(["第 6 页", "第 7 页"]);
  const stale = requests.find((img) => img.src === pageUrl(editionId, 8, rev));
  expect(stale).toBeDefined();
  await act(async () => press("End"));
  expect(screen.getByText("[20/20]")).toBeTruthy();
  expect(stale?.getAttribute("src")).toBeNull();
  await act(async () => pending.get(8)!());
  expect(pages()).toEqual(["第 20 页"]);
});

test("同版本重扫 rev 变化后清理横页判断并重新解码", async () => {
  writeUiPref("reader.spread", "double");
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    if (this.src === pageUrl(editionId, 3, rev))
      Object.defineProperty(this, "naturalWidth", { value: 1200 });
    return Promise.resolve();
  });
  const { rescan } = await open(3);
  expectPage(4);
  const old = screen.getByRole("img", { name: "第 4 页" });
  await act(async () => rescan());
  expect(range("4–5")).toBeTruthy();
  expect(old.isConnected).toBe(false);
  expect(
    screen.getAllByRole("img").map((img) => img.getAttribute("src")),
  ).toEqual([3, 4].map((i) => pageUrl(editionId, i, removedRev)));
});

test("目标页失败后撤下旧图，重试只呈现目标页", async () => {
  let fail: (() => void) | undefined;
  vi.mocked(HTMLImageElement.prototype.decode).mockImplementation(function (
    this: HTMLImageElement,
  ) {
    if (this.src !== pageUrl(editionId, 4, rev) || fail)
      return Promise.resolve();
    return new Promise((_, reject) => {
      fail = () => reject(new Error());
    });
  });
  await open();
  await act(async () => press("ArrowRight"));
  expect(screen.getByRole("img", { name: "第 4 页" })).toBeTruthy();
  await act(async () => fail!());
  expect(screen.getByRole("alert").textContent).toContain("图像解码失败");
  expect(screen.queryByRole("img")).toBeNull();
  await act(async () => fireEvent.click(button("重试")));
  expect(screen.getByRole("img", { name: "第 5 页" })).toBeTruthy();
});

test("收藏按钮未选中显示可见空心书签，点击/B 切换实心、悬停按下离开保持书签态并防连点", async () => {
  await open();
  const fav = button("收藏这一页");
  const icon = () => fav.querySelector("svg");
  expect(fav.getAttribute("aria-pressed")).toBe("false");
  expect(icon()?.dataset.icon).toBe("bookmark");
  expect(icon()?.getAttribute("fill")).toBe("currentColor");
  expect(icon()?.getAttribute("stroke")).toBe("none");

  // 未收藏态悬停、按下、离开不破坏书签图标与状态
  fireEvent.mouseEnter(fav);
  fireEvent.pointerDown(fav);
  fireEvent.mouseDown(fav);
  expect(icon()?.dataset.icon).toBe("bookmark");
  fireEvent.mouseUp(fav);
  fireEvent.pointerUp(fav);
  fireEvent.mouseLeave(fav);
  expect(fav.getAttribute("aria-pressed")).toBe("false");
  expect(icon()?.dataset.icon).toBe("bookmark");

  // 点击切换为已收藏，悬停、按下、离开保持实心书签且与顶栏一致
  await act(async () => fireEvent.click(fav));
  expect(fav.getAttribute("aria-pressed")).toBe("true");
  expect(icon()?.dataset.icon).toBe("bookmarkFilled");
  expect(icon()?.getAttribute("fill")).toBe("currentColor");
  const headerMark = screen.getByRole("img", { name: "已收藏" });
  expect(headerMark.getAttribute("data-icon")).toBe("bookmarkFilled");
  expect(headerMark.getAttribute("fill")).toBe("currentColor");

  fireEvent.mouseEnter(fav);
  fireEvent.pointerDown(fav);
  fireEvent.mouseDown(fav);
  expect(fav.getAttribute("aria-pressed")).toBe("true");
  expect(icon()?.dataset.icon).toBe("bookmarkFilled");
  fireEvent.mouseUp(fav);
  fireEvent.pointerUp(fav);
  fireEvent.mouseLeave(fav);
  expect(fav.getAttribute("aria-pressed")).toBe("true");
  expect(icon()?.dataset.icon).toBe("bookmarkFilled");

  // B 键取消收藏后再按 B 恢复收藏
  await act(async () => press("b"));
  expect(fav.getAttribute("aria-pressed")).toBe("false");
  expect(icon()?.dataset.icon).toBe("bookmark");
  expect(screen.queryByRole("img", { name: "已收藏" })).toBeNull();

  await act(async () => press("B"));
  expect(fav.getAttribute("aria-pressed")).toBe("true");
  expect(icon()?.dataset.icon).toBe("bookmarkFilled");
  expect(screen.getByRole("img", { name: "已收藏" })).toBeTruthy();

  await act(async () => press("b"));
  expect(fav.getAttribute("aria-pressed")).toBe("false");

  // 保存中禁用防重复提交
  let releaseAdd: (() => void) | undefined;
  const origAdd = commands.favoritesAdd.bind(commands);
  const addSpy = vi.spyOn(commands, "favoritesAdd").mockImplementationOnce(
    (args) =>
      new Promise((resolve) => {
        releaseAdd = () => void origAdd(args).then(resolve);
      }),
  );
  fireEvent.click(fav);
  expect((fav as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(fav);
  expect(addSpy).toHaveBeenCalledTimes(1);
  await act(async () => releaseAdd!());
  addSpy.mockRestore();
  expect((fav as HTMLButtonElement).disabled).toBe(false);
  expect(icon()?.dataset.icon).toBe("bookmarkFilled");
});

test("鼠标打开评分保留阅读页面焦点，键盘打开聚焦第一颗心", async () => {
  await open();
  const trigger = button("评分");
  act(() => trigger.focus());
  fireEvent.click(trigger, { detail: 1 });
  expect(document.activeElement).toBe(viewport());
  fireEvent.click(trigger, { detail: 1 });
  fireEvent.click(trigger, { detail: 0 });
  expect(document.activeElement).toBe(button("1 颗心"));
});

test("评分浮层进入即时预览，跨半心移动和离开不写入，保存失败恢复原值", async () => {
  const { invoke } = await open();
  fireEvent.click(button("评分"));
  const heart = button("3 颗心");
  const score = screen.getByLabelText("当前评分");
  vi.spyOn(heart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(20, 0, 32, 32),
  );
  const writes = () =>
    invoke.mock.calls.filter(([name]) => name === "work_set_rating");
  fireEvent.mouseEnter(heart, { clientX: 24 });
  expect(score.textContent).toBe("5 / 10");
  expect(heart.querySelector("clipPath rect")?.getAttribute("width")).toBe(
    "12",
  );
  fireEvent.mouseMove(heart, { clientX: 36 });
  expect(score.textContent).toBe("6 / 10");
  expect(heart.querySelector("clipPath rect")?.getAttribute("width")).toBe(
    "24",
  );
  fireEvent.mouseLeave(heart);
  expect(score.textContent).toBe("未评分");
  expect(writes()).toHaveLength(0);

  fireEvent.mouseEnter(heart, { clientX: 24 });
  await act(async () => fireEvent.click(heart, { clientX: 24, detail: 1 }));
  expect(writes()).toEqual([
    ["work_set_rating", { args: { workId: 71, rating: 5 } }],
  ]);
  fireEvent.mouseMove(heart, { clientX: 40 });
  invoke.mockImplementationOnce(() => {
    throw new Error("保存失败");
  });
  await act(async () => fireEvent.click(heart, { clientX: 40, detail: 1 }));
  expect(writes()).toHaveLength(2);
  expect(score.textContent).toBe("5 / 10");
  expect(button("评分").textContent).toContain("5");
});

test("阅读器底栏评分图标切换与 1/2/9/10/清除及重开回读保持整数契约", async () => {
  const { invoke, rerender, onClose, drawer } = await open();
  const rateBtn = () => button("评分");
  const rateIcon = () => rateBtn().querySelector("svg");
  expect(rateIcon()?.dataset.icon).toBe("heart");
  expect(rateIcon()?.getAttribute("fill")).toBe("currentColor");
  expect(rateIcon()?.getAttribute("stroke")).toBe("none");

  fireEvent.click(rateBtn());
  const reset = button("重置评分");
  expect(reset.hasAttribute("disabled")).toBe(true);
  const firstHeart = button("1 颗心");
  const fifthHeart = button("5 颗心");
  vi.spyOn(firstHeart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 30, 32),
  );
  vi.spyOn(fifthHeart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(120, 0, 30, 32),
  );

  // 1 分（第 1 颗心左半）
  await act(async () => fireEvent.click(firstHeart, { clientX: 5, detail: 1 }));
  expect(invoke).toHaveBeenLastCalledWith("work_set_rating", {
    args: { workId: 71, rating: 1 },
  });
  expect(rateIcon()?.dataset.icon).toBe("heartFilled");
  expect(rateIcon()?.getAttribute("fill")).toBe("currentColor");
  expect(rateIcon()?.getAttribute("stroke")).toBe("none");
  expect(rateBtn().textContent).toContain("1");

  // 2 分（第 1 颗心右半）
  await act(async () =>
    fireEvent.click(firstHeart, { clientX: 25, detail: 1 }),
  );
  expect(invoke).toHaveBeenLastCalledWith("work_set_rating", {
    args: { workId: 71, rating: 2 },
  });

  // 9 分（第 5 颗心左半，即第 9 半格）
  await act(async () =>
    fireEvent.click(fifthHeart, { clientX: 125, detail: 1 }),
  );
  expect(invoke).toHaveBeenLastCalledWith("work_set_rating", {
    args: { workId: 71, rating: 9 },
  });
  expect(screen.getByLabelText("当前评分").textContent).toBe("9 / 10");

  // 10 分（第 5 颗心右半）
  await act(async () =>
    fireEvent.click(fifthHeart, { clientX: 145, detail: 1 }),
  );
  expect(invoke).toHaveBeenLastCalledWith("work_set_rating", {
    args: { workId: 71, rating: 10 },
  });

  // 清零为 null
  expect(button("重置评分")).toBe(reset);
  expect(reset.hasAttribute("disabled")).toBe(false);
  await act(async () => fireEvent.click(reset));
  expect(button("重置评分")).toBe(reset);
  expect(reset.hasAttribute("disabled")).toBe(true);
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 71, rating: null },
  });
  expect(rateIcon()?.dataset.icon).toBe("heart");
  expect(screen.getByLabelText("当前评分").textContent).toBe("未评分");

  // 再次写入 9 分并模拟重开阅读器回读
  await act(async () =>
    fireEvent.click(fifthHeart, { clientX: 125, detail: 1 }),
  );
  expect(invoke).toHaveBeenLastCalledWith("work_set_rating", {
    args: { workId: 71, rating: 9 },
  });
  rerender(<></>);
  rerender(
    <Viewer
      editionId={editionId}
      title="合成作品"
      startPage={3}
      drawer={drawer}
      onClose={onClose}
    />,
  );
  await screen.findByRole("img", { name: "第 4 页" });
  expect(rateIcon()?.dataset.icon).toBe("heartFilled");
  expect(rateBtn().textContent).toContain("9");
  fireEvent.click(rateBtn());
  expect(screen.getByLabelText("当前评分").textContent).toBe("9 / 10");
});

test("阅读器工具栏按钮再点即收起、顶底栏一步切换且外部点击只收起不翻页", async () => {
  const { container } = await open();
  const fileBtn = button("文件");
  const bookmarksBtn = button("收藏");
  const rateBtn = button("评分");

  // 同按钮打开再点收起
  fireEvent.click(fileBtn);
  expect(fileBtn.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(fileBtn);
  expect(fileBtn.getAttribute("aria-expanded")).toBe("false");

  // 顶栏文件 -> 顶栏收藏 -> 底栏评分 均一步切换
  fireEvent.click(fileBtn);
  expect(fileBtn.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(bookmarksBtn);
  expect(fileBtn.getAttribute("aria-expanded")).toBe("false");
  expect(bookmarksBtn.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(rateBtn);
  expect(bookmarksBtn.getAttribute("aria-expanded")).toBe("false");
  expect(rateBtn.getAttribute("aria-expanded")).toBe("true");

  // 点击外部遮罩只收起面板，不翻页
  fireEvent.click(container.querySelector(".viewer-dismiss")!);
  expect(rateBtn.getAttribute("aria-expanded")).toBe("false");
  expectPage(4);
});
