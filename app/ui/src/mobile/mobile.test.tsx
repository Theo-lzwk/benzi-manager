import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useContext, useState } from "react";
import App, { MobileShell } from "./App";
import { createApi, ApiError, type Detail, type Comic } from "./api";
import { Context, defaults, Title, type Settings } from "./shared";
import { deviceIdentity, getFoldState, subscribeFoldState } from "./native";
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
import { useSpreadDecode } from "./usePagePreloader";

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
    server: {
      scanQr: vi.fn(),
      savePairing: vi.fn(),
      openServerManager: vi.fn(),
    },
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
    if (path.endsWith("pair"))
      return json({ ...server, role: "reader", userId: 1 });
    return json({ total: 0, items: [] });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText("共 0 部");
  expect(screen.queryByLabelText("多选")).toBeNull();
  expect(JSON.parse(String(fetcher.mock.calls[0][1].body))).toEqual({
    pairToken: "sample",
    deviceName: "Android",
    deviceId: expect.stringMatching(/^[a-f0-9-]{36}$/),
  });
  expect(location.search).toBe("");
  expect(location.hash).toBe("#home");
  expect(b.server.savePairing).toHaveBeenCalledWith(location.origin, "测试机");
  fireEvent.click(screen.getByLabelText("设置"));
  fireEvent.click(screen.getByText("浅色"));
  expect(document.documentElement.style.colorScheme).toBe("light");
  expect(JSON.parse(localStorage.getItem("mobile.settings")!).theme).toBe(
    "light",
  );
});
it("401 回到登录页，429 倒计时结束可再次登录", async () => {
  const native = bridge();
  const identities: string[] = [];
  let attempts = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init: RequestInit) => {
      if (path.endsWith("/login"))
        identities.push(JSON.parse(String(init.body)).deviceId);
      if (path.endsWith("/me"))
        return json({ error: { message: "过期" } }, 401);
      if (path.endsWith("/login") && !attempts++)
        return json({ error: { retryAfterSec: 2 } }, 429);
      if (path.includes("works")) return json({ items: [], total: 0 });
      if (path.endsWith("/login"))
        return json({ ...server, role: "reader", userId: 1 });
      return json(server);
    }),
  );
  render(<App />);
  await screen.findByText(server.serverName);
  expect(screen.getByLabelText("未连接")).toBeTruthy();
  fireEvent.click(screen.getByText("扫码连接"));
  expect(native.server.scanQr).toHaveBeenCalledOnce();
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
  await screen.findByText("共 0 部");
  expect(screen.queryByLabelText("多选")).toBeNull();
  expect(identities).toEqual([
    deviceIdentity().deviceId,
    deviceIdentity().deviceId,
  ]);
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
  await waitFor(() => expect(decode).toHaveBeenCalledTimes(3));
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
  fireEvent.click(screen.getByLabelText("阅读方向"));
  fireEvent.click(screen.getByText("从左到右"));
  expect(pages()).toEqual(["第 2 页", "第 3 页"]);
  fireEvent.click(screen.getByLabelText("画质"));
  fireEvent.click(screen.getByText("高清 WebP"));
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
  expect(
    (await screen.findByLabelText("收藏")).querySelector(
      '[data-icon="bookmark"]',
    ),
  ).toBeTruthy();
  vi.useFakeTimers();
  volume("down");
  act(() => vi.advanceTimersByTime(599));
  expect(progress).not.toHaveBeenCalled();
  act(() => vi.advanceTimersByTime(1));
  expect(progress).toHaveBeenCalledOnce();
  await act(async () => {
    fireEvent.click(screen.getByLabelText("收藏"));
  });
  expect(add).toHaveBeenCalledWith(3, 1);
  expect(
    screen
      .getByLabelText("取消收藏")
      .querySelector('[data-icon="bookmarkFilled"]'),
  ).toBeTruthy();
  const slider = screen.getByLabelText("页码") as HTMLInputElement;
  expect([slider.min, slider.max, slider.value]).toEqual(["0", "8", "1"]);
  fireEvent.change(slider, { target: { value: "5" } });
  expect(screen.getByText("6/9")).toBeTruthy();
  expect(screen.getByAltText("第 7 页")).toBeTruthy();
  expect(screen.queryByLabelText("临时显示广告页")).toBeNull();
  fireEvent.click(screen.getByLabelText("设置"));
  fireEvent.click(screen.getByLabelText("临时显示广告页"));
  expect(slider.max).toBe("9");
  fireEvent.change(screen.getByLabelText("页码"), { target: { value: "5" } });
  expect(screen.getByAltText("第 6 页")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("临时显示广告页"));
  expect(slider.value).toBe("5");
  expect(screen.getByAltText("第 7 页")).toBeTruthy();
});
it("左右热区按 RTL 翻页，双击缩放后拦截误触，中区切换 HUD", async () => {
  const { Wrapper } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByLabelText("收藏");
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
  const zoomed = container.querySelector(".canvas")!;
  fireEvent.pointerDown(zoomed, { pointerId: 1, clientX: 40, clientY: 10 });
  fireEvent.pointerMove(zoomed, { pointerId: 1, clientX: 180, clientY: 10 });
  fireEvent.pointerUp(zoomed, { pointerId: 1, clientX: 180, clientY: 10 });
  expect(screen.getByAltText("第 1 页")).toBeTruthy();
  tap(0.1);
  await settle();
  expect(screen.getByAltText("第 1 页")).toBeTruthy();
  tap(0.5);
  await settle();
  expect(screen.queryByLabelText("收藏")).toBeNull();
});
it("详情注音、半星、失焦保存与清空、标签跳转", async () => {
  vi.stubGlobal("IntersectionObserver", undefined);
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "glossTexts").mockResolvedValue({
    items: [[{ text: work.title, gloss: "测试" }]],
  });
  const rate = vi
    .spyOn(api, "setWorkRating")
    .mockResolvedValue({ workId: 2, rating: 1 });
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
  fireEvent.keyDown(screen.getByRole("group", { name: "评分" }), {
    key: "ArrowRight",
  });
  expect(rate).toHaveBeenCalledWith(2, 1);
  expect(screen.queryByLabelText("感想与笔记")).toBeNull();
  fireEvent.click(screen.getByText("添加你的想法"));
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "记录" } });
  fireEvent.blur(area);
  await screen.findByText("已保存");
  expect(save).toHaveBeenCalledWith(2, "记录");
  save.mockRejectedValueOnce(new Error("连接中断"));
  fireEvent.change(area, { target: { value: "待保存" } });
  fireEvent.blur(area);
  fireEvent.click(screen.getByRole("button", { name: "待保存" }));
  expect(screen.queryByLabelText("感想与笔记")).toBeNull();
  await screen.findByText("保存失败，请重试");
  fireEvent.click(screen.getByRole("button", { name: "待保存" }));
  fireEvent.click(screen.getByLabelText("保存"));
  await screen.findByText("已保存");
  expect(save).toHaveBeenLastCalledWith(2, "待保存");
  fireEvent.click(screen.getByLabelText("清空"));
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
  vi.spyOn(api, "listSeries").mockResolvedValue({
    items: [{ name: "新系列", seriesId: 3, workCount: 1 }],
  });
  const choose = vi.fn(),
    detail = vi.fn();
  render(
    <Wrapper>
      <CollectionsView series={choose} choose={choose} />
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
  fireEvent.click(await screen.findByText("新系列"));
  expect(choose).toHaveBeenCalledWith(3, "新系列");
  const score = await screen.findByText("8.5");
  expect(score.querySelector("svg.heart")).toBeTruthy();
  fireEvent.click(score);
  expect(detail).toHaveBeenCalledWith(2);
  expect(api.listWorks).toHaveBeenCalledWith(
    expect.objectContaining({ collectionId: 4 }),
  );
  const cover = screen.getByAltText(work.title + " 的封面");
  expect(cover.getAttribute("src")).toBe(api.comicCoverUrl(3, "v"));
  expect(screen.getByRole("progressbar").getAttribute("value")).toBe("5");
  fireEvent.error(cover);
  expect(cover.hidden).toBe(true);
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
  fireEvent.click(screen.getByLabelText("合集"));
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
  const pages = container.querySelector<HTMLElement>(".pages")!;
  expect(pages.style.transition).toBe("none");
  fireEvent.pointerUp(canvas, left);
  fireEvent.pointerUp(canvas, { pointerId: 2, clientX: 500, clientY: 40 });
  expect(pages.style.transition).toContain("220ms");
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
  const facets = vi.spyOn(api, "getFacets").mockResolvedValue({ tags: [] });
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
  fireEvent.change(screen.getByLabelText("搜索作品"), {
    target: { value: "合成搜索" },
  });
  await waitFor(() =>
    expect(list).toHaveBeenLastCalledWith(
      expect.objectContaining({ q: "合成搜索" }),
    ),
  );
  fireEvent.click(screen.getByText("筛选"));
  fireEvent.change(screen.getByLabelText("最低分"), { target: { value: "8" } });
  fireEvent.change(screen.getByLabelText("最高分"), { target: { value: "2" } });
  expect((screen.getByText("应用") as HTMLButtonElement).disabled).toBe(true);
  expect(facets).not.toHaveBeenCalledWith(
    expect.objectContaining({ ratingMin: 16, ratingMax: 4 }),
  );
  fireEvent.click(screen.getByText("重置"));
  expect((screen.getByText("应用") as HTMLButtonElement).disabled).toBe(false);
  expect(facets).toHaveBeenLastCalledWith(
    expect.objectContaining({ collectionId: 4, q: "合成搜索" }),
  );
  fireEvent.click(screen.getByText("应用"));
  expect(list).toHaveBeenLastCalledWith(
    expect.objectContaining({ collectionId: 4, q: "合成搜索" }),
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

it("优先原生机型和标识，浏览器在局域网持久保存 UUID", () => {
  const first = deviceIdentity();
  expect(first.deviceId).toMatch(
    /^[\da-f]{8}-[\da-f]{4}-4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/,
  );
  expect(localStorage.getItem("benzi.mobile.deviceId")).toBe(first.deviceId);
  expect(deviceIdentity()).toEqual(first);
  vi.stubGlobal("BenziNative", {
    ...bridge(),
    device: {
      getAppInfo: () => ({ deviceModel: "测试机", deviceId: "native-id" }),
    },
  });
  expect(deviceIdentity()).toEqual({
    deviceName: "测试机",
    deviceId: "native-id",
  });
});
it("存储不可用时登录重试仍沿用本次页面的设备标识", () => {
  vi.stubGlobal("localStorage", {
    getItem() {
      throw new Error("存储不可用");
    },
    setItem() {
      throw new Error("存储不可用");
    },
  });
  const first = deviceIdentity();
  expect(deviceIdentity()).toEqual(first);
  vi.unstubAllGlobals();
  expect(deviceIdentity()).toEqual(first);
  expect(localStorage.getItem("benzi.mobile.deviceId")).toBe(first.deviceId);
});
it("跟随系统通知原生，设置搜索与两种返回入口保留书架", async () => {
  const media = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", () => media);
  vi.stubGlobal("innerWidth", 390);
  const native = bridge();
  const setThemeStyle = vi.fn();
  const setStatusBarStyle = vi.fn();
  Object.assign(native.display, { setThemeStyle, setStatusBarStyle });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) =>
      json(
        path.endsWith("/me")
          ? { ...server, appVersion: "1.2.3" }
          : { items: [], total: 0 },
      ),
    ),
  );
  render(<App />);
  await screen.findByText("共 0 部");
  expect(setThemeStyle).toHaveBeenLastCalledWith(false);
  act(() => {
    media.matches = true;
    media.dispatchEvent(new Event("change"));
  });
  expect(setThemeStyle).toHaveBeenLastCalledWith(true);
  expect(setStatusBarStyle).toHaveBeenLastCalledWith(true);
  fireEvent.click(screen.getByLabelText("切换主题 · 跟随系统"));
  expect(setStatusBarStyle).toHaveBeenLastCalledWith(false);
  fireEvent.click(screen.getByLabelText("切换主题 · 浅色"));
  expect(setStatusBarStyle).toHaveBeenLastCalledWith(true);
  fireEvent.click(screen.getByLabelText("切换主题 · 深色"));
  expect(JSON.parse(localStorage.getItem("mobile.settings")!).theme).toBe(
    "system",
  );
  const search = screen.getByLabelText("搜索作品");
  fireEvent.click(screen.getByLabelText("设置"));
  expect(screen.getByText("服务端 1.2.3")).toBeTruthy();
  expect(screen.getByRole("dialog").querySelector(".sheet")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("搜索设置"), {
    target: { value: "常亮" },
  });
  fireEvent.click(screen.getByText("阅读习惯", { selector: "button" }));
  expect(screen.getByText("屏幕常亮")).toBeTruthy();
  const keep = screen.getByRole("checkbox", { name: /屏幕常亮/ });
  fireEvent.click(keep);
  expect((keep as HTMLInputElement).checked).toBe(false);
  const event = new Event("benzi:backPressed", { cancelable: true });
  act(() => {
    window.dispatchEvent(event);
  });
  expect(event.defaultPrevented).toBe(true);
  expect(screen.getByLabelText("搜索设置")).toBeTruthy();
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  await waitFor(() => expect(screen.queryByLabelText("搜索设置")).toBeNull());
  expect(screen.getByLabelText("搜索作品")).toBe(search);
  expect(window.__BenziHandleBack?.()).toBe(false);
});
it("滑动按方向映射且工具菜单可以再次点击收起", async () => {
  const { Wrapper } = fixture();
  const exit = vi.fn();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={exit} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  function swipe(x: number, y = 10) {
    const canvas = container.querySelector(".canvas")!;
    fireEvent.pointerDown(canvas, { pointerId: 1, clientX: 150, clientY: 10 });
    fireEvent.pointerUp(canvas, { pointerId: 1, clientX: x, clientY: y });
  }
  swipe(240);
  expect(screen.getByAltText("第 2 页")).toBeTruthy();
  swipe(240, 220);
  expect(screen.getByAltText("第 2 页")).toBeTruthy();
  const button = screen.getByLabelText("阅读方向");
  fireEvent.click(button);
  fireEvent.click(screen.getByText("从左到右"));
  fireEvent.click(button);
  expect(screen.queryByText("从左到右")).toBeNull();
  swipe(60);
  expect(screen.getByAltText("第 3 页")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("画质"));
  fireEvent.click(screen.getByLabelText("返回"));
  expect(screen.queryByText("原图")).toBeNull();
  expect(exit).not.toHaveBeenCalled();
  fireEvent.click(screen.getByLabelText("返回"));
  expect(exit).toHaveBeenCalledOnce();
});
it("旋转保留锚点，跨页等待同屏两个解码任务，忽略旧屏结果", async () => {
  const { Wrapper } = fixture();
  vi.stubGlobal("innerWidth", 700);
  vi.stubGlobal("innerHeight", 1000);
  const pending: (() => void)[] = [];

  const previous = Object.getOwnPropertyDescriptor(
    HTMLImageElement.prototype,
    "decode",
  );
  Object.defineProperty(HTMLImageElement.prototype, "decode", {
    configurable: true,
    value: function (this: HTMLImageElement) {
      return this.alt
        ? new Promise<void>((resolve) => pending.push(resolve))
        : Promise.resolve();
    },
  });
  try {
    const { container } = render(
      <Wrapper>
        <MediaViewerRouter
          work={work}
          target={{ workId: 2, page: 2 }}
          exit={vi.fn()}
        />
      </Wrapper>,
    );
    await screen.findByAltText("第 3 页");
    expect(container.querySelector(".spread")).toBeNull();
    vi.stubGlobal("innerWidth", 1000);
    vi.stubGlobal("innerHeight", 700);
    fireEvent(window, new Event("orientationchange"));
    expect(screen.getByAltText("第 3 页")).toBeTruthy();
    expect(pending).toHaveLength(2);
    volume("down");
    expect(pending).toHaveLength(4);
    await act(async () => {
      pending[0]();
      pending[1]();
      pending[2]();
    });
    expect(container.querySelector(".decoded")).toBeNull();
    await act(async () => pending[3]());
    expect(container.querySelector(".decoded")).toBeTruthy();
  } finally {
    if (previous)
      Object.defineProperty(HTMLImageElement.prototype, "decode", previous);
    else Reflect.deleteProperty(HTMLImageElement.prototype, "decode");
  }
});
it("双页解码兼容分支换屏时解除旧图片监听", async () => {
  const pages = document.createElement("div");
  const images = [document.createElement("img"), document.createElement("img")];
  for (const img of images) {
    Object.defineProperty(img, "decode", { value: undefined });
    Object.defineProperty(img, "complete", { value: false });
    pages.append(img);
  }
  const removed = vi.spyOn(images[0], "removeEventListener");
  const roll = { current: pages };
  const onError = vi.fn();
  const hook = renderHook(() => useSpreadDecode(roll, "first", onError));
  hook.unmount();
  expect(removed).toHaveBeenCalledWith("load", expect.any(Function));
  expect(removed).toHaveBeenCalledWith("error", expect.any(Function));
  await act(async () => {
    images.forEach((img) => img.dispatchEvent(new Event("load")));
  });
  expect(pages.classList.contains("decoded")).toBe(false);
  expect(onError).not.toHaveBeenCalled();
});
it("双页任一解码失败时不揭开另一页，提示重试", async () => {
  const pages = document.createElement("div");
  const images = [document.createElement("img"), document.createElement("img")];
  Object.defineProperty(images[0], "decode", {
    value: () => Promise.resolve(),
  });
  Object.defineProperty(images[1], "decode", {
    value: () => Promise.reject(new Error("解码失败")),
  });
  pages.append(...images);
  const onError = vi.fn();
  const roll = { current: pages };
  renderHook(() => useSpreadDecode(roll, "pair", onError));
  await waitFor(() => expect(onError).toHaveBeenCalledExactlyOnceWith(false));
  expect(pages.classList.contains("decoded")).toBe(false);
});
it("聚合切换命名空间并过滤无效标签", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listWorks").mockResolvedValue({ items: [], total: 0 });
  const facets = vi.spyOn(api, "getFacets").mockResolvedValue({
    tags: [
      { id: 1, namespace: "author", name: "甲", count: 3 },
      { id: 2, namespace: "circle", name: "乙", count: 1 },
      { id: 3, namespace: "character", name: "空", count: 0 },
      { id: 4, namespace: "ip", name: " ", count: 2 },
    ],
  });
  render(
    <Wrapper>
      <LibraryView
        initial={{ collectionId: 7 }}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  fireEvent.click(screen.getByText("筛选"));
  await screen.findByText("甲 · 3");
  expect(facets).toHaveBeenCalledWith(
    expect.objectContaining({ collectionId: 7 }),
  );
  expect(screen.queryByText("角色")).toBeNull();
  expect(screen.queryByText("原作")).toBeNull();
  fireEvent.click(screen.getByText("社团"));
  expect(screen.getByText("乙 · 1")).toBeTruthy();
});
it("详情中文标签、半心点选与清除、展开预览后直达物理页", async () => {
  const { Wrapper, api, open } = fixture();
  vi.mocked(api.getWorkDetail).mockResolvedValue({
    ...work,
    tags: [{ id: 2, name: "甲", namespace: "ip" }],
    editions: [{ ...work.editions[0], pageCount: 20 }],
  });
  const rate = vi
    .spyOn(api, "setWorkRating")
    .mockImplementation(async (workId, rating) => ({ workId, rating }));
  render(
    <Wrapper>
      <WorkDetailView id={2} back={vi.fn()} tag={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("原作");
  expect(screen.queryByText("版本")).toBeNull();
  expect(screen.getByAltText("第 1 页").nextElementSibling?.className).toBe(
    "pageBadge",
  );
  expect(screen.getAllByLabelText(/^[1-5] 颗心$/)).toHaveLength(5);
  const heart = screen.getByLabelText("5 颗心");
  vi.spyOn(heart, "getBoundingClientRect").mockReturnValue({
    left: 0,
    width: 40,
  } as DOMRect);
  await act(async () => fireEvent.click(heart, { detail: 1, clientX: 5 }));
  expect(rate).toHaveBeenCalledWith(2, 18);
  await act(async () => fireEvent.click(screen.getByLabelText("清除评分")));
  expect(rate).toHaveBeenCalledWith(2, null);
  expect(screen.getAllByAltText(/^第 .* 页$/)).toHaveLength(18);
  fireEvent.click(screen.getByText("展开全部页面"));
  fireEvent.click(screen.getByAltText("第 20 页"));
  expect(open).toHaveBeenCalledWith({ workId: 2, editionId: 3, page: 19 });
});

it("原生返回依次关闭菜单、阅读器、详情和筛选，根页放行", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(server);
      if (path.endsWith("/works/2")) return json(work);
      if (path.endsWith("/pages")) return json(comic);
      if (path.includes("/facets")) return json({ tags: [] });
      if (path.endsWith("/progress")) return json({ applied: true });
      return json({
        items: [{ ...work, ...work.editions[0], editionId: 3 }],
        total: 1,
      });
    }),
  );
  render(<App />);
  const back = () =>
    act(() => {
      expect(window.__BenziHandleBack?.()).toBe(true);
    });
  fireEvent.click(await screen.findByText(work.title));
  fireEvent.click(await screen.findByText("开始阅读"));
  fireEvent.click(await screen.findByLabelText("画质"));
  expect(screen.getByText("原图")).toBeTruthy();
  back();
  expect(screen.queryByText("原图")).toBeNull();
  expect(screen.getByLabelText("页码")).toBeTruthy();
  back();
  await screen.findByText("开始阅读");
  back();
  fireEvent.click(await screen.findByText("筛选"));
  expect(screen.getByText("取消")).toBeTruthy();
  back();
  expect(screen.queryByText("取消")).toBeNull();
  expect(window.__BenziHandleBack?.()).toBe(false);
});

