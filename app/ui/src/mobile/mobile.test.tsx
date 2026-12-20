import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useContext, useState } from "react";
import App, { MobileShell } from "./App";
import { createApi, ApiError, type Detail, type Comic } from "./api";
import { Context, defaults, Title, type Settings } from "./shared";
import { getFoldState, subscribeFoldState } from "./native";
import { MediaViewerRouter } from "./media/MediaViewerRouter";
import {
  MediaPlayerContext,
  MediaPlayerProvider,
} from "./media/MiniPlayerSlot";
import { WorkDetailView } from "./WorkDetailView";
import { LibraryView } from "./LibraryView";
import { HistoryView } from "./HistoryView";
import { CollectionsView } from "./CollectionsView";
import { FavoritesView } from "./FavoritesView";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  history.replaceState(null, "", "/");
  localStorage.clear();
  sessionStorage.clear();
});
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });
const server = { serverName: "合成书库" };
const work: Detail = {
  notesUpdatedAt: null,
  ratingSource: null,
  acquiredAt: null,
  workId: 2,
  title: "テスト",
  kind: "comic",
  rating: null,
  notes: null,
  tags: [{ id: 1, name: "样例", namespace: "标签" }],
  series: [],
  editions: [
    {
      id: 3,
      available: true,
      name: "版本一",
      format: "ZIP",
      pageCount: 10,
      coverRev: null,
      progress: null,
      mediaProgress: null,
      sizeBytes: 10,
      unavailableReason: null,
    },
  ],
};
const comic = {
  editionId: 3,
  workId: 2,
  title: work.title,
  kind: "comic",
  pageCount: 10,
  currentPage: 0,
  adPages: [5],
  favoritePages: [],
  rev: "abc",
  progressUpdatedAt: null,
} satisfies Comic;
function bridge() {
  const b = {
    apiVersion: 1,
    platform: "android",
    server: { savePairing: vi.fn(), openServerManager: vi.fn() },
    display: { setImmersive: vi.fn(), setKeepScreenOn: vi.fn() },
    input: { setVolumePageTurn: vi.fn() },
  };
  vi.stubGlobal("BenziNative", b);
  return b;
}
function fold(width: number) {
  act(() => {
    window.dispatchEvent(
      new CustomEvent("benzi:foldState", {
        detail: {
          posture: width >= 600 ? "flat" : "folded",
          viewportWidthDp: width,
          viewportHeightDp: 900,
          hingeWidthPx: 8,
          hingeOrientation: "vertical",
        },
      }),
    );
  });
}
function volume(direction: string) {
  act(() => {
    window.dispatchEvent(
      new CustomEvent("benzi:volumeKey", { detail: { direction } }),
    );
  });
}
function fixture() {
  const api = createApi();
  const open = vi.fn();
  const progress = vi
    .spyOn(api, "comicSetProgress")
    .mockImplementation(async (_, body) => ({
      ...body,
      applied: true,
      updatedAt: 100,
      pageCount: 10,
    }));
  vi.spyOn(api, "comicPages").mockResolvedValue(comic);
  vi.spyOn(api, "getWorkDetail").mockResolvedValue(work);
  function Wrapper({
    children,
    initial = {},
  }: {
    children: React.ReactNode;
    initial?: Partial<Settings>;
  }) {
    const [settings, set] = useState({ ...defaults, ...initial });
    return (
      <Context.Provider
        value={{
          api,
          open,
          settings,
          update: (p) => set({ ...settings, ...p }),
        }}
      >
        {children}
      </Context.Provider>
    );
  }
  return { api, Wrapper, open, progress };
}
it("配对成功清除 URL 参数、原生保存服务器，后续请求使用同源 Cookie", async () => {
  const b = bridge();
  history.replaceState(null, "", "/mobile/?pair=sample&name=测试机#home");
  const fetcher = vi.fn(async (path: string, init: RequestInit) => {
    expect(init.credentials).toBe("same-origin");
    if (path.endsWith("pair")) return json(server);
    return json({ total: 0, items: [] });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText("共 0 部");
  expect(JSON.parse(String(fetcher.mock.calls[0][1].body))).toEqual({
    pairToken: "sample",
    deviceName: "Android",
  });
  expect(location.search).toBe("");
  expect(location.hash).toBe("#home");
  expect(b.server.savePairing).toHaveBeenCalledWith(location.origin, "测试机");
  fireEvent.click(screen.getByText("设置"));
  fireEvent.click(screen.getByText("浅色主题"));
  expect(JSON.parse(localStorage.getItem("mobile.settings")!).light).toBe(true);
});
it("401 回到登录页，429 倒计时结束可再次登录", async () => {
  let attempts = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me"))
        return json({ error: { message: "过期" } }, 401);
      if (path.endsWith("/login") && !attempts++)
        return json({ error: { retryAfterSec: 2 } }, 429);
      if (path.includes("works")) return json({ items: [], total: 0 });
      return json(server);
    }),
  );
  render(<App />);
  await screen.findByText(server.serverName);
  fireEvent.change(screen.getByLabelText("密码或 PIN"), {
    target: { value: "123456" },
  });
  fireEvent.click(screen.getByText("登录"));
  await screen.findByText("2 秒后可重试");
  expect((screen.getByText("登录") as HTMLButtonElement).disabled).toBe(true);
  await waitFor(
    () =>
      expect((screen.getByText("登录") as HTMLButtonElement).disabled).toBe(
        false,
      ),
    { timeout: 3500 },
  );
  fireEvent.click(screen.getByText("登录"));
  await screen.findByRole("heading", { name: "书架" });
});
it("接口编码筛选、版本、预览、鉴权失效和无内容响应", async () => {
  const cb = vi.fn(),
    api = createApi(cb);
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(json({}))
    .mockResolvedValueOnce(json({}))
    .mockResolvedValueOnce(json({ error: { code: "expired" } }, 401))
    .mockResolvedValueOnce(new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", fetcher);
  await api.listWorks({ includeTags: [1, 2], desc: false, ratingMin: 0 });
  expect(fetcher.mock.calls[0][0]).toBe(
    "/api/v1/library/works?includeTags=1%2C2&desc=false&ratingMin=0",
  );
  await api.comicPages(3, true);
  expect(fetcher.mock.calls[1][0]).toMatch(/pages\?preview=1$/);
  expect(api.comicThumbUrl(3, 2, "a&b", 192)).toContain(
    "thumb/2?v=a%26b&w=192",
  );
  await expect(api.me()).rejects.toBeInstanceOf(ApiError);
  expect(cb).toHaveBeenCalledOnce();
  await api.comicRemoveFavorite(1);
  expect(fetcher.mock.calls[3][1].method).toBe("DELETE");
});
it("保持物理页锚点，RTL、LTR、封面、横图重排、跳广告与原生联动", async () => {
  const b = bridge();
  const { Wrapper, api, progress } = fixture();
  const decode = vi.fn(async () => {});
  const images: HTMLImageElement[] = [];
  vi.stubGlobal(
    "Image",
    class {
      constructor() {
        const el = document.createElement("img");
        el.decode = decode;
        images.push(el);
        return el;
      }
    },
  );
  const { container, unmount } = render(
    <Wrapper>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  const pages = () =>
    screen.getAllByRole("img").map((i) => i.getAttribute("alt"));
  fold(840);
  expect(pages()).toEqual(["第 1 页"]);
  expect(decode).toHaveBeenCalledTimes(3);
  fold(390);
  volume("down");
  volume("down");
  expect(pages()).toEqual(["第 3 页"]);
  fold(840);
  expect(pages()).toEqual(["第 3 页", "第 2 页"]);
  expect(
    (container.querySelector(".reader") as HTMLElement).style.getPropertyValue(
      "--benzi-hinge-gap",
    ),
  ).toBe("8px");
  fold(390);
  expect(pages()).toEqual(["第 3 页"]);
  expect(sessionStorage.getItem("comic:3")).toBe("2");
  fold(840);
  fireEvent.click(screen.getByText("选项"));
  fireEvent.change(screen.getByLabelText("阅读方向"), {
    target: { value: "ltr" },
  });
  expect(pages()).toEqual(["第 2 页", "第 3 页"]);
  fireEvent.change(screen.getByLabelText("画质"), {
    target: { value: "high" },
  });
  expect(images.at(-1)?.src).toContain("quality=high");
  expect(images[0].hasAttribute("src")).toBe(false);
  expect(api.comicPages).toHaveBeenCalledOnce();
  const wide = screen.getByAltText("第 3 页");
  Object.defineProperties(wide, {
    naturalWidth: { value: 1600 },
    naturalHeight: { value: 900 },
  });
  fireEvent.load(wide);
  expect(pages()).toEqual(["第 3 页"]);
  volume("down");
  expect(pages()).toEqual(["第 4 页", "第 5 页"]);
  volume("down");
  expect(pages()[0]).toBe("第 7 页");
  volume("up");
  window.dispatchEvent(new Event("pagehide"));
  expect(progress).toHaveBeenLastCalledWith(
    3,
    expect.objectContaining({ page: 4, clientUpdatedAt: expect.any(Number) }),
  );
  volume("down");
  unmount();
  expect(progress).toHaveBeenLastCalledWith(
    3,
    expect.objectContaining({ page: 6 }),
  );
  for (const fn of [
    b.display.setImmersive,
    b.display.setKeepScreenOn,
    b.input.setVolumePageTurn,
  ])
    expect(fn.mock.calls).toEqual([[true], [false]]);
});
it("翻页防抖、收藏与临时显示广告", async () => {
  const { Wrapper, api, progress } = fixture();
  const add = vi.spyOn(api, "comicAddFavorite").mockResolvedValue({
    id: 7,
    pageIndex: 1,
    pageName: "p",
    workId: 2,
    editionId: 3,
    createdAt: 1,
  });
  render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("收藏");
  vi.useFakeTimers();
  volume("down");
  act(() => vi.advanceTimersByTime(599));
  expect(progress).not.toHaveBeenCalled();
  act(() => vi.advanceTimersByTime(1));
  expect(progress).toHaveBeenCalledOnce();
  await act(async () => {
    fireEvent.click(screen.getByText("收藏"));
  });
  expect(add).toHaveBeenCalledWith(3, 1);
  fireEvent.click(screen.getByText("临时显示广告页"));
  fireEvent.change(screen.getByLabelText("页码"), { target: { value: "5" } });
  expect(screen.getByAltText("第 6 页")).toBeTruthy();
});
it("左右热区按 RTL 翻页，双击缩放后拦截误触，中区切换 HUD", async () => {
  const { Wrapper } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("收藏");
  vi.useFakeTimers();
  function tap(percent: number) {
    const canvas = container.querySelector(".canvas")!;
    const event = {
      pointerId: 1,
      clientX: window.innerWidth * percent,
      clientY: 40,
    };
    fireEvent.pointerDown(canvas, event);
    fireEvent.pointerUp(canvas, event);
  }
  async function settle() {
    await act(async () => {
      vi.advanceTimersByTime(250);
    });
  }
  tap(0.1);
  await settle();
  expect(screen.getByAltText("第 2 页")).toBeTruthy();
  tap(0.9);
  await settle();
  expect(screen.getByAltText("第 1 页")).toBeTruthy();
  tap(0.5);
  tap(0.5);
  expect(
    (container.querySelector(".pages") as HTMLElement).style.transform,
  ).toContain("scale(2)");
  tap(0.1);
  await settle();
  expect(screen.getByAltText("第 1 页")).toBeTruthy();
  tap(0.5);
  await settle();
  expect(screen.queryByText("收藏")).toBeNull();
});
it("详情注音、半星、失焦保存与清空、标签跳转", async () => {
  vi.stubGlobal("IntersectionObserver", undefined);
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "glossTexts").mockResolvedValue({
    items: [[{ text: work.title, gloss: "测试" }]],
  });
  const rate = vi
    .spyOn(api, "setWorkRating")
    .mockResolvedValue({ workId: 2, rating: 17 });
  const save = vi
    .spyOn(api, "setWorkNotes")
    .mockImplementation(async (_, notes) => ({ notes, notesUpdatedAt: 3 }));
  const tag = vi.fn();
  render(
    <Wrapper initial={{ gloss: true }}>
      <WorkDetailView id={2} tag={tag} back={vi.fn()} />
    </Wrapper>,
  );
  expect((await screen.findByText("测试")).tagName).toBe("RT");
  fireEvent.click(screen.getByText("8.5"));
  expect(rate).toHaveBeenCalledWith(2, 17);
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "记录" } });
  fireEvent.blur(area);
  await screen.findByText("已保存");
  expect(save).toHaveBeenCalledWith(2, "记录");
  fireEvent.click(screen.getByText("清空"));
  await waitFor(() => expect(save).toHaveBeenCalledWith(2, null));
  fireEvent.click(screen.getByText("样例"));
  expect(tag).toHaveBeenCalledWith(work.tags[0]);
});
it("合集书架、历史和单页收藏导航", async () => {
  const { Wrapper, api, open } = fixture();
  const item = {
    workId: 2,
    editionId: 3,
    title: work.title,
    available: true,
    coverRev: "v",
  };
  vi.spyOn(api, "listCollections").mockResolvedValue({
    items: [{ id: 4, name: "短篇", query: {}, tags: [], seriesName: null }],
  });
  vi.spyOn(api, "listWorks").mockResolvedValue({
    total: 1,
    items: [
      {
        ...item,
        kind: "comic",
        rating: 17,
        pageCount: 10,
        format: "ZIP",
        addedAt: 1,
        progress: null,
        mediaProgress: null,
        tags: [],
      },
    ],
  });
  vi.spyOn(api, "listFavorites").mockResolvedValue({
    total: 1,
    items: [{ ...item, id: 8, pageIndex: 6, pageName: "页", createdAt: 1 }],
  });
  vi.spyOn(api, "listHistory").mockResolvedValue({
    entries: [{ ...item, endPage: 4, pageCount: 10, endedAt: 10 }],
    next: null,
  });
  const choose = vi.fn(),
    detail = vi.fn();
  render(
    <Wrapper>
      <CollectionsView choose={choose} />
      <LibraryView
        initial={{ collectionId: 4 }}
        clear={vi.fn()}
        detail={detail}
      />
      <HistoryView />
      <FavoritesView />
    </Wrapper>,
  );
  fireEvent.click(await screen.findByText("短篇"));
  expect(choose).toHaveBeenCalledOnce();
  fireEvent.click(await screen.findByText("★ 8.5"));
  expect(detail).toHaveBeenCalledWith(2);
  expect(api.listWorks).toHaveBeenCalledWith(
    expect.objectContaining({ collectionId: 4 }),
  );
  fireEvent.click(screen.getByText("继续阅读"));
  expect(open).toHaveBeenCalledWith(expect.objectContaining({ page: 4 }));
  fireEvent.click(screen.getByText(/第 7 页/));
  expect(open).toHaveBeenCalledWith(expect.objectContaining({ page: 6 }));
});
it.each(["audio", "novel", "game", "video", "future"])(
  "%s 保留元数据并提示后续上线",
  (kind) => {
    render(
      <MediaViewerRouter
        work={{ ...work, kind, notes: "记录" }}
        target={{ workId: 2 }}
        exit={vi.fn()}
      />,
    );
    expect(screen.getByText(/后续版本上线/)).toBeTruthy();
    expect(screen.getByText(/记录/)).toBeTruthy();
  },
);
it("迷你播放条无曲目零高度，有曲目跨页保留", () => {
  function Demo() {
    const player = useContext(MediaPlayerContext)!;
    const [tab, select] = useState(0);
    return (
      <MobileShell tab={tab} select={select}>
        <button
          onClick={() =>
            player.setActiveTrack({ title: "曲目", coverUrl: "/sample" })
          }
        >
          注入
        </button>
      </MobileShell>
    );
  }
  const { container } = render(
    <MediaPlayerProvider>
      <Demo />
    </MediaPlayerProvider>,
  );
  const slot = container.querySelector<HTMLElement>("[data-slot=mini-player]")!;
  expect(slot.style.height).toBe("0px");
  fireEvent.click(screen.getByText("注入"));
  fireEvent.click(screen.getByText("播放"));
  fireEvent.click(screen.getByText("合集"));
  expect(slot.textContent).toContain("曲目暂停");
  fireEvent.click(screen.getByText("关闭"));
  expect(slot.style.height).toBe("0px");
});