const card = {
  ...work,
  ...work.editions[0],
  editionId: 3,
  addedAt: 1,
  title: "示例 第1卷",
  rating: 10,
};
it("追加加载去重且按服务端行数翻页，已断开的观察器不会回退偏移", async () => {
  const callbacks: (() => void)[] = [];
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
        callbacks.push(() => cb([{ isIntersecting: true }]));
      }
      observe() {}
      disconnect() {}
    },
  );
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValueOnce({ total: 3, items: [card] })
    .mockResolvedValueOnce({ total: 3, items: [card] })
    .mockResolvedValueOnce({
      total: 3,
      items: [{ ...card, workId: 4, title: "追加末卷" }],
    });
  render(
    <Wrapper>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  act(() => callbacks[0]());
  await waitFor(() => expect(callbacks).toHaveLength(2));
  expect(screen.getAllByText(card.title)).toHaveLength(1);
  act(() => callbacks[1]());
  await screen.findByText("追加末卷");
  expect(screen.getByText("已加载全部")).toBeTruthy();
  act(() => callbacks[0]());
  expect(list.mock.calls.map(([params]) => params?.offset)).toEqual([0, 1, 2]);
});
it("访客只读，筛选遮罩阻断搜索，列表和极简模式保留追加结果", async () => {
  let reach = () => {};
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
        reach = () => cb([{ isIntersecting: true }]);
      }
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me"))
        return json({ ...server, role: "reader", userId: 1 });
      if (path.includes("facets")) return json({ tags: [] });
      return json({
        total: 2,
        items: [
          path.includes("offset=1")
            ? { ...card, workId: 4, title: "末卷" }
            : card,
        ],
      });
    }),
  );
  render(<App />);
  await screen.findByText(card.title);
  expect(screen.queryByLabelText("多选")).toBeNull();
  expect(
    screen.getByLabelText("书架").querySelector('[data-icon="libraryFilled"]'),
  ).toBeTruthy();
  expect(
    screen
      .getByLabelText("切换主题 · 跟随系统")
      .querySelector('[data-icon="system"]'),
  ).toBeTruthy();
  act(() => reach());
  await screen.findByText("末卷");
  expect(screen.getByText("已加载全部")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("列表"));
  expect(screen.getAllByText(/10 页 · 未读 · 5 分/)).toHaveLength(2);
  fireEvent.click(screen.getByLabelText("仅显示标题"));
  expect(screen.queryByText(/未读/)).toBeNull();
  const search = screen.getByLabelText("搜索作品");
  const clicked = vi.fn();
  search.addEventListener("click", clicked);
  fireEvent.click(screen.getByText("筛选"));
  const drawer = screen.getByRole("dialog");
  expect((drawer as HTMLDialogElement).open).toBe(true);
  await screen.findByText("暂无匹配标签");
  fireEvent.click(drawer.closest(".scrim")!);
  expect(clicked).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByText(card.title)).toBeTruthy();
});
it("旧会话默认管理员，共同前缀归入系列，二次确认后才移入回收站", async () => {
  const writes = vi.fn();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init: RequestInit) => {
      if (path.endsWith("/me")) return json(server);
      if (init.method === "POST") {
        writes(path, JSON.parse(String(init.body)));
        return json({ assigned: 2, trashed: 1, failed: 0 });
      }
      if (path.includes("library/series")) return json({ items: [] });
      return json({
        total: 2,
        items: [
          { ...card, title: "示例😀" },
          { ...card, workId: 4, title: "示例😁" },
        ],
      });
    }),
  );
  render(<App />);
  await screen.findByText("示例😀");
  fireEvent.click(screen.getByLabelText("多选"));
  fireEvent.click(screen.getByText("示例😀"));
  fireEvent.click(screen.getByText("示例😁"));
  fireEvent.click(screen.getByText("归入系列"));
  await screen.findByLabelText("已有系列");
  expect((screen.getByLabelText("系列名") as HTMLInputElement).value).toBe(
    "示例",
  );
  fireEvent.click(screen.getByText("确认归入系列"));
  await screen.findByText("示例😀");
  await waitFor(() =>
    expect(writes).toHaveBeenCalledWith("/api/v1/works/series", {
      workIds: [2, 4],
      name: "示例",
    }),
  );
  await screen.findByText("已归入 2 部");
  const target = await screen.findByText("示例😀");
  vi.useFakeTimers();
  fireEvent.pointerDown(target, {
    pointerId: 1,
    isPrimary: true,
    button: 0,
    clientX: 0,
    clientY: 0,
  });
  fireEvent.pointerMove(target, { pointerId: 1, clientX: 0, clientY: 20 });
  act(() => vi.advanceTimersByTime(451));
  expect(screen.queryByText("归入系列")).toBeNull();
  fireEvent.pointerCancel(target, { pointerId: 1 });
  fireEvent.pointerDown(target, { pointerId: 1, isPrimary: true, button: 0 });
  act(() => vi.advanceTimersByTime(451));
  fireEvent.pointerUp(target, { pointerId: 1 });
  fireEvent.click(target);
  vi.useRealTimers();
  fireEvent.click(screen.getByText("移入回收站"));
  expect((screen.getByRole("dialog") as HTMLDialogElement).open).toBe(true);
  expect(screen.getByText(/可在电脑回收站恢复/)).toBeTruthy();
  expect(writes).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByText("确认移入回收站"));
  await waitFor(() =>
    expect(writes).toHaveBeenCalledWith("/api/v1/works/trash", {
      workIds: [2],
    }),
  );
});