it("旧会话迟到的 401 不影响新登录，非标准错误体仍返回 ApiError", async () => {
  const unauthorized = vi.fn();
  const api = createApi(unauthorized);
  let finish!: (value: Response) => void;
  const oldRequest = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockReturnValueOnce(oldRequest)
      .mockResolvedValueOnce(json(server))
      .mockResolvedValueOnce(
        new Response("null", {
          status: 429,
          headers: { "Retry-After": "5" },
        }),
      )
      .mockResolvedValueOnce(json({}, 401)),
  );
  const oldResult = api.listWorks();
  const rejected = expect(oldResult).rejects.toMatchObject({ status: 401 });
  await api.login("123456", "测试设备");
  finish(json({}, 401));
  await rejected;
  expect(unauthorized).not.toHaveBeenCalled();
  await expect(api.login("123456", "测试设备")).rejects.toMatchObject({
    status: 429,
    code: "http",
    retryAfterSec: 5,
  });
  await expect(api.me()).rejects.toBeInstanceOf(ApiError);
  expect(unauthorized).toHaveBeenCalledOnce();
});

it("后台暂停计时后重新聚焦按实际锁定截止时间恢复登录", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json({}, 401);
      if (path.endsWith("/login"))
        return json({ error: { retryAfterSec: 60 } }, 429);
      return json(server);
    }),
  );
  render(<App />);
  await screen.findByText(server.serverName);
  fireEvent.change(screen.getByLabelText("密码或 PIN"), {
    target: { value: "123456" },
  });
  fireEvent.click(screen.getByText("登录"));
  await screen.findByText("60 秒后可重试");
  vi.useFakeTimers();
  vi.setSystemTime(Date.now() + 61000);
  act(() => window.dispatchEvent(new Event("focus")));
  expect((screen.getByText("登录") as HTMLButtonElement).disabled).toBe(false);
});