it("回收站请求断线后刷新书架，退出确认以避免盲目重试", async () => {
  let reads = 0;
  const trash = vi.fn();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json({ ...server, role: "admin" });
      if (path.endsWith("/works/trash")) {
        trash();
        throw new TypeError("连接中断");
      }
      reads++;
      return json({ total: 1, items: [card] });
    }),
  );
  render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("多选"));
  fireEvent.click(screen.getByText(card.title));
  fireEvent.click(screen.getByText("移入回收站"));
  fireEvent.click(screen.getByText("确认移入回收站"));
  await screen.findByText(/回收站操作结果未知/);
  await screen.findByText(card.title);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByText("确认移入回收站")).toBeNull();
  expect(trash).toHaveBeenCalledOnce();
  expect(reads).toBe(2);
});

it("全部为广告时不显示虚假总页数，临时显示后可切换高度与封面", async () => {
  const { Wrapper, api } = fixture();
  vi.mocked(api.comicPages).mockResolvedValue({
    ...comic,
    pageCount: 1,
    adPages: [0],
  });
  const { container } = render(
    <Wrapper>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("全部页面均已标为广告，暂无可读页面");
  expect(screen.queryByLabelText("页码")).toBeNull();
  fireEvent.click(screen.getByText("临时显示广告页"));
  expect(screen.getByText("1/1")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("布局"));
  fireEvent.click(screen.getByText("填满高度"));
  expect(container.querySelector(".reader")?.getAttribute("data-fit")).toBe(
    "height",
  );
  expect(screen.getByRole("checkbox", { name: /封面单独成页/ })).toBeTruthy();
});