it("旧页进度请求失败且新页已经同步时不重传旧页", async () => {
  const { Wrapper, progress } = fixture();
  let fail!: (error: Error) => void;
  progress.mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        fail = reject;
      }),
  );
  render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  volume("down");
  window.dispatchEvent(new Event("pagehide"));
  volume("down");
  await act(async () => {
    window.dispatchEvent(new Event("pagehide"));
  });
  await act(async () => {
    fail(new Error("旧请求失败"));
  });
  window.dispatchEvent(new Event("pagehide"));
  expect(progress.mock.calls.map(([, body]) => body.page)).toEqual([1, 2]);
  expect(screen.queryByText("进度同步失败")).toBeNull();
});

it("待处理轻触遇到捏合时取消翻页，缩放保持在上限内", async () => {
  const { Wrapper } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  vi.useFakeTimers();
  const canvas = container.querySelector(".canvas")!;
  const left = { pointerId: 1, clientX: 40, clientY: 40 };
  fireEvent.pointerDown(canvas, left);
  fireEvent.pointerUp(canvas, left);
  fireEvent.pointerDown(canvas, left);
  fireEvent.pointerDown(canvas, { pointerId: 2, clientX: 80, clientY: 40 });
  fireEvent.pointerMove(canvas, { pointerId: 2, clientX: 500, clientY: 40 });
  await act(async () => {
    vi.advanceTimersByTime(250);
  });
  expect(screen.getByAltText("第 1 页")).toBeTruthy();
  expect(
    (container.querySelector(".pages") as HTMLElement).style.transform,
  ).toContain("scale(3.5)");
  fireEvent.pointerUp(canvas, left);
  fireEvent.pointerUp(canvas, { pointerId: 2, clientX: 500, clientY: 40 });
});

it("折叠桥异常时回退浏览器尺寸，解绑后不再接收事件", () => {
  bridge();
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 900);
  expect(getFoldState()).toMatchObject({
    posture: "folded",
    viewportWidthDp: 390,
  });
  const listener = vi.fn();
  const stop = subscribeFoldState(listener);
  window.dispatchEvent(
    new CustomEvent("benzi:foldState", { detail: { posture: "flat" } }),
  );
  expect(listener).toHaveBeenLastCalledWith(getFoldState());
  fold(840);
  expect(listener).toHaveBeenLastCalledWith(
    expect.objectContaining({ posture: "flat", viewportWidthDp: 840 }),
  );
  stop();
  fold(390);
  expect(listener).toHaveBeenCalledTimes(2);
});

it("标签与评分筛选重置保留当前合集，拒绝逆序评分区间", async () => {
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ total: 0, items: [] });
  vi.spyOn(api, "listTags").mockResolvedValue({ items: [] });
  render(
    <Wrapper>
      <LibraryView
        initial={{ collectionId: 4, label: "测试合集" }}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("共 0 部");
  fireEvent.click(screen.getByText("筛选"));
  fireEvent.change(screen.getByLabelText("最低分"), { target: { value: "8" } });
  fireEvent.change(screen.getByLabelText("最高分"), { target: { value: "2" } });
  expect((screen.getByText("应用") as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByText("重置"));
  expect((screen.getByText("应用") as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByText("应用"));
  expect(list).toHaveBeenLastCalledWith(
    expect.objectContaining({ collectionId: 4 }),
  );
  expect(screen.getByText("测试合集 ×")).toBeTruthy();
});

it("注音按 Unicode 字符限制 512 字且保留完整标题", async () => {
  vi.stubGlobal("IntersectionObserver", undefined);
  const { Wrapper, api } = fixture();
  const head = "テ".repeat(511) + "𠮷";
  const text = head + "尾";
  const gloss = vi.spyOn(api, "glossTexts").mockResolvedValue({
    items: [[{ text: head, gloss: null }]],
  });
  const { container } = render(
    <Wrapper initial={{ gloss: true }}>
      <Title text={text} />
    </Wrapper>,
  );
  await waitFor(() => expect(gloss).toHaveBeenCalledWith([head]));
  expect(container.textContent).toBe(text);
});

it("同作品笔记和评分写入跨详情重开保持顺序，详情等待队列完成", async () => {
  const api = createApi();
  let finish!: (value: Response) => void;
  const first = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const fetcher = vi
    .fn()
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce(json({ notes: "新笔记", notesUpdatedAt: 2 }))
    .mockResolvedValueOnce(json({ workId: 2, rating: 17 }))
    .mockResolvedValueOnce(json({ ...work, notes: "新笔记", rating: 17 }));
  vi.stubGlobal("fetch", fetcher);
  const old = api.setWorkNotes(2, "旧笔记");
  const next = api.setWorkNotes(2, "新笔记");
  const rating = api.setWorkRating(2, 17);
  const detail = api.getWorkDetail(2);
  expect(fetcher).toHaveBeenCalledTimes(1);
  finish(json({ notes: "旧笔记", notesUpdatedAt: 1 }));
  await Promise.all([old, next, rating]);
  await expect(detail).resolves.toMatchObject({ notes: "新笔记", rating: 17 });
  expect(
    fetcher.mock.calls.map(([path, options]) => [path, options.body]),
  ).toEqual([
    ["/api/v1/works/2/notes", JSON.stringify({ notes: "旧笔记" })],
    ["/api/v1/works/2/notes", JSON.stringify({ notes: "新笔记" })],
    ["/api/v1/works/2/rating", JSON.stringify({ rating: 17 })],
    ["/api/v1/works/2", undefined],
  ]);
});

it("退出登录后旧会话队列中的笔记不会用新会话发送", async () => {
  const api = createApi();
  let finish!: (value: Response) => void;
  const first = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const fetcher = vi
    .fn()
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(json(server));
  vi.stubGlobal("fetch", fetcher);
  const old = api.setWorkNotes(2, "旧笔记");
  const queued = expect(api.setWorkNotes(2, "待保存")).rejects.toMatchObject({
    code: "unauthorized",
  });
  await api.logout();
  await api.login("123456", "测试设备");
  finish(json({ notes: "旧笔记", notesUpdatedAt: 1 }));
  await old;
  await queued;
  expect(fetcher.mock.calls.map(([path]) => path)).toEqual([
    "/api/v1/works/2/notes",
    "/api/v1/auth/logout",
    "/api/v1/auth/login",
  ]);
});
