import { useColumns } from "./useColumns";
import { tagLabel, groupTags, mediaName } from "./tags";
import { MobileRating, useWorkRating } from "./MobileRating";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useContext, useState } from "react";

import { Navigation, Route, scope, type Page } from "./navigation";
import { capture, restore } from "./scrollAnchor";
import App, { MobileShell } from "./App";
import { createApi, ApiError, type Detail, type Comic } from "./api";
import { Context, defaults, Title, type Settings } from "./shared";
import {
  deviceIdentity,
  getFoldState,
  openRelease,
  subscribeFoldState,
} from "./native";
import { MediaViewerRouter } from "./media/MediaViewerRouter";
import {
  MediaPlayerContext,
  MediaPlayerProvider,
} from "./media/MiniPlayerSlot";
import { WorkDetailView } from "./WorkDetailView";
import { AuthorView, LibraryView } from "./LibraryView";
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
const rawJson = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });
// 新服务在所有含评分的响应中明确标注单位，旧响应使用 rawJson。
const json = (body: unknown, status = 200) =>
  rawJson(
    body &&
      typeof body === "object" &&
      ("items" in body || "tags" in body || "rating" in body)
      ? { ratingVersion: 2, ...body }
      : body,
    status,
  );
const server = { serverName: "合成书库", capabilities: ["integerRatings"] };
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
    identity = { role: "admin" },
  }: {
    children: React.ReactNode;
    initial?: Partial<Settings>;
    identity?: { role?: "admin" | "reader"; userId?: number };
  }) {
    const [settings, set] = useState({ ...defaults, ...initial });
    return (
      <Context.Provider
        value={{
          clean: !settings.fullTitle,
          identity,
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
    return json({ total: 0, items: [], ratingVersion: 2 });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText("共 0 本");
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
      if (path.includes("works"))
        return json({ items: [], total: 0, ratingVersion: 2 });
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
  await screen.findByText("共 0 本");
  expect(screen.queryByLabelText("多选")).toBeNull();
  expect(identities).toEqual([
    deviceIdentity().deviceId,
    deviceIdentity().deviceId,
  ]);
});
it("旧服务只支持旧端的 17，新端在读写评分之前提示升级", async () => {
  const api = createApi();
  // 旧服务忽略新增 JSON 字段，若新端误发同路径 PUT，会直接污染旧值。
  let legacy: number | null = 17;
  const fetcher = vi.fn(async (path: string, init?: RequestInit) => {
    if (path.endsWith("/health")) return rawJson({ capabilities: ["comic"] });
    if (path.endsWith("/works/2/rating") && init?.method === "PUT")
      legacy = JSON.parse(String(init.body)).rating;
    return rawJson({ rating: legacy });
  });
  vi.stubGlobal("fetch", fetcher);
  for (const run of [
    () => api.listWorks(),
    () => api.getWorkDetail(2),
    () => api.listCollections(),
    () => api.getFacets({ ratingMax: 9 }),
    () => api.setWorkRating(2, 9),
    () => api.setWorkRating(2, null),
  ])
    await expect(run()).rejects.toThrow("升级桌面端");
  expect(fetcher.mock.calls).toEqual([["/api/v1/health", expect.anything()]]);
  const readLegacy = async () =>
    (await (await fetch("/api/v1/works/2")).json()).rating;
  expect(await readLegacy()).toBe(17);
  for (const rating of [null, 17]) {
    await fetch("/api/v1/works/2/rating", {
      method: "PUT",
      body: JSON.stringify({ rating }),
    });
    expect(await readLegacy()).toBe(rating);
  }
});

it("连接旧桌面端时书架显示升级提示", async () => {
  const fetcher = vi.fn(async () =>
    rawJson({ serverName: "旧服务", capabilities: ["comic"], role: "admin" }),
  );
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  expect(await screen.findByText(/评分协议不兼容，请升级桌面端/)).toBeTruthy();
});

it("能力确认后仍拒绝没有版本声明的旧响应", async () => {
  const api = createApi();
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(json(server))
      .mockResolvedValueOnce(rawJson({ rating: 9 })),
  );
  await expect(api.getWorkDetail(2)).rejects.toThrow("升级桌面端");
});

it("接口编码筛选、版本、预览、鉴权失效和无内容响应", async () => {
  const cb = vi.fn(),
    api = createApi(cb);
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(json(server))
    .mockResolvedValueOnce(json({ ratingVersion: 2 }))
    .mockResolvedValueOnce(json({}))
    .mockResolvedValueOnce(json({ error: { code: "expired" } }, 401))
    .mockResolvedValueOnce(new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", fetcher);
  await api.listWorks({ includeTags: [1, 2], desc: false, ratingMin: 1 });
  expect(fetcher.mock.calls[1][0]).toBe(
    "/api/v1/library/works?includeTags=1%2C2&desc=false&ratingMin=1&ratingVersion=2",
  );
  await api.comicPages(3, true);
  expect(fetcher.mock.calls[2][0]).toMatch(/pages\?preview=1$/);
  expect(api.comicThumbUrl(3, 2, "a&b", 192)).toContain(
    "thumb/2?v=a%26b&w=192",
  );
  await expect(api.me()).rejects.toBeInstanceOf(ApiError);
  expect(cb).toHaveBeenCalledOnce();
  await api.comicRemoveFavorite(1);
  expect(fetcher.mock.calls[4][1].method).toBe("DELETE");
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
    Array.from(
      container.querySelectorAll(".staging img").length
        ? container.querySelectorAll(".staging img")
        : container.querySelectorAll(".decoded img"),
      (i) => i.getAttribute("alt"),
    );
  fold(840);
  expect(pages()).toEqual(["第 1 页"]);
  await waitFor(() => expect(decode).toHaveBeenCalledTimes(6));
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
  expect(sessionStorage.getItem("comic:3")).toBeNull();
  fold(840);
  await openHud(container);
  fireEvent.click(screen.getByLabelText("设置"));
  fireEvent.click(screen.getByText("从左到右"));
  expect(pages()).toEqual(["第 2 页", "第 3 页"]);
  fireEvent.click(screen.getByText("高清"));
  expect(images.at(-1)?.src).toContain("quality=high");
  expect(images[0].hasAttribute("src")).toBe(false);
  expect(api.comicPages).toHaveBeenCalledOnce();
  const wide = container.querySelector(".staging img[alt='第 3 页']")!;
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
    2,
  );
  volume("down");
  unmount();
  expect(progress).toHaveBeenLastCalledWith(
    3,
    expect.objectContaining({ page: 6 }),
    2,
  );
  for (const fn of [
    b.display.setImmersive,
    b.display.setKeepScreenOn,
    b.input.setVolumePageTurn,
  ])
    expect(fn.mock.calls).toEqual([[true], [false]]);
});
async function openHud(container: HTMLElement) {
  const canvas = container.querySelector(".canvas")!;
  const ev = {
    pointerId: 1,
    clientX: window.innerWidth * 0.5,
    clientY: 40,
  };
  fireEvent.pointerDown(canvas, ev);
  fireEvent.pointerUp(canvas, ev);
  await screen.findByLabelText("页码");
}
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
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(container);
  expect(
    screen.getByLabelText("收藏").querySelector('[data-icon="bookmark"]'),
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
it("左右热区按 RTL 翻页，连点翻页不放大，中区切换 HUD", async () => {
  const { Wrapper } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  expect(screen.queryByLabelText("收藏")).toBeNull();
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
  tap(0.1);
  tap(0.1);
  await settle();
  expect(screen.getByAltText("第 3 页")).toBeTruthy();
  expect(
    (container.querySelector(".pages") as HTMLElement).style.transform,
  ).toContain("scale(1)");
  tap(0.5);
  await settle();
  expect(screen.getByLabelText("收藏")).toBeTruthy();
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
  const clearNotes = screen.getByLabelText("清空");
  expect(clearNotes.querySelector("svg")?.dataset.icon).toBe("eraser");
  fireEvent.click(clearNotes);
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
        rating: 9,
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
      <CollectionsView
        segment={0}
        select={vi.fn()}
        change={vi.fn()}
        detail={detail}
        choose={choose}
      />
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
  const score = await screen.findByText("9");
  expect(score.querySelector("svg.heart")).toBeTruthy();
  fireEvent.click(score);
  expect(detail).toHaveBeenCalledWith(
    2,
    expect.objectContaining({ workId: 2 }),
    expect.any(Function),
  );
  expect(api.listWorks).toHaveBeenCalledWith(
    expect.objectContaining({ collectionId: 4 }),
    expect.any(AbortSignal),
  );
  const cover = screen.getByAltText(work.title + " 的封面");
  expect(cover.getAttribute("src")).toBe(api.comicCoverUrl(3, "v"));
  fireEvent.error(cover);
  expect(cover.hidden).toBe(true);
  fireEvent.load(cover);
  expect(cover.hidden).toBe(false);
  fireEvent.click(screen.getByLabelText(work.title + " 继续阅读"));
  expect(open).toHaveBeenCalledWith(expect.objectContaining({ page: 4 }));
  fireEvent.click(screen.getByText(/第 7 页/));
  expect(open).toHaveBeenCalledWith(expect.objectContaining({ page: 6 }));
});
it.each(["audio", "novel", "game", "video", "future"])(
  "%s 保留元数据并提示后续上线",
  (kind) => {
    localStorage.setItem("mobile.clean", "true");
    const { Wrapper } = fixture();
    render(
      <Wrapper>
        <MediaViewerRouter
          work={{ ...work, title: "[合成] 星海", kind, notes: "记录" }}
          target={{ workId: 2 }}
          exit={vi.fn()}
        />
      </Wrapper>,
    );
    expect(screen.getByRole("heading").textContent).toBe("星海");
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
  fireEvent.click(screen.getByLabelText("收藏"));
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
  const added = vi.spyOn(window, "addEventListener");
  render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  // 图片在布局阶段已可查询，音量键监听到 useEffect 才就绪。
  await waitFor(() =>
    expect(added).toHaveBeenCalledWith("benzi:volumeKey", expect.any(Function)),
  );
  await act(async () => {
    volume("down");
  });
  await screen.findByAltText("第 2 页");
  await act(async () => {
    window.dispatchEvent(new Event("pagehide"));
  });
  expect(progress.mock.calls.map(([, body]) => body.page)).toEqual([1]);
  await act(async () => {
    volume("down");
  });
  await screen.findByAltText("第 3 页");
  await act(async () => {
    window.dispatchEvent(new Event("pagehide"));
  });
  expect(progress.mock.calls.map(([, body]) => body.page)).toEqual([1, 2]);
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
  const facets = vi
    .spyOn(api, "getFacets")
    .mockResolvedValue({ tags: [], ratings: [] });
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
  await screen.findByText("共 0 本");
  fireEvent.change(screen.getByLabelText("搜索作品"), {
    target: { value: "合成搜索" },
  });
  await waitFor(() =>
    expect(list).toHaveBeenLastCalledWith(
      expect.objectContaining({ q: "合成搜索" }),
      expect.any(AbortSignal),
    ),
  );
  fireEvent.click(screen.getByLabelText("筛选"));
  fireEvent.change(screen.getByLabelText("最低分"), { target: { value: "8" } });
  fireEvent.change(screen.getByLabelText("最高分"), { target: { value: "2" } });
  expect((screen.getByText("应用") as HTMLButtonElement).disabled).toBe(true);
  expect(facets).not.toHaveBeenCalledWith(
    expect.objectContaining({ ratingMin: 8, ratingMax: 2 }),
  );
  const clearFilters = screen.getByText("清空筛选");
  expect(clearFilters.querySelector("svg")?.dataset.icon).toBe("eraser");
  fireEvent.click(clearFilters);
  expect((screen.getByText("应用") as HTMLButtonElement).disabled).toBe(false);
  expect(facets).toHaveBeenLastCalledWith(
    expect.objectContaining({ collectionId: 4, q: "合成搜索" }),
  );
  fireEvent.click(screen.getByText("应用"));
  expect(list).toHaveBeenLastCalledWith(
    expect.objectContaining({ collectionId: 4, q: "合成搜索" }),
    expect.any(AbortSignal),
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
    .mockResolvedValueOnce(json(server))
    .mockResolvedValueOnce(json({ workId: 2, rating: 9, ratingVersion: 2 }))
    .mockResolvedValueOnce(
      json({ ...work, notes: "新笔记", rating: 9, ratingVersion: 2 }),
    );
  vi.stubGlobal("fetch", fetcher);
  const old = api.setWorkNotes(2, "旧笔记");
  const next = api.setWorkNotes(2, "新笔记");
  const rating = api.setWorkRating(2, 9);
  const detail = api.getWorkDetail(2);
  expect(fetcher).toHaveBeenCalledTimes(1);
  finish(json({ notes: "旧笔记", notesUpdatedAt: 1 }));
  await Promise.all([old, next, rating]);
  await expect(detail).resolves.toMatchObject({ notes: "新笔记", rating: 9 });
  expect(
    fetcher.mock.calls.map(([path, options]) => [path, options.body]),
  ).toEqual([
    ["/api/v1/works/2/notes", JSON.stringify({ notes: "旧笔记" })],
    ["/api/v1/works/2/notes", JSON.stringify({ notes: "新笔记" })],
    ["/api/v1/health", undefined],
    [
      "/api/v1/works/2/rating-v2",
      JSON.stringify({ rating: 9, ratingVersion: 2 }),
    ],
    ["/api/v1/works/2?ratingVersion=2", undefined],
  ]);
});

it("退出阅读器后的详情读取等待尚未完成的进度同步，取消后不再读取", async () => {
  const api = createApi();
  let finish!: (value: Response) => void;
  const pending = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const fetcher = vi
    .fn()
    .mockReturnValueOnce(pending)
    .mockResolvedValueOnce(json(server))
    .mockResolvedValueOnce(json({ ...work, ratingVersion: 2 }));
  vi.stubGlobal("fetch", fetcher);
  const write = api.comicSetProgress(3, { page: 4 }, 2);
  const controller = new AbortController();
  const canceled = api.getWorkDetail(2, controller.signal);
  const error = expect(canceled).rejects.toMatchObject({ name: "AbortError" });
  controller.abort();
  const detail = api.getWorkDetail(2);
  expect(fetcher).toHaveBeenCalledTimes(1);
  finish(json({ page: 4, pageCount: 10, applied: true, updatedAt: 1 }));
  await write;
  await error;
  await expect(detail).resolves.toMatchObject(work);
  expect(fetcher.mock.calls.map(([path]) => path)).toEqual([
    "/api/v1/comic/editions/3/progress",
    "/api/v1/health",
    "/api/v1/works/2?ratingVersion=2",
  ]);
});

it("返回详情时等待正在执行的推荐标签操作", async () => {
  const api = createApi();
  let finish!: (value: Response) => void;
  const first = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const fetcher = vi
    .fn()
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(json(server))
    .mockResolvedValueOnce(json({ ...work, ratingVersion: 2 }));
  vi.stubGlobal("fetch", fetcher);
  const accepted = api.acceptTag(2, 8);
  const ignored = api.ignoreTag(2, 9);
  const detail = api.getWorkDetail(2);
  expect(fetcher).toHaveBeenCalledTimes(1);
  finish(new Response(null, { status: 204 }));
  await Promise.all([accepted, ignored]);
  await expect(detail).resolves.toMatchObject(work);
  expect(fetcher.mock.calls.map(([path]) => path)).toEqual([
    "/api/v1/works/2/tags/8/accept",
    "/api/v1/works/2/tags/9/ignore",
    "/api/v1/health",
    "/api/v1/works/2?ratingVersion=2",
  ]);
});

it("重新打开历史页等待删除完成，离开的查询不会发出", async () => {
  const api = createApi();
  let finish!: (value: Response) => void;
  const first = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const fetcher = vi
    .fn()
    .mockReturnValueOnce(first)
    .mockResolvedValueOnce(json({ entries: [], next: null }));
  vi.stubGlobal("fetch", fetcher);
  const deleted = api.deleteHistory(7);
  const controller = new AbortController();
  const canceled = api.listHistory({}, controller.signal);
  const error = expect(canceled).rejects.toMatchObject({ name: "AbortError" });
  controller.abort();
  const history = api.listHistory();
  expect(fetcher).toHaveBeenCalledTimes(1);
  finish(new Response(null, { status: 204 }));
  await deleted;
  await error;
  await expect(history).resolves.toEqual({ entries: [], next: null });
  expect(fetcher.mock.calls.map(([path]) => path)).toEqual([
    "/api/v1/library/history/7",
    "/api/v1/library/history",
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
  const openReleaseUrl = vi.fn();
  const apkUrl =
    "https://github.com/Theo-lzwk/benzi-manager/releases/download/v2/app.apk";
  Object.assign(native, {
    device: { getAppInfo: () => ({ appVersion: "1.1.0" }) },
    app: { openReleaseUrl },
  });
  const checks = vi.fn(() => ({
    hasUpdate: true,
    serverVersion: "1.2.3",
    latestVersion: "2.0.0",
    notes: "更新说明",
    apkUrl,
  }));
  const setThemeStyle = vi.fn();
  const setStatusBarStyle = vi.fn();
  Object.assign(native.display, { setThemeStyle, setStatusBarStyle });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) =>
      json(
        path.endsWith("/me")
          ? { ...server, appVersion: "1.2.3" }
          : path.endsWith("/update/check")
            ? checks()
            : { items: [], total: 0 },
      ),
    ),
  );
  render(<App />);
  await screen.findByText("共 0 本");
  expect(setThemeStyle).toHaveBeenLastCalledWith(false);
  act(() => {
    media.matches = true;
    media.dispatchEvent(new Event("change"));
  });
  expect(setThemeStyle).toHaveBeenLastCalledWith(true);
  expect(setStatusBarStyle).toHaveBeenLastCalledWith(true);
  fireEvent.click(screen.getByLabelText("我的"));
  fireEvent.click(screen.getByText("浅色"));
  expect(setStatusBarStyle).toHaveBeenLastCalledWith(false);
  fireEvent.click(screen.getByText("深色"));
  expect(setStatusBarStyle).toHaveBeenLastCalledWith(true);
  fireEvent.click(screen.getByText("跟随系统"));
  expect(JSON.parse(localStorage.getItem("mobile.settings")!).theme).toBe(
    "system",
  );
  const search = screen.getByText("应用与阅读设置");
  fireEvent.click(search);
  expect(document.querySelector("dialog")).toBeNull();
  expect(screen.queryByText("服务端 1.2.3")).toBeNull();
  expect(screen.getByRole("dialog").querySelector(".sheet")).toBeTruthy();
  expect(checks).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByText("版本与更新"));
  await screen.findByText("手机 App 1.1.0");
  expect(screen.getByText("服务端 1.2.3")).toBeTruthy();
  await screen.findByText("最新版本 2.0.0");
  fireEvent.click(screen.getByText("下载更新"));
  expect(openReleaseUrl).toHaveBeenCalledWith(apkUrl);
  fireEvent.click(screen.getByText("重新检查"));
  expect(checks).toHaveBeenCalledTimes(2);
  fireEvent.click(screen.getByLabelText("返回设置分类"));
  fireEvent.change(screen.getByLabelText("搜索设置"), {
    target: { value: "常亮" },
  });
  fireEvent.click(
    screen.getByText("阅读习惯", { selector: ".groupItemTitle" }),
  );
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
  expect(screen.getByText("应用与阅读设置")).toBe(search);
  fireEvent.click(screen.getByLabelText("书架"));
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
  await openHud(container);
  const button = screen.getByLabelText("设置");
  fireEvent.click(button);
  fireEvent.click(screen.getByText("从左到右"));
  fireEvent.click(screen.getByLabelText("关闭阅读设置"));
  expect(screen.queryByText("从左到右")).toBeNull();
  swipe(60);
  expect(screen.getByAltText("第 3 页")).toBeTruthy();
  fireEvent.click(button);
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
        : new Promise<void>(() => {});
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
    expect(pending).toHaveLength(3);
    volume("down");
    expect(pending).toHaveLength(5);
    await act(async () => {
      pending[0]();
      pending[1]();
      pending[2]();
      pending[3]();
    });
    expect(container.querySelector(".decoded")).toBeNull();
    await act(async () => pending[4]());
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
    ratings: [],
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
  fireEvent.click(screen.getByLabelText("筛选"));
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
    suggestions: [{ id: 7, namespace: "ip", name: "建议甲" }],
    editions: [{ ...work.editions[0], pageCount: 20, adPages: [1] }],
  });
  const rate = vi
    .spyOn(api, "setWorkRating")
    .mockImplementation(async (workId, rating) => ({ workId, rating }));
  render(
    <Wrapper>
      <WorkDetailView id={2} back={vi.fn()} tag={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("甲");
  expect(screen.getByText("作者")).toBeTruthy();
  expect(screen.getByText("社团")).toBeTruthy();
  expect(screen.queryByText("推荐标签")).toBeNull();
  expect(screen.getByText("建议甲")).toBeTruthy();
  fireEvent.click(screen.getByText("添加你的想法"));
  expect(document.activeElement).toBe(screen.getByLabelText("感想与笔记"));
  expect(screen.getByText("缩略图 · 19")).toBeTruthy();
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
  expect(rate).toHaveBeenCalledWith(2, 9);
  const resetRating = screen.getByLabelText("清除评分");
  expect(resetRating.querySelector("svg")?.dataset.icon).toBe("reset");
  await act(async () => fireEvent.click(resetRating));
  expect(rate).toHaveBeenCalledWith(2, null);
  const hearts = screen.getByRole("group", { name: "评分" });
  vi.spyOn(hearts, "getBoundingClientRect").mockReturnValue({
    left: 0,
    width: 200,
  } as DOMRect);
  fireEvent.pointerDown(heart, { clientX: 190, pointerId: 1 });
  await act(async () => {
    fireEvent.pointerMove(heart, { clientX: 110, pointerId: 1 });
    fireEvent.pointerMove(heart, { clientX: 50, pointerId: 1 });
    fireEvent.pointerUp(heart, { clientX: 50, pointerId: 1 });
  });
  expect(rate).toHaveBeenLastCalledWith(2, 3);
  expect(screen.getAllByAltText(/^第 .* 页$/)).toHaveLength(18);
  fireEvent.click(screen.getByText("展开全部页面"));
  fireEvent.click(screen.getByAltText("第 19 页"));
  expect(open).toHaveBeenCalledWith({ workId: 2, editionId: 3, page: 19 });
});

it("原生返回依次关闭菜单、阅读器、详情和筛选，根页放行", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(server);
      if (path.endsWith("/works/2?ratingVersion=2")) return json(work);
      if (path.endsWith("/pages")) return json(comic);
      if (path.includes("/facets")) return json({ tags: [] });
      if (path.endsWith("/progress")) return json({ applied: true });
      return json({
        items: [{ ...work, ...work.editions[0], editionId: 3 }],
        total: 1,
      });
    }),
  );
  const { container } = render(<App />);
  const back = () =>
    act(() => {
      expect(window.__BenziHandleBack?.()).toBe(true);
    });
  fireEvent.click(await screen.findByText(work.title));
  fireEvent.click(await screen.findByText("开始阅读"));
  await screen.findByAltText("第 1 页");
  await openHud(container);
  fireEvent.click(
    container.querySelector('.reader button[aria-label="设置"]')!,
  );
  expect(screen.getByText("原图")).toBeTruthy();
  back();
  expect(screen.queryByText("原图")).toBeNull();
  expect(screen.getByLabelText("页码")).toBeTruthy();
  back();
  await screen.findByText("开始阅读");
  back();
  fireEvent.click(await screen.findByLabelText("筛选"));
  expect(screen.getByText("取消")).toBeTruthy();
  back();
  await waitFor(() => expect(screen.queryByText("取消")).toBeNull());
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
  expect(screen.queryByText("已加载全部")).toBeNull();
  expect(screen.queryByText("加载中…")).toBeNull();
  expect(callbacks).toHaveLength(2);
  act(() => callbacks[1]());
  act(() => callbacks[0]());
  expect(list.mock.calls.map(([params]) => params?.offset)).toEqual([0, 1, 2]);
});

it("评分写入后按新排序从第一页刷新书架", async () => {
  const { Wrapper, api } = fixture();
  const second = { ...card, title: "第二卷", workId: 4, rating: 8 };
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValueOnce({ total: 2, items: [card, second] })
    .mockResolvedValueOnce({
      total: 2,
      items: [second, { ...card, rating: 1 }],
    });
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(json(server))
      .mockResolvedValue(
        json({ workId: card.workId, rating: 1, ratingVersion: 2 }),
      ),
  );
  render(
    <Wrapper>
      <LibraryView
        initial={{ sort: "rating" }}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  await act(() => api.setWorkRating(card.workId, 1));
  await waitFor(() => expect(screen.getAllByText("1")).toHaveLength(1));
  expect(list.mock.calls.map(([params]) => params?.offset)).toEqual([0, 0]);
  expect(
    screen
      .getByText(second.title)
      .compareDocumentPosition(screen.getByText(card.title)) &
      Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
});
it("隐藏书架合并评分失效，返回后才按排序刷新", async () => {
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValueOnce({ total: 1, items: [card] })
    .mockResolvedValue({ total: 1, items: [{ ...card, title: "更新后" }] });
  let changed = () => {};
  vi.spyOn(api, "onRatingChanged").mockImplementation((notify) => {
    changed = notify;
    return () => {};
  });
  const view = (hidden: boolean) => (
    <Wrapper>
      <LibraryView
        initial={{ sort: "rating" }}
        hidden={hidden}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>
  );
  const { rerender } = render(view(false));
  await screen.findByText(card.title);
  rerender(view(true));
  act(() => {
    changed();
    changed();
  });
  expect(list).toHaveBeenCalledTimes(1);
  rerender(view(false));
  await screen.findByText("更新后");
  expect(list).toHaveBeenCalledTimes(2);
});

it("访客只读，筛选遮罩阻断搜索，列表和净化标题保留追加结果", async () => {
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
  expect(screen.queryByText("已加载全部")).toBeNull();
  expect(screen.queryByText("加载中…")).toBeNull();
  fireEvent.click(screen.getByLabelText("列表"));
  expect(document.querySelectorAll(".rows .heart")).toHaveLength(2);
  expect(screen.getAllByText(/10 页.*10/)).toHaveLength(2);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  expect(screen.queryByRole("button", { name: "多选" })).toBeNull();
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  expect(screen.queryByLabelText("关闭更多")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("完整标题"));
  expect(screen.queryByText(/未读|已读/)).toBeNull();
  const search = screen.getByLabelText("搜索作品");
  const clicked = vi.fn();
  search.addEventListener("click", clicked);
  fireEvent.click(screen.getByLabelText("筛选"));
  const drawer = screen.getByRole("dialog");
  expect((drawer as HTMLDialogElement).open).toBe(true);
  expect(drawer.querySelector(".drawer > .line + .drawerBody")).toBeTruthy();
  await screen.findByText("暂无匹配的 Tag");
  fireEvent.click(drawer.closest(".scrim")!);
  expect(clicked).not.toHaveBeenCalled();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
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
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("多选"));
  fireEvent.click(screen.getByText("示例😀"));
  expect(document.querySelectorAll(".tick")).toHaveLength(2);
  expect(
    document.querySelectorAll('.tick [data-icon="checkSharp"]'),
  ).toHaveLength(1);
  expect(screen.getByLabelText("取消").textContent).toBe("");
  expect(screen.getByText("删除")).toBeTruthy();
  expect(document.querySelector(".batch strong")?.textContent).toBe("1");
  expect(document.querySelectorAll(".batchActions svg")).toHaveLength(3);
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
  fireEvent.click(screen.getByText("删除"));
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
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("多选"));
  fireEvent.click(screen.getByText(card.title));
  fireEvent.click(screen.getByText("删除"));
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
  await openHud(container);
  expect(screen.getByText("1/1")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("设置"));
  fireEvent.click(screen.getByText("填满高度"));
  expect(container.querySelector(".reader")?.getAttribute("data-fit")).toBe(
    "height",
  );
  expect(screen.getByRole("checkbox", { name: /封面单独成页/ })).toBeTruthy();
});

it("四姿态导航、外屏搜索同步聚焦、我的与历史", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 840);
  const fetcher = vi.fn(async (path: string) =>
    json(
      path.endsWith("/me")
        ? { ...server, role: "reader" }
        : path.includes("/history")
          ? { entries: [], next: null }
          : { items: [card], total: 1 },
    ),
  );
  vi.stubGlobal("fetch", fetcher);
  const { container } = render(<App />);
  await screen.findByText("共 1 本");
  const tabs = () =>
    Array.from(
      container.querySelectorAll("nav .destination"),
      (el) => el.textContent,
    );
  expect(tabs()).toEqual(["书架", "收藏", "我的"]);
  expect(screen.getByLabelText("搜索").closest("h1")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("搜索"));
  const input = screen.getByLabelText("搜索作品");
  expect(document.activeElement).toBe(input);
  expect(input.closest(".searchLayer")).toBeTruthy();
  fireEvent.change(input, { target: { value: "abc" } });
  await waitFor(() =>
    expect(fetcher.mock.calls.some(([url]) => url.includes("q=abc"))).toBe(
      true,
    ),
  );
  fireEvent.click(screen.getByLabelText("关闭搜索"));
  fireEvent.click(screen.getByLabelText("我的"));
  expect(screen.getByText("只读访客")).toBeTruthy();
  expect(screen.getByText(server.serverName)).toBeTruthy();
  fireEvent.click(screen.getByText("阅读历史"));
  await waitFor(() =>
    expect(fetcher.mock.calls.some(([url]) => url.includes("/history"))).toBe(
      true,
    ),
  );
  for (const [width, height, posture] of [
    [840, 390, "outer-landscape"],
    [600, 790, "inner-portrait"],
    [790, 600, "inner-landscape"],
  ] as const) {
    vi.stubGlobal("innerWidth", width);
    vi.stubGlobal("innerHeight", height);
    fireEvent(window, new Event("resize"));
    expect(
      container.querySelector(".shell")?.getAttribute("data-posture"),
    ).toBe(posture);
    expect(tabs()).toEqual(["书架", "收藏", "历史", "我的"]);
    expect(!!container.querySelector(".utilities")).toBe(height >= 600);
  }
});
it("收藏三段、系列按卷号排序、管理员改名并回到系列墙", async () => {
  let name = "系列甲";
  let deleted = false;
  let coverRev = "a";
  const fetcher = vi.fn(async (path: string, init: RequestInit) => {
    if (path.endsWith("/me")) return json({ ...server, role: "admin" });
    if (path.endsWith("/series/7/cover")) {
      coverRev = "b";
      return json({ seriesId: 7, coverEditionId: 3, coverRev });
    }
    if (path.endsWith("/series/7") && init.method === "DELETE") {
      deleted = true;
      return new Response(null, { status: 204 });
    }
    if (path.endsWith("/series/7") && init.method === "PATCH") {
      name = JSON.parse(String(init.body)).name;
      return json({ seriesId: 7, name });
    }
    if (path.includes("/library/series"))
      return json({
        items: deleted
          ? []
          : [{ seriesId: 7, name, workCount: 2, coverEditionId: 3, coverRev }],
      });
    if (path.includes("/library/works"))
      return json({
        items: [card, { ...card, workId: 4, title: "先卷" }],
        total: 2,
      });
    if (path.includes("/works/"))
      return json({
        ...work,
        series: [
          { id: 7, name, ordinal: path.endsWith("/4?ratingVersion=2") ? 1 : 2 },
        ],
      });
    return json({ items: [], total: 0 });
  });
  vi.stubGlobal("fetch", fetcher);
  const { container } = render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("收藏"));
  expect(
    Array.from(container.querySelectorAll(".favorites button"), (el) =>
      el.textContent?.trim(),
    ),
  ).toEqual(["合集", "系列", "书签"]);
  expect(container.querySelector(".favorites svg")).toBeNull();
  await screen.findByText("暂无智能合集");
  fireEvent.click(screen.getByText("书签"));
  await screen.findByText("暂无单页收藏");
  expect(screen.getByText("书签").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(screen.getByText("合集"));
  await screen.findByText("暂无智能合集");
  fireEvent.click(screen.getByText("系列"));
  await screen.findByText(name);
  expect(screen.queryByLabelText("重命名系列")).toBeNull();
  fireEvent.click(screen.getByText(name));
  const visiblePage = () => within(screen.getByRole("main"));
  await visiblePage().findByText("先卷");
  expect(
    container.querySelector("main:not([hidden]) .wall .card")?.textContent,
  ).toContain("先卷");
  expect(screen.queryByRole("button", { name: "筛选" })).toBeNull();
  fireEvent.click(screen.getByLabelText("重命名系列"));
  expect(screen.getByLabelText("系列名").closest(".seriesTitle")).toBeTruthy();
  expect(visiblePage().getByText("先卷")).toBeTruthy();
  fireEvent.keyDown(screen.getByLabelText("系列名"), { key: "Escape" });
  expect(screen.queryByLabelText("系列名")).toBeNull();
  fireEvent.click(screen.getByLabelText("重命名系列"));
  fireEvent.blur(screen.getByLabelText("系列名"));
  expect(screen.queryByLabelText("系列名")).toBeNull();
  fireEvent.click(screen.getByLabelText("重命名系列"));
  fireEvent.change(screen.getByLabelText("系列名"), {
    target: { value: "新名" },
  });
  fireEvent.click(screen.getByText("保存"));
  await screen.findByText("新名");
  fireEvent.click(screen.getByLabelText("返回系列"));
  await screen.findByText("新名");
  expect(container.querySelector(".series img")).toBeTruthy();
  const grid = container.querySelector<HTMLElement>(".series")!;
  expect(grid.style.gridTemplateColumns).toContain("repeat(5");
  let now = Date.now();
  vi.spyOn(Date, "now").mockImplementation(() => now);
  pinch(grid, 160, 100);
  expect(grid.style.gridTemplateColumns).toContain("repeat(6");
  fireEvent.click(screen.getByText("新名"));
  expect(screen.queryByLabelText("更换封面")).toBeNull();
  now += 170;
  fireEvent.click(screen.getByText("新名"));
  fireEvent.click(screen.getByLabelText("更换封面"));
  fireEvent.click(await visiblePage().findByText("先卷"));
  await waitFor(() => expect(screen.queryByText("恢复默认封面")).toBeNull());
  expect(fetcher).toHaveBeenCalledWith(
    "/api/v1/library/series/7/cover",
    expect.objectContaining({
      method: "PUT",
      body: JSON.stringify({ editionId: 3 }),
    }),
  );
  fireEvent.click(screen.getByLabelText("返回系列"));
  await screen.findByText("新名");
  expect(container.querySelector(".series img")?.getAttribute("src")).toContain(
    "v=b",
  );
  fireEvent.click(screen.getByText("新名"));
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("删除系列"));
  fireEvent.click(screen.getByText("确认删除系列"));
  await screen.findByText("暂无系列");
  expect(fetcher).toHaveBeenCalledWith(
    "/api/v1/library/series/7",
    expect.objectContaining({ method: "DELETE" }),
  );
});
it("净化标题保留评分，自定义排序选完或点遮罩即收起", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listWorks").mockResolvedValue({
    total: 1,
    items: [{ ...card, title: "[元数据] 星海 (作者) 【样本】" }],
  });
  render(
    <Wrapper>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("共 1 本");
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("完整标题"));
  expect(screen.getByText("[元数据] 星海 (作者) 【样本】")).toBeTruthy();
  expect(document.querySelector(".sort [data-icon=chevron]")).toBeTruthy();
  expect(localStorage.getItem("mobile.clean")).toBeNull();
  expect(screen.getByText("10")).toBeTruthy();
  const button = screen.getByLabelText("排序");
  expect(button.tagName).toBe("BUTTON");
  fireEvent.click(button);
  fireEvent.click(screen.getByRole("menuitemradio", { name: "评分" }));
  expect(screen.queryByRole("menu")).toBeNull();
  await waitFor(() =>
    expect(api.listWorks).toHaveBeenCalledWith(
      expect.objectContaining({ sort: "rating" }),
      expect.any(AbortSignal),
    ),
  );
  fireEvent.click(button);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(document.body);
  expect(screen.queryByRole("menu")).toBeNull();
});
it("离开系列时取消详情读取，迟到的改名响应不重新打开旧系列", async () => {
  let resolveRename: (response: Response) => void = () => {};
  let detailSignal: AbortSignal | null | undefined;
  let holdDetail = true;
  const fetcher = vi.fn(async (path: string, init: RequestInit) => {
    if (path.endsWith("/me")) return json({ ...server, role: "admin" });
    if (path.endsWith("/series/7") && init.method === "PATCH")
      return new Promise<Response>((resolve) => {
        resolveRename = resolve;
      });
    if (path.includes("/library/series"))
      return json({
        items: [
          { seriesId: 7, name: "系列甲", workCount: 1 },
          { seriesId: 8, name: "系列乙", workCount: 1 },
        ],
      });
    if (path.includes("/library/works"))
      return json({ items: [card], total: 1 });
    if (path.endsWith("/works/2?ratingVersion=2") && holdDetail) {
      detailSignal = init.signal;
      return new Promise<Response>((_, reject) => {
        detailSignal?.addEventListener("abort", () =>
          reject(detailSignal?.reason),
        );
      });
    }
    if (path.endsWith("/works/2?ratingVersion=2")) return json(work);
    return json({ items: [], total: 0 });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("收藏"));
  fireEvent.click(screen.getByText("系列"));
  fireEvent.click(await screen.findByText("系列甲"));
  await waitFor(() => expect(detailSignal).toBeTruthy());
  fireEvent.click(screen.getByLabelText("返回系列"));
  expect(detailSignal?.aborted).toBe(true);
  holdDetail = false;
  fireEvent.click(await screen.findByText("系列甲"));
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("重命名系列"));
  fireEvent.click(screen.getByText("保存"));
  fireEvent.click(screen.getByLabelText("书架"));
  fireEvent.click(screen.getByLabelText("收藏"));
  fireEvent.click(screen.getByText("系列"));
  fireEvent.click(await screen.findByText("系列乙"));
  await screen.findByText(card.title);
  await act(async () => resolveRename(json({ seriesId: 7, name: "新名" })));
  expect(screen.getByRole("heading", { name: "系列乙" })).toBeTruthy();
  expect(screen.queryByText("新名")).toBeNull();
});
it("单页双缓冲等待解码时保留前帧，命中缓存同步回切，画布常驻且可切换白黑底", async () => {
  const { Wrapper } = fixture();
  const pending: (() => void)[] = [];
  const descriptor = Object.getOwnPropertyDescriptor(
    HTMLImageElement.prototype,
    "decode",
  );
  Object.defineProperty(HTMLImageElement.prototype, "decode", {
    configurable: true,
    value: function (this: HTMLImageElement) {
      return new Promise<void>((resolve) => {
        if (this.alt) pending.push(resolve);
      });
    },
  });
  try {
    const { container } = render(
      <Wrapper initial={{ layoutMode: "single" }}>
        <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
      </Wrapper>,
    );
    await screen.findByAltText("第 1 页");
    const canvas = container.querySelector(".canvas");
    const reader = container.querySelector(".reader")!;
    expect(reader.getAttribute("data-background")).toBe("white");
    await act(async () => pending[0]());
    const first = container.querySelector(".decoded img");
    expect(first).toBeTruthy();
    volume("down");
    expect(container.querySelector(".decoded img")).toBe(first);
    const next = container.querySelector(".staging img");
    expect(next?.getAttribute("alt")).toBe("第 2 页");
    await act(async () => pending[1]());
    expect(container.querySelector(".decoded img")).toBe(next);
    volume("up");
    expect(container.querySelector(".decoded img")?.getAttribute("alt")).toBe(
      "第 1 页",
    );
    expect(container.querySelector(".canvas")).toBe(canvas);
    expect(container.querySelector(".decoded img")).toBe(first);
    await openHud(container);
    fireEvent.click(screen.getByLabelText("切换黑底背景"));
    expect(reader.getAttribute("data-background")).toBe("black");
  } finally {
    if (descriptor)
      Object.defineProperty(HTMLImageElement.prototype, "decode", descriptor);
    else Reflect.deleteProperty(HTMLImageElement.prototype, "decode");
  }
});

it("恢复条漫自动定位和折叠重排不写库，真实滚动才同步", async () => {
  const { Wrapper, api, progress } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "strip" }}>
      <MediaViewerRouter
        work={work}
        target={{ workId: 2, page: 2 }}
        exit={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByAltText("第 3 页");
  expect(api.comicPages).toHaveBeenCalledWith(3, true);
  const strip = container.querySelector(".strip .pages")!;
  Array.from(strip.children).forEach((child, i) =>
    Object.defineProperty(child, "offsetTop", { value: i * 100 }),
  );
  fireEvent.scroll(strip, { target: { scrollTop: 0 } });
  fireEvent.wheel(strip, { deltaY: 10 });
  fold(390);
  fireEvent.scroll(strip, { target: { scrollTop: 100 } });
  fireEvent(window, new Event("pagehide"));
  expect(progress).not.toHaveBeenCalled();
  fireEvent.touchMove(strip, { touches: [{ clientY: 50 }] });
  fireEvent.scroll(strip, { target: { scrollTop: 300 } });
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  expect(progress).toHaveBeenCalledOnce();
  expect(progress.mock.calls[0][1].page).toBe(3);
});

it("恢复的广告页重新隐藏、切换方向和画质不构成翻页", async () => {
  const { Wrapper, progress } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter
        work={work}
        target={{ workId: 2, page: 5 }}
        exit={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByAltText("第 6 页");
  await openHud(container);
  fireEvent.click(screen.getByLabelText("设置"));
  fireEvent.click(screen.getByLabelText("临时显示广告页"));
  await screen.findByAltText("第 7 页");
  fireEvent.click(screen.getByText("从左到右"));
  fireEvent.click(screen.getByText("高清"));
  fireEvent(window, new Event("pagehide"));
  expect(progress).not.toHaveBeenCalled();
});

it("条漫切换广告显示时保持物理页位置", async () => {
  const { Wrapper } = fixture();
  const scrolled: (string | null)[] = [];
  vi.spyOn(HTMLElement.prototype, "scrollIntoView").mockImplementation(
    function (this: HTMLElement) {
      scrolled.push(this.getAttribute("alt"));
    },
  );
  const { container } = render(
    <Wrapper initial={{ layoutMode: "strip" }}>
      <MediaViewerRouter
        work={work}
        target={{ workId: 2, page: 6 }}
        exit={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByAltText("第 7 页");
  expect(scrolled).toEqual(["第 7 页"]);
  await openHud(container);
  fireEvent.click(screen.getByLabelText("设置"));
  fireEvent.click(screen.getByLabelText("临时显示广告页"));
  expect(scrolled).toEqual(["第 7 页", "第 7 页"]);
  fireEvent.click(screen.getByLabelText("临时显示广告页"));
  expect(scrolled).toEqual(["第 7 页", "第 7 页", "第 7 页"]);
});
it("常驻画布在翻页后恢复原始缩放比例", async () => {
  const { Wrapper } = fixture();
  vi.stubGlobal(
    "Image",
    class {
      constructor() {
        const img = document.createElement("img");
        img.decode = vi.fn(async () => {});
        return img;
      }
    },
  );
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await waitFor(() =>
    expect(container.querySelector(".decoded img")).toBeTruthy(),
  );
  const canvas = container.querySelector(".canvas")!;
  const pages = container.querySelector<HTMLElement>(".decoded")!;
  const first = { pointerId: 1, clientX: 40, clientY: 40 };
  fireEvent.pointerDown(canvas, first);
  fireEvent.pointerDown(canvas, { pointerId: 2, clientX: 80, clientY: 40 });
  fireEvent.pointerMove(canvas, { pointerId: 2, clientX: 500, clientY: 40 });
  fireEvent.pointerUp(canvas, first);
  fireEvent.pointerUp(canvas, { pointerId: 2, clientX: 500, clientY: 40 });
  expect(pages.style.transform).toContain("scale(3.5)");
  volume("down");
  expect(container.querySelector(".canvas")).toBe(canvas);
  expect(pages.querySelector("img")?.alt).toBe("第 2 页");
  expect(pages.style.transform).toContain("scale(1)");
});
it("移动预解码窗口保留前两页和后五页，跳过广告并回收离窗节点", async () => {
  const { Wrapper, api } = fixture();
  const created: HTMLImageElement[] = [];
  vi.stubGlobal(
    "Image",
    class {
      constructor() {
        const img = document.createElement("img");
        img.decode = vi.fn(async () => {});
        created.push(img);
        return img;
      }
    },
  );
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter
        work={work}
        target={{ workId: 2, page: 3 }}
        exit={vi.fn()}
      />
    </Wrapper>,
  );
  await waitFor(() =>
    expect(container.querySelector(".decoded img")).toBeTruthy(),
  );
  const active = () =>
    created
      .filter((img) => img.hasAttribute("src"))
      .map((img) => img.getAttribute("src"))
      .sort();
  const urls = (pages: number[]) =>
    pages.map((p) => api.comicPageUrl(3, p, comic.rev, "medium")).sort();
  await waitFor(() => expect(active()).toEqual(urls([1, 2, 3, 4, 6, 7, 8, 9])));
  const hit = created.find((img) => img.getAttribute("src") === urls([4])[0])!;
  volume("down");
  expect(container.querySelector(".decoded img")).toBe(hit);
  expect(hit.decode).toHaveBeenCalledOnce();
  expect(active()).toEqual(urls([2, 3, 4, 6, 7, 8, 9]));
});
it("旧服务端用预览清单隐藏广告，系列回退代表作且访客无改名入口", async () => {
  vi.stubGlobal("IntersectionObserver", undefined);
  const { Wrapper, api, open } = fixture();
  vi.spyOn(api, "listSeries").mockResolvedValue({
    items: [{ seriesId: 8, name: "测试系列", workCount: 1 }],
  });
  vi.spyOn(api, "listWorks").mockResolvedValue({ items: [card], total: 1 });
  const { container } = render(
    <Wrapper>
      <WorkDetailView id={2} back={vi.fn()} tag={vi.fn()} />
      <CollectionsView
        segment={1}
        select={vi.fn()}
        detail={vi.fn()}
        change={vi.fn()}
        choose={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("缩略图 · 9");
  expect(api.comicPages).toHaveBeenCalledWith(3, true);
  fireEvent.click(screen.getByAltText("第 6 页"));
  expect(open).toHaveBeenCalledWith({ workId: 2, editionId: 3, page: 6 });
  await waitFor(() =>
    expect(container.querySelector(".series img")).toBeTruthy(),
  );
  expect(api.listWorks).toHaveBeenCalledWith(
    expect.objectContaining({ seriesId: 8, limit: 1 }),
  );
  expect(screen.queryByLabelText("重命名系列")).toBeNull();
});
it("详情滚动顶栏按 120px 连续渐变并限幅", () => {
  const { container } = render(
    <MediaPlayerProvider>
      <MobileShell tab={0} select={vi.fn()} detail>
        <section className="detail">
          <textarea aria-label="笔记" />
        </section>
      </MobileShell>
    </MediaPlayerProvider>,
  );
  const main = container.querySelector("main")!;
  const notes = screen.getByLabelText("笔记");
  for (const [top, value] of [
    [60, "0.5"],
    [240, "1"],
    [0, "0"],
  ] as const) {
    fireEvent.scroll(main, { target: { scrollTop: top } });
    expect(main.style.getPropertyValue("--raised")).toBe(value);
    fireEvent.scroll(notes, { target: { scrollTop: top ? 0 : 180 } });
    expect(main.style.getPropertyValue("--raised")).toBe(value);
  }
});

function pinch(grid: HTMLElement, from: number, to: number) {
  const touches = (x: number) => [
    { clientX: 0, clientY: 0 },
    { clientX: x, clientY: 0 },
  ];
  fireEvent.touchStart(grid, { touches: touches(from) });
  fireEvent.touchMove(grid, { touches: touches(to) });
  fireEvent.touchEnd(grid, { touches: [] });
}

it("主书架标题完全离屏后逐渐着色，跟随一段再收起，标题尺寸改变时按实际位置重新计算", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) =>
      path.endsWith("/me") ? json(server) : json({ items: [card], total: 1 }),
    ),
  );
  let measure: (() => void) | undefined;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private callback: () => void) {}
      observe(node: HTMLElement) {
        if (node.matches(".shelfSurface > h1")) measure = this.callback;
      }
      unobserve() {}
      disconnect() {}
    },
  );
  render(<App />);
  const main = (await screen.findByText(card.title)).closest("main")!;
  const heading = main.querySelector<HTMLElement>(".shelfSurface > h1")!;
  let height = 82;
  vi.spyOn(main, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 24, 400, 600),
  );
  vi.spyOn(heading, "getBoundingClientRect").mockImplementation(
    () => new DOMRect(0, 24 + 8 - main.scrollTop, 400, height),
  );
  measure!();
  function check(top: number, raised: number, hidden: number) {
    fireEvent.scroll(main, { target: { scrollTop: top } });
    expect(Number(main.style.getPropertyValue("--shelf-raised"))).toBeCloseTo(
      raised,
    );
    expect(Number(main.style.getPropertyValue("--bar-hide"))).toBeCloseTo(
      hidden,
    );
  }
  check(89, 0, 0);
  check(90, 0, 0);
  check(114, 0.5, 0);
  check(138, 1, 0);
  const shell = main.closest<HTMLElement>(".shell")!;
  check(150, 1, 0);
  expect(Number(shell.style.getPropertyValue("--bar-hide"))).toBe(0.25);
  check(186, 1, 0);
  expect(Number(shell.style.getPropertyValue("--bar-hide"))).toBe(1);
  // 渐变之后完整跟随 192px，再用 144px 收起。半程松手优先展开。
  check(330, 1, 0);
  check(366, 1, 0.25);
  check(402, 1, 0.5);
  fireEvent(main, new Event("scrollend"));
  check(402, 1, 0);
  check(510, 1, 0.75);
  fireEvent(main, new Event("scrollend"));
  check(510, 1, 1);
  check(504, 1, 0.875);
  fireEvent(main, new Event("scrollend"));
  check(504, 1, 0);
  check(648, 1, 1);
  check(624, 1, 0.5);
  check(600, 1, 0);
  check(114, 0.5, 0);
  height = 118;
  measure!();
  expect(Number(main.style.getPropertyValue("--shelf-raised"))).toBe(0);
  check(150, 0.5, 0);
  check(0, 0, 0);
  check(186, 1, 0);
  check(366, 1, 0);
  check(402, 1, 0.25);
});

it("外屏下滑收栏、上滑复现、双击回顶，详情不等网络且返回保留原书架", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 820);
  let detailSignal: AbortSignal | null | undefined;
  const list = vi.fn(() =>
    json({
      total: 1,
      items: [{ ...card, progress: { page: 2, pageCount: 10, updatedAt: 1 } }],
    }),
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init: RequestInit) => {
      if (path.endsWith("/me")) return json(server);
      if (path.endsWith("/works/2?ratingVersion=2")) {
        detailSignal = init.signal;
        return new Promise<Response>(() => {});
      }
      return list();
    }),
  );
  const { container } = render(<App />);
  const title = await screen.findByText(card.title);
  const main = title.closest("main")!;
  fireEvent.scroll(main, { target: { scrollTop: 15 } });
  expect(main.dataset.collapsed).toBeUndefined();
  fireEvent.scroll(main, { target: { scrollTop: 65 } });
  expect(main.dataset.collapsed).toBeUndefined();
  fireEvent.scroll(main, { target: { scrollTop: 165 } });
  expect(main.dataset.collapsed).toBeUndefined();
  fireEvent.scroll(main, { target: { scrollTop: 440 } });
  expect(main.dataset.collapsed).toBe("true");
  fireEvent.scroll(main, { target: { scrollTop: 26 } });
  expect(main.dataset.collapsed).toBeUndefined();
  main.scrollTo = vi.fn();
  fireEvent.doubleClick(screen.getByLabelText("书架"));
  expect(main.scrollTo).toHaveBeenCalledWith({ top: 0, behavior: "smooth" });
  fireEvent.click(title);
  expect(main.hidden).toBe(false);
  vi.useFakeTimers();
  act(() => vi.advanceTimersByTime(180));
  fireEvent.click(title);
  vi.useRealTimers();
  expect(main.hidden).toBe(true);
  expect(screen.getByText("继续 · 第 3 页")).toBeTruthy();
  expect(screen.getByText("阅读进度 · 30%")).toBeTruthy();
  expect(screen.getByText("样例")).toBeTruthy();
  expect(container.querySelector(".poster")).toBeTruthy();
  expect(screen.queryByText("载入中…")).toBeNull();
  fireEvent.click(screen.getByLabelText("返回书架"));
  expect(main.hidden).toBe(false);
  expect(main.scrollTop).toBe(26);
  expect(screen.getByText(card.title)).toBe(title);
  expect(detailSignal?.aborted).toBe(true);
  expect(list).toHaveBeenCalledOnce();
});

it("详情补全失败保留已有封面、进度和阅读入口，重试成功后补全笔记", async () => {
  const { api, Wrapper } = fixture();
  vi.mocked(api.getWorkDetail)
    .mockRejectedValueOnce(new Error("网络中断"))
    .mockResolvedValueOnce({ ...work, notes: "合成笔记" });
  render(
    <Wrapper>
      <WorkDetailView
        id={card.workId}
        card={{ ...card, progress: { page: 2, pageCount: 10, updatedAt: 1 } }}
        back={vi.fn()}
        tag={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("网络中断");
  expect(screen.getByAltText("封面")).toBeTruthy();
  expect(screen.getByText("继续 · 第 3 页")).toBeTruthy();
  expect(screen.getByText("阅读进度 · 30%")).toBeTruthy();
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText("合成笔记");
  expect(screen.queryByText("网络中断")).toBeNull();
});

it("下载只允许规范化后的官方发布地址，旧原生桥返回失败", () => {
  const native = bridge();
  const release = "https://github.com/Theo-lzwk/benzi-manager/releases/";
  expect(openRelease(release + "tag/v2")).toBe(false);
  const openReleaseUrl = vi.fn();
  Object.assign(native, { app: { openReleaseUrl } });
  expect(openRelease(release + "../issues")).toBe(false);
  expect(openRelease("https://example.com/releases/v2")).toBe(false);
  expect(openRelease(release + "tag/v2")).toBe(true);
  expect(openReleaseUrl).toHaveBeenCalledExactlyOnceWith(release + "tag/v2");
});

it("书架双指阈值、内外屏限幅与独立列数记忆，列表未评分为空心", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listWorks").mockResolvedValue({
    items: [{ ...card, rating: null }],
    total: 1,
  });
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 840);
  const mount = () =>
    render(
      <Wrapper>
        <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
      </Wrapper>,
    );
  const first = mount();
  await screen.findByText(card.title);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const full = screen.getByText("完整标题").closest("button")!;
  expect(full.closest(".actions")).toBeTruthy();
  expect(full.querySelector('[data-icon="fitWidth"]')).toBeTruthy();
  fireEvent.click(full);
  const grid = () => document.querySelector<HTMLElement>(".wall")!;
  const count = (n: number) =>
    expect(grid().style.gridTemplateColumns).toContain("repeat(" + n);
  pinch(grid(), 130, 118);
  count(2);
  pinch(grid(), 160, 100);
  count(3);
  pinch(grid(), 160, 100);
  pinch(grid(), 160, 100);
  count(4);
  pinch(grid(), 100, 160);
  count(3);
  first.unmount();
  mount();
  await screen.findByText(card.title);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  expect(
    screen
      .getByText("完整标题")
      .closest("button")
      ?.getAttribute("aria-pressed"),
  ).toBe("false");
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  count(3);
  vi.stubGlobal("innerWidth", 800);
  fireEvent.resize(window);
  count(4);
  for (let i = 0; i < 5; i++) pinch(grid(), 160, 100);
  count(7);
  for (let i = 0; i < 5; i++) pinch(grid(), 100, 160);
  count(3);
  fireEvent.click(screen.getByLabelText("列表"));
  expect(document.querySelectorAll(".rows .heart path")).toHaveLength(1);
  expect(screen.queryByText(/未评分|未读/)).toBeNull();
});

it("阅读历史按本地日历分组并按作品去重", async () => {
  const { Wrapper, api } = fixture();
  const day = new Date();
  day.setHours(12, 0, 0, 0);
  const entries = [0, 0, 1, 5].map((n) => {
    const date = new Date(day);
    date.setDate(day.getDate() - n);
    return {
      workId: n + 1,
      editionId: 1,
      title: "合成" + n,
      available: true,
      coverRev: null,
      endPage: 1,
      pageCount: 5,
      endedAt: date.getTime(),
    };
  });
  vi.spyOn(api, "listHistory").mockResolvedValue({ entries, next: null });
  const { container } = render(
    <Wrapper>
      <HistoryView />
    </Wrapper>,
  );
  await screen.findByText("今天");
  expect(
    Array.from(container.querySelectorAll("h2"), (el) => el.textContent),
  ).toEqual([
    "今天",
    "昨天",
    new Date(entries[3].endedAt).toLocaleDateString(),
  ]);
  expect(container.querySelectorAll(".history")).toHaveLength(3);
});

it("日间阅读菜单使用主题玻璃、紧凑设置和独立滚动区，多选圆标固定尺寸", async () => {
  const { Wrapper } = fixture();
  const { container } = render(
    <Wrapper initial={{ theme: "light" }}>
      <div className="mobile" data-theme="light">
        <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
      </div>
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(container);
  fireEvent.click(screen.getByLabelText("设置"));
  expect(
    container.querySelector(
      '[data-theme="light"] .readerSettingsModal .setting',
    ),
  ).toBeTruthy();
  const { readFileSync } = await vi.importActual<{
    readFileSync: (path: string, encoding: "utf8") => string;
  }>("node:fs");
  const css = readFileSync("src/mobile/mobile.css", "utf8");
  const rules = css.replace(/\s/g, "");
  const pressed = rules.match(/button\.primary:active:enabled\{([^}]+)/)?.[1];
  expect(pressed).toContain("opacity:1;");
  expect(pressed).toContain("background:var(--accent-active);");
  expect(pressed).toContain("border-color:var(--accent-active);");
  expect(rules).toMatch(/data-theme="light"[^}]+--glass:rgb\(255255255/);
  expect(rules).toMatch(
    /\.readerheader,\.readerfooter\{[^}]*background:var\(--glass\)/,
  );
  expect(rules).toContain("max-height:min(82dvh,660px)");
  expect(
    rules.match(/\.reader\.readerQuickBar\.icon\{([^}]+)/)?.[1],
  ).not.toContain("box-shadow:none");
  expect(rules).toMatch(
    /\.reader\.options\.setting\{display:flex;[^}]+padding:5px0/,
  );
  expect(container.querySelector(".readerSettingsModal small")).toBeNull();
  expect(rules).toMatch(
    /\.tick\{[^}]+z-index:4;width:24px;height:24px;aspect-ratio:1\/1;border-radius:50%;padding:0/,
  );
  expect(rules).toMatch(/\.batch\{position:fixed;bottom:/);
});

it("稳定原生标识优先，桥接异常回退已保存的浏览器标识", () => {
  localStorage.setItem("benzi.mobile.deviceId", "web-test");
  const app = { deviceId: vi.fn(() => "stable-test") };
  vi.stubGlobal("BenziNative", { ...bridge(), app });
  expect(deviceIdentity().deviceId).toBe("stable-test");
  app.deviceId.mockImplementation(() => {
    throw new Error("未就绪");
  });
  expect(deviceIdentity().deviceId).toBe("web-test");
});

it("管理员回读 Tag 真正编号，刷新失败仅重读，移除出错保留原项且可重试", async () => {
  const suggestion = { id: 8, namespace: "theme", name: "待选甲" };
  let accepted = false;
  let retryRead = true;
  let deletes = 0;
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me"))
      return json({
        ...server,
        role: "admin",
        capabilities: ["integerRatings", "tagRemoval"],
      });
    if (path.endsWith("/8/accept")) {
      accepted = true;
      return new Response(null, { status: 204 });
    }
    if (path.endsWith("/works/2?ratingVersion=2")) {
      if (accepted && retryRead) {
        retryRead = false;
        return rawJson({}, 500);
      }
      return json({
        ...work,
        tags: accepted ? [{ ...suggestion, id: 91 }] : [],
        suggestions: accepted ? [] : [suggestion],
      });
    }
    if (path.endsWith("/tags/91")) {
      deletes++;
      return deletes === 1
        ? rawJson({}, 500)
        : new Response(null, { status: 204 });
    }
    return json({ items: [card], total: 1 });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  fireEvent.click(await screen.findByText(card.title));
  fireEvent.click(await screen.findByLabelText("采纳 待选甲"));
  fireEvent.click(await screen.findByText("重新加载 Tag"));
  const remove = await screen.findByLabelText("移除 Tag 待选甲");
  expect(
    fetcher.mock.calls.filter(([p]) => p.endsWith("/8/accept")),
  ).toHaveLength(1);
  fireEvent.click(remove);
  await screen.findByText("Tag 更新失败，请重试");
  expect(screen.getByRole("button", { name: "待选甲" })).toBeTruthy();
  fireEvent.click(remove);
  await waitFor(() => expect(screen.queryByText("待选甲")).toBeNull());
  expect(deletes).toBe(2);
  expect(fetcher).toHaveBeenCalledWith(
    "/api/v1/works/2/tags/91",
    expect.objectContaining({ method: "DELETE" }),
  );
});

it("全局净化贯穿详情、作者页与书架，建议标签按管理员操作即时更新", async () => {
  const title = "[合成] 星海 (示例)";
  const tags = [{ id: 23, name: "作者甲", namespace: "author" }];
  let suggestions = [
    { id: 8, name: "合成甲", namespace: "ip" },
    { id: 9, name: "合成乙", namespace: "ip" },
  ];
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me")) return json({ ...server, role: "admin" });
    if (path.endsWith("/8/accept")) {
      tags.push(suggestions[0]);
      suggestions = suggestions.filter((t) => t.id !== 8);
      return new Response(null, { status: 204 });
    }
    if (path.endsWith("/9/ignore")) {
      suggestions = suggestions.filter((t) => t.id !== 9);
      return new Response(null, { status: 204 });
    }
    if (path.endsWith("/works/2?ratingVersion=2"))
      return json({
        ...work,
        title,
        editions: [{ ...work.editions[0], adPages: [] }],
        tags,
        suggestions,
      });
    return json({ items: [{ ...card, title }], total: 1 });
  });
  vi.stubGlobal("fetch", fetcher);
  const { container } = render(<App />);
  fireEvent.click(await screen.findByText("星海"));
  await screen.findByLabelText("采纳 合成甲");
  expect(screen.queryByLabelText("移除 Tag 作者甲")).toBeNull();
  expect(container.querySelector(".coverBlur img")?.getAttribute("src")).toBe(
    screen.getByAltText("封面").getAttribute("src"),
  );
  fireEvent.click(screen.getByLabelText("采纳 合成甲"));
  await waitFor(() =>
    expect(screen.getByText("合成甲").closest(".tagFlow")).toBeTruthy(),
  );
  fireEvent.click(screen.getByLabelText("忽略 合成乙"));
  await waitFor(() => expect(screen.queryByText("合成乙")).toBeNull());
  for (const [path, method] of [
    ["8/accept", "POST"],
    ["9/ignore", "DELETE"],
  ])
    expect(fetcher).toHaveBeenCalledWith(
      "/api/v1/works/2/tags/" + path,
      expect.objectContaining({ method }),
    );
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  expect(screen.getByText("删除作品")).toBeTruthy();
  fireEvent.click(screen.getByText("完整标题"));
  expect(container.querySelector(".workTitle")?.textContent).toBe(title);
  fireEvent.click(container.querySelector(".creditLink")!);
  await waitFor(() =>
    expect(container.querySelector(".authorPage .card")?.textContent).toContain(
      title,
    ),
  );
  expect(
    fetcher.mock.calls.some(([path]) => path.includes("includeTags=23")),
  ).toBe(true);
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  await screen.findByText("合成甲");
  expect(screen.getByText("合成甲").closest(".tagFlow")).toBeTruthy();
  expect(screen.queryByLabelText("采纳 合成甲")).toBeNull();
  expect(screen.queryByText("合成乙")).toBeNull();
  fireEvent.click(screen.getByLabelText("返回书架"));
  expect(screen.getByText(title)).toBeTruthy();
});

it("历史按会话删除并兼容旧 id，保留失败记录", async () => {
  localStorage.setItem("mobile.clean", "true");
  vi.stubGlobal("innerWidth", 850);
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me")) return json({ ...server, role: "admin" });
    if (path.endsWith("/history/7")) return new Response(null, { status: 204 });
    if (path.endsWith("/history/8"))
      return json({ error: { message: "失败" } }, 403);
    if (path.includes("/history"))
      return json({
        entries: [
          {
            ...card,
            id: 6,
            sessionId: 7,
            title: "[样本] 星海",
            endedAt: 61000,
            startedAt: 1000,
            endPage: 2,
          },
          {
            ...card,
            id: 8,
            workId: 4,
            title: "另一部",
            endedAt: 1000,
            endPage: 1,
          },
        ],
        next: null,
      });
    return json({ items: [card], total: 1 });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("历史"));
  await screen.findByText("星海");
  expect(screen.getByText(/1分0秒/)).toBeTruthy();
  fireEvent.click(screen.getAllByLabelText("删除历史")[0]);
  await waitFor(() => expect(screen.queryByText("星海")).toBeNull());
  fireEvent.click(screen.getByLabelText("删除历史"));
  await screen.findByText("删除历史失败，请重试");
  expect(screen.getByText("另一部")).toBeTruthy();
  for (const id of [7, 8])
    expect(fetcher).toHaveBeenCalledWith(
      "/api/v1/library/history/" + id,
      expect.objectContaining({ method: "DELETE" }),
    );
});

it("外屏收藏拼贴与书签缩放，系统返回书架，工具锁和滑动拦截生效", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 820);
  const previewCovers = [1, 2, 3, 4].map((editionId) => ({
    editionId,
    coverRev: null,
  }));
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json({ ...server, role: "reader" });
      if (path.includes("/collections"))
        return json({ items: [{ id: 1, name: "合成合集", previewCovers }] });
      if (path.includes("/series"))
        return json({
          items: [
            { seriesId: 2, workCount: 4, name: "系列拼贴", previewCovers },
          ],
        });
      return json({ items: [{ ...card, id: 5, pageIndex: 2 }], total: 1 });
    }),
  );
  const { container } = render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("收藏"));
  await screen.findByText("合成合集");
  expect(container.querySelectorAll(".collage img")).toHaveLength(4);
  fireEvent.click(screen.getByText("系列"));
  await screen.findByText("系列拼贴");
  expect(container.querySelectorAll(".collage img")).toHaveLength(4);
  fireEvent.click(screen.getByText("书签"));
  await screen.findByText(/第 3 页/);
  const wall = container.querySelector<HTMLElement>(
    "main:not([hidden]) .wall",
  )!;
  pinch(wall, 160, 100);
  expect(wall.style.gridTemplateColumns).toContain("repeat(3");
  fireEvent.click(screen.getByText(/第 3 页/));
  expect(screen.getByText("书签")).toBeTruthy();
  expect(wall.closest("[inert]")).toBeNull();
  expect(container.querySelector(".viewer")).toBeNull();
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  const title = await screen.findByText(card.title);
  const main = title.closest("main")!;
  vi.useFakeTimers();
  act(() => vi.advanceTimersByTime(410));
  fireEvent.scroll(main, { target: { scrollTop: 54 } });
  expect(main.dataset.collapsed).toBeUndefined();
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("完整标题"));
  fireEvent.scroll(main, { target: { scrollTop: 150 } });
  expect(main.dataset.collapsed).toBeUndefined();
  act(() => vi.advanceTimersByTime(410));
  fireEvent.scroll(main, { target: { scrollTop: 199 } });
  expect(main.dataset.collapsed).toBeUndefined();
  fireEvent.scroll(main, { target: { scrollTop: 480 } });
  expect(main.dataset.collapsed).toBe("true");
  act(() => vi.advanceTimersByTime(170));
  fireEvent.touchStart(title, { touches: [{ clientX: 5, clientY: 60 }] });
  fireEvent.touchMove(title, { touches: [{ clientX: 5, clientY: 40 }] });
  fireEvent.touchEnd(title, { touches: [] });
  fireEvent.click(title);
  expect(main.hidden).toBe(false);
});

it.each(["admin", "reader"])(
  "详情菜单按 %s 分权，管理员确认后才移入回收站",
  async (role) => {
    let deleted = false;
    const fetcher = vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json({ ...server, role });
      if (path.endsWith("/works/2?ratingVersion=2"))
        return json({
          ...work,
          editions: [{ ...work.editions[0], adPages: [] }],
          suggestions: [
            { id: 33, namespace: "ip", name: "建议", source: "local" },
          ],
        });
      if (path.endsWith("/works/trash")) {
        deleted = true;
        return json({ trashed: 1, failed: 0 });
      }
      if (path.endsWith("/works/series"))
        return json({ seriesId: 4, name: "合成系列", assigned: 1 });
      if (path.includes("/library/series")) return json({ items: [] });
      return json({ items: deleted ? [] : [card], total: deleted ? 0 : 1 });
    });
    vi.stubGlobal("fetch", fetcher);
    render(<App />);
    fireEvent.click(await screen.findByText(card.title));
    expect((await screen.findByText("建议")).title).toBe("待选 · 本地元数据");
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.getByText("完整标题")).toBeTruthy();
    if (role === "reader") {
      expect(screen.queryByLabelText("采纳 建议")).toBeNull();
      expect(screen.queryByText("删除作品")).toBeNull();
      expect(screen.queryByText("归入系列")).toBeNull();
      return;
    }
    fireEvent.click(screen.getByText("归入系列"));
    await screen.findByLabelText("已有系列");
    fireEvent.change(screen.getByLabelText("系列名"), {
      target: { value: "合成系列" },
    });
    fireEvent.click(screen.getByText("确认归入系列"));
    await screen.findByText("打开系列");
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.getByText("切换系列")).toBeTruthy();
    fireEvent.click(screen.getByText("删除作品"));
    expect(deleted).toBe(false);
    fireEvent.click(screen.getByText("确认移入回收站"));
    await waitFor(() => expect(screen.queryByText("打开系列")).toBeNull());
    expect(fetcher).toHaveBeenCalledWith(
      "/api/v1/works/trash",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({ workIds: [2] }),
      }),
    );
  },
);

it("删除响应晚于返回书架时，重挂后的列表继续记录滚动位置", async () => {
  let finish!: (response: Response) => void;
  const pending = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const trash = vi.fn(() => pending);
  const remaining = { ...card, workId: 5, title: "保留作品" };
  vi.stubGlobal("fetch", async (path: string) => {
    if (path.endsWith("/me")) return json({ ...principal, role: "admin" });
    if (path.endsWith("/works/2?ratingVersion=2"))
      return json({
        ...work,
        editions: [{ ...work.editions[0], adPages: [] }],
      });
    if (path.endsWith("/works/trash")) return trash();
    return json({
      total: 1,
      items: trash.mock.calls.length ? [remaining] : [card],
    });
  });
  render(<App />);
  fireEvent.click(await screen.findByText(card.title));
  await screen.findByText("添加你的想法");
  fireEvent.click(screen.getByLabelText("更多"));
  fireEvent.click(screen.getByText("删除作品"));
  fireEvent.click(screen.getByText("确认移入回收站"));
  await waitFor(() => expect(trash).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByLabelText("书架"));
  await act(async () => {
    finish(json({ trashed: 1, failed: 0 }));
  });
  const main = (await screen.findByText(remaining.title)).closest("main")!;
  fireEvent.scroll(main, { target: { scrollTop: 420 } });
  fireEvent.click(screen.getByLabelText("我的"));
  fireEvent.click(screen.getByLabelText("书架"));
  expect(main.scrollTop).toBe(420);
});

it.each([404, 410])("详情返回 %i 后清除书架中的失效作品", async (status) => {
  const list = vi
    .fn()
    .mockImplementationOnce(() => json({ total: 1, items: [card] }))
    .mockImplementation(() => json({ total: 0, items: [] }));
  vi.stubGlobal("fetch", async (path: string) => {
    if (path.endsWith("/me")) return json(principal);
    if (path.includes("/library/works")) return list();
    return json({}, status);
  });
  render(<App />);
  fireEvent.click(await screen.findByText(card.title));
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  await screen.findByText("暂无作品");
  expect(screen.queryByText(card.title)).toBeNull();
});

it("详情回收站请求断线后退出确认并重新查询书架", async () => {
  let reads = 0;
  const trash = vi.fn();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json({ ...server, role: "admin" });
      if (path.endsWith("/works/2?ratingVersion=2"))
        return json({
          ...work,
          editions: [{ ...work.editions[0], adPages: [] }],
        });
      if (path.endsWith("/works/trash")) {
        trash();
        throw new TypeError("连接中断");
      }
      if (path.includes("/library/works")) reads++;
      return json({ total: 1, items: [card] });
    }),
  );
  render(<App />);
  fireEvent.click(await screen.findByText(card.title));
  await screen.findByText("添加你的想法");
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByText("删除作品"));
  fireEvent.click(screen.getByText("确认移入回收站"));
  await screen.findByText(/回收站操作结果未知/);
  await screen.findByText(card.title);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByText("添加你的想法")).toBeNull();
  expect(trash).toHaveBeenCalledOnce();
  expect(reads).toBe(2);
});

it.each(["收藏", "历史", "作者"])("%s 滚动收栏与工具按下锁定", (page) => {
  vi.useFakeTimers();
  const { container } = render(
    <MediaPlayerProvider>
      <MobileShell
        tab={page === "收藏" ? 1 : 2}
        detail={page === "作者"}
        select={vi.fn()}
      >
        <section className={page === "作者" ? "authorPage" : undefined}>
          <div className="pageBar">
            <button>工具</button>
          </div>
        </section>
      </MobileShell>
    </MediaPlayerProvider>,
  );
  const main = container.querySelector("main")!;
  fireEvent.scroll(main, { target: { scrollTop: 60 } });
  expect(main.dataset.collapsed).toBe("true");
  fireEvent.scroll(main, { target: { scrollTop: 59 } });
  expect(main.dataset.collapsed).toBeUndefined();
  fireEvent.pointerDown(screen.getByText("工具"));
  fireEvent.scroll(main, { target: { scrollTop: 130 } });
  expect(main.dataset.collapsed).toBeUndefined();
  act(() => vi.advanceTimersByTime(410));
  fireEvent.scroll(main, { target: { scrollTop: 180 } });
  expect(main.dataset.collapsed).toBe("true");
});

it("漫画阅读器标题沿用全局净化设置", async () => {
  localStorage.setItem("mobile.clean", "true");
  const { Wrapper, api } = fixture();
  vi.mocked(api.comicPages).mockResolvedValue({
    ...comic,
    title: "[合成] 星海",
  });
  const { container } = render(
    <Wrapper>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(container);
  expect(screen.getByText("星海")).toBeTruthy();
  expect(screen.queryByText("[合成] 星海")).toBeNull();
});

it("扫码重连同源免输 PIN、60s 前台保活心跳、单页书签分组与列数切换、阅读器快捷评分", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 840);
  const pairCalls: string[] = [];
  let meCalls = 0;
  let authed = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      if (path.endsWith("/me")) {
        meCalls++;
        return authed ? json({ ...server, role: "admin" }) : json({}, 401);
      }
      if (path.endsWith("/pair")) {
        pairCalls.push(String(init?.body ?? ""));
        authed = true;
        return json({ ...server, role: "admin", token: "tok" });
      }
      if (path.endsWith("/health")) return json(server);
      return json({ items: [card], total: 1 });
    }),
  );
  const { unmount } = render(<App />);
  await screen.findByText("登录");
  act(() => {
    window.dispatchEvent(
      new CustomEvent("benzi:qrResult", { detail: { raw: "not-a-url" } }),
    );
  });
  await screen.findByText("二维码不是有效的配对链接");
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await act(async () => {
    window.dispatchEvent(
      new CustomEvent("benzi:qrResult", {
        detail: { raw: location.origin + "/mobile/?pair=tok123&name=MyPC" },
      }),
    );
  });
  await screen.findByText("共 1 本");
  expect(pairCalls[0]).toContain("tok123");
  const beforeMe = meCalls;
  await act(async () => {
    vi.advanceTimersByTime(60_000);
  });
  expect(meCalls).toBeGreaterThanOrEqual(beforeMe + 1);
  vi.useRealTimers();
  unmount();

  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listFavorites").mockResolvedValue({
    total: 3,
    items: [
      {
        ...card,
        id: 1,
        workId: 10,
        title: "作品甲",
        pageIndex: 0,
        pageName: "0",
        createdAt: 1,
      },
      {
        ...card,
        id: 2,
        workId: 10,
        title: "作品甲",
        pageIndex: 3,
        pageName: "3",
        createdAt: 2,
      },
      {
        ...card,
        id: 3,
        workId: 11,
        title: "作品乙",
        pageIndex: 1,
        pageName: "1",
        createdAt: 3,
      },
    ],
  });
  const favView = render(
    <Wrapper>
      <FavoritesView />
    </Wrapper>,
  );
  await screen.findByText("作品甲");
  expect(screen.getByText("作品乙")).toBeTruthy();
  expect(screen.getByText("3 个书签")).toBeTruthy();
  expect(screen.getByText("本页 2 页")).toBeTruthy();
  const toggleBtn = screen.getByLabelText("切换列数（当前 2 列）");
  fireEvent.click(toggleBtn);
  expect(screen.getByLabelText("切换列数（当前 3 列）")).toBeTruthy();
  favView.unmount();

  const rate = vi
    .spyOn(api, "setWorkRating")
    .mockResolvedValue({ workId: 2, rating: 10 });
  const readerView = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(readerView.container);
  fireEvent.click(screen.getByLabelText("作品评分"));
  fireEvent.click(screen.getByLabelText("5 颗心"));
  await waitFor(() => expect(rate).toHaveBeenCalledWith(2, 10));
});

it("作品无可用版本时仍显示入库时间", async () => {
  const { Wrapper, api } = fixture();
  const addedAt = 1000;
  vi.mocked(api.getWorkDetail).mockResolvedValue({
    ...work,
    editions: [],
    addedAt,
  });
  render(
    <Wrapper>
      <WorkDetailView id={2} back={vi.fn()} tag={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("入库时间");
  expect(screen.getByText(new Date(addedAt).toLocaleString())).toBeTruthy();
});

it("标签只翻译已知语义，中文名参与搜索，作者及未知名称原样保留", () => {
  const t = { namespace: "language", name: "english" };
  expect(tagLabel(t)).toBe("英语");
  expect(tagLabel({ ...t, nameZh: "英文" })).toBe("英文");
  expect(tagLabel({ ...t, namespace: "author", nameZh: "英文" })).toBe(
    "english",
  );
  expect(tagLabel({ ...t, name: "Synthetic" })).toBe("Synthetic");
  expect(groupTags([t], "英语")).toEqual([["语言", [t]]]);
  expect(groupTags([{ namespace: "parody", name: "Synthetic" }])[0][0]).toBe(
    "原作",
  );
  expect(mediaName("novel")).toBe("小说");
  expect(mediaName("future")).toBe("future");
});

it("书架和系列旧值按内外屏回退，各视图切换时独立记忆", () => {
  vi.stubGlobal("innerWidth", 360);
  vi.stubGlobal("innerHeight", 800);
  localStorage.setItem("mobile.columns.shelf.outer", "3");
  localStorage.setItem("mobile.columns.series.outer", "4");
  const { result, rerender } = renderHook(
    (view: Parameters<typeof useColumns>[0]) => useColumns(view),
    { initialProps: "shelf" as Parameters<typeof useColumns>[0] },
  );
  expect(result.current.columns).toBe(3);
  act(() => result.current.cycleColumns());
  for (const view of ["author", "favorites", "collectionBooks"] as const) {
    rerender(view);
    expect(result.current.columns).toBe(3);
  }
  rerender("series");
  expect(result.current.columns).toBe(4);
  act(() => result.current.cycleColumns());
  rerender("volumes");
  expect(result.current.columns).toBe(4);
  rerender("collections");
  expect(result.current.columns).toBe(4);
  rerender("series");
  expect(result.current.columns).toBe(2);
  rerender("shelf");
  expect(result.current.columns).toBe(4);
});

it("阅读工具接管待处理轻触，评分重置固定，日夜同时改变全局主题与画布", async () => {
  const { Wrapper, api } = fixture();
  const save = vi
    .spyOn(api, "setWorkRating")
    .mockImplementation(async (workId, rating) => ({ workId, rating }));
  function Theme() {
    return <span>{useContext(Context)?.settings.theme}</span>;
  }
  const { container } = render(
    <Wrapper initial={{ theme: "light", layoutMode: "single" }}>
      <Theme />
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(container);
  const canvas = container.querySelector(".canvas")!;
  const tap = { pointerId: 1, clientX: 10, clientY: 20 };
  fireEvent.pointerDown(canvas, tap);
  fireEvent.pointerUp(canvas, tap);
  const rate = screen.getByLabelText("作品评分");
  fireEvent.pointerDown(rate, tap);
  fireEvent.pointerUp(rate, tap);
  fireEvent.click(rate);
  const reset = screen.getByLabelText("重置评分") as HTMLButtonElement;
  expect(reset.disabled).toBe(true);
  await act(async () => fireEvent.click(screen.getByLabelText("4 颗心")));
  expect(reset.disabled).toBe(false);
  await act(async () => fireEvent.click(reset));
  expect(save).toHaveBeenLastCalledWith(2, null);
  expect(reset.disabled).toBe(true);
  fireEvent.click(screen.getByLabelText("关闭菜单"));
  const slider = screen.getByLabelText("页码");
  fireEvent.pointerDown(slider, { pointerId: 2 });
  fireEvent.pointerDown(canvas, tap);
  fireEvent.pointerUp(canvas, { ...tap, clientX: 180 });
  fireEvent.pointerUp(slider, { pointerId: 2 });
  fireEvent.click(screen.getByLabelText("切换黑底背景"));
  expect(screen.getByText("dark")).toBeTruthy();
  expect(
    container.querySelector(".reader")?.getAttribute("data-background"),
  ).toBe("black");
  await act(async () => new Promise((resolve) => setTimeout(resolve, 90)));
  expect(screen.getByAltText("第 1 页")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("切换白底背景"));
  expect(screen.getByText("light")).toBeTruthy();
});

it("阅读控件触摸被系统中断后，画布可恢复翻页", async () => {
  const { Wrapper } = fixture();
  const { container } = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(container);
  vi.useFakeTimers();
  fireEvent.pointerDown(screen.getByLabelText("页码"), { pointerId: 2 });
  fireEvent.blur(window);
  const canvas = container.querySelector(".canvas")!;
  const tap = { pointerId: 1, clientX: 10, clientY: 20 };
  fireEvent.pointerDown(canvas, tap);
  fireEvent.pointerUp(canvas, tap);
  await act(async () => {
    vi.advanceTimersByTime(250);
  });
  expect(screen.getByAltText("第 2 页")).toBeTruthy();
});

it("系列按需加载 100 本，使用两页卷号且不读详情", async () => {
  const { Wrapper, api } = fixture();
  const books = Array.from({ length: 100 }, (_, i) => ({
    ...card,
    workId: i + 1,
    title: "合成作品" + (i + 1),
    ordinal: i === 99 ? null : i + 1,
  }));
  const list = vi
    .spyOn(api, "listWorks")
    .mockImplementation(async ({ offset = 0, limit = 0 } = {}) => ({
      items: books.slice(offset, offset + limit),
      total: 100,
      seriesOrdinals: true,
    }));
  const { container } = render(
    <Wrapper>
      <CollectionsView
        selected={{ seriesId: 7, name: "测试系列", workCount: 100 }}
        segment={1}
        select={vi.fn()}
        change={vi.fn()}
        choose={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("第 60 卷");
  expect(list).toHaveBeenCalledTimes(1);
  expect(container.querySelectorAll(".card")).toHaveLength(60);
  fireEvent.click(screen.getByText("加载更多"));
  await screen.findByText("合成作品100");
  expect(container.querySelectorAll(".card")).toHaveLength(100);
  expect(screen.queryByText("加载更多")).toBeNull();
  expect(list.mock.calls.map(([p]) => p)).toEqual(
    [0, 60].map((offset) => ({ seriesId: 7, offset, limit: 60 })),
  );
  expect(api.getWorkDetail).not.toHaveBeenCalled();
});

it("切换系列取消未完成的续页，新系列可重试并显示空页", async () => {
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValueOnce({ items: [card], total: 2, seriesOrdinals: true })
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockRejectedValueOnce(new Error("列表失败"))
    .mockResolvedValueOnce({ items: [], total: 0, seriesOrdinals: true });
  const view = (seriesId: number) => (
    <Wrapper>
      <CollectionsView
        selected={{ seriesId, name: "测试", workCount: 2 }}
        segment={1}
        select={vi.fn()}
        change={vi.fn()}
        choose={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>
  );
  const { rerender } = render(view(1));
  fireEvent.click(await screen.findByText("加载更多"));
  expect(screen.getByText(card.title)).toBeTruthy();
  const signal = list.mock.calls[1][1];
  rerender(view(2));
  expect(signal?.aborted).toBe(true);
  fireEvent.click(await screen.findByText("重试"));
  await screen.findByText("暂无作品");
  expect(screen.queryByText(card.title)).toBeNull();
});

it("书签作品数独立翻页，大组按需续载并跳到原版本和零基页码", async () => {
  const { Wrapper, api, open } = fixture();
  const items = Array.from({ length: 80 }, (_, i) => ({
    ...card,
    id: i + 1,
    workId: 7,
    editionId: i + 10,
    pageIndex: i,
    pageName: String(i),
    createdAt: 1,
  }));
  const list = vi
    .spyOn(api, "listFavorites")
    .mockImplementation(async ({ workId, offset = 0, limit = 0 } = {}) => ({
      groupedByWork: true as const,
      workCount: 2,
      favoriteCount: 81,
      groups: [
        {
          workId: 7,
          count: 80,
          items: workId
            ? items.slice(offset, offset + limit)
            : items.slice(0, 4),
        },
        ...(workId
          ? []
          : [
              {
                workId: 8,
                count: 1,
                items: [{ ...items[0], workId: 8, title: "另一本" }],
              },
            ]),
      ],
    }));
  const { container } = render(
    <Wrapper>
      <FavoritesView />
    </Wrapper>,
  );
  await screen.findByText("2 部作品 · 81 个书签");
  expect(screen.getByText("80 页")).toBeTruthy();
  expect(screen.queryByText("下一页")).toBeNull();
  expect(list).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByText("加载更多"));
  await screen.findByText("第 64 页");
  fireEvent.click(screen.getByText("加载更多"));
  fireEvent.click(await screen.findByText("第 80 页"));
  expect(open).toHaveBeenCalledWith(
    expect.objectContaining({ workId: 7, editionId: 89, page: 79 }),
  );
  expect(container.querySelectorAll(".favGroup")).toHaveLength(2);
  expect(list.mock.calls.map(([p]) => p?.offset)).toEqual([0, 4, 64]);
  expect(screen.queryByText("加载更多")).toBeNull();
});

it("书签按作品实际翻页，组内重试后可取消，失效版本不可打开", async () => {
  const { Wrapper, api, open } = fixture();
  const groups = Array.from({ length: 21 }, (_, index) => {
    const workId = index + 1;
    return {
      workId,
      count: workId === 1 ? 5 : 1,
      items: [
        {
          ...card,
          id: workId,
          workId,
          title: `合成书签作品 ${workId}`,
          editionId: workId === 21 ? null : 3,
          available: workId !== 21,
          pageIndex: 0,
          pageName: "0",
          createdAt: 1,
        },
      ],
    };
  });
  let attempts = 0;
  const list = vi
    .spyOn(api, "listFavorites")
    .mockImplementation(async ({ workId, offset = 0, limit = 0 } = {}) => {
      if (workId) {
        if (attempts++ === 0) throw new Error("加载失败");
        return new Promise(() => {});
      }
      return {
        groupedByWork: true,
        workCount: 21,
        favoriteCount: 25,
        groups: groups.slice(offset, offset + limit),
      };
    });
  const { container } = render(
    <Wrapper>
      <FavoritesView />
    </Wrapper>,
  );
  await screen.findByText("21 部作品 · 25 个书签");
  expect(container.querySelectorAll(".favGroup")).toHaveLength(20);
  fireEvent.click(screen.getByText("加载更多"));
  const retry = await screen.findByText("重试");
  expect(screen.getByText("合成书签作品 1")).toBeTruthy();
  fireEvent.click(retry);
  await waitFor(() => expect(list).toHaveBeenCalledTimes(3));
  expect(list.mock.calls[1][0]).toEqual(list.mock.calls[2][0]);
  const pending = list.mock.calls[2][1];
  fireEvent.click(screen.getByText("下一页"));
  expect(pending?.aborted).toBe(true);
  await screen.findByText("合成书签作品 21");
  expect(screen.queryByText("合成书签作品 1")).toBeNull();
  expect(container.querySelectorAll(".favGroup")).toHaveLength(1);
  const unavailable = screen.getByText("不可用").closest("button");
  expect(unavailable?.disabled).toBe(true);
  fireEvent.click(unavailable!);
  expect(open).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("上一页"));
  await screen.findByText("合成书签作品 1");
  expect(screen.queryByText("合成书签作品 21")).toBeNull();
  expect(list.mock.calls.map(([params]) => params?.offset)).toEqual([
    0, 1, 1, 20, 0,
  ]);
});

const principal = {
  ...server,
  sessionId: 810,
  serverId: "synthetic",
  role: "reader" as const,
  userId: 7,
};
const key = scope(principal)!;
it("书架挂载键不随历史栈截短改变，批量删除只保留局部刷新页", () => {
  const nav = new Navigation();
  nav.start(key);
  const home = nav.liveShelves()[0];
  for (let i = 0; i < 39; i++) nav.push({ tab: 3 });
  nav.push({ tab: 0, filter: { collectionId: 1 } });
  const first = nav.liveShelves()[1];
  nav.push({ tab: 1 });
  expect(nav.liveShelves()).toEqual([home, first]);
  nav.push({ tab: 0, filter: { collectionId: 2 } });
  const current = nav.liveShelves()[1];
  expect(current[1]).not.toBe(first[1]);
  expect(nav.liveShelves()).toEqual([home, current]);
  nav.invalidateShelves(current[0]);
  expect(nav.liveShelves()).toEqual([current]);
  nav.home();
  expect(nav.liveShelves()[0][1]).not.toBe(home[1]);
  nav.push({ tab: 3 });
  nav.start(key);
  expect(nav.liveShelves()).toEqual([]);
});

it("跨标签返回复用第二页和滚动位置，隐藏时不翻页也不拦截返回", async () => {
  const more: (() => void)[] = [];
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
        more.push(() => cb([{ isIntersecting: true }]));
      }
      observe() {}
      disconnect() {}
    },
  );
  const nav = new Navigation();
  nav.start(key);
  nav.update({ query: "sample", filters: { sort: "title" } });
  const offsets: number[] = [];
  vi.stubGlobal("fetch", async (path: string) => {
    if (path.endsWith("/me")) return json(principal);
    const params = new URL(path, location.origin).searchParams;
    expect(params.get("q")).toBe("sample");
    expect(params.get("sort")).toBe("title");
    const offset = Number(params.get("offset"));
    offsets.push(offset);
    return json({
      total: 3,
      items: [{ ...card, workId: offset + 1, title: "合成卷" + offset }],
    });
  });
  render(<App />);
  await screen.findByText("合成卷0");
  act(() => more.at(-1)!());
  const title = await screen.findByText("合成卷1");
  const main = title.closest("main")!;
  fireEvent.scroll(main, { target: { scrollTop: 840 } });
  const stale = more.at(-1)!;
  fireEvent.click(screen.getByLabelText("我的"));
  expect(main.hidden).toBe(true);
  act(() => stale());
  fireEvent.scroll(main, { target: { scrollTop: 0 } });
  fireEvent(window, new Event("resize"));
  act(() => {
    window.__BenziHandleBack?.();
  });
  expect(main.hidden).toBe(false);
  expect(main.scrollTop).toBe(840);
  fireEvent.click(screen.getByLabelText("我的"));
  fireEvent.click(screen.getByLabelText("书架"));
  expect(screen.getByText("合成卷1")).toBe(title);
  expect(main.scrollTop).toBe(840);
  expect(offsets).toEqual([0, 1]);
  act(() => more.at(-1)!());
  await screen.findByText("合成卷2");
  expect(offsets).toEqual([0, 1, 2]);
});

it("在途书架请求可在后台完成，返回时直接复用结果", async () => {
  let finish!: (response: Response) => void;
  const pending = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  const list = vi.fn(() => pending);
  vi.stubGlobal("fetch", async (path: string) =>
    path.endsWith("/me") ? json(principal) : list(),
  );
  render(<App />);
  await waitFor(() => expect(list).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByLabelText("我的"));
  await act(async () => {
    finish(json({ total: 1, items: [card] }));
  });
  const title = await screen.findByText(card.title);
  expect(title.closest("main")?.hidden).toBe(true);
  fireEvent.click(screen.getByLabelText("书架"));
  expect(within(screen.getByRole("main")).getByText(card.title)).toBe(title);
  expect(list).toHaveBeenCalledOnce();
});

it.each([{ userId: 8 }, { serverId: "other" }])(
  "切换身份 %o 销毁隐藏书架，不恢复旧身份遗留的栈",
  async (change) => {
    let account = principal;
    const nav = new Navigation();
    nav.start(scope({ ...principal, ...change }));
    nav.push({ tab: 3 });
    const list = vi.fn(() =>
      json({
        total: 1,
        items: [
          { ...card, title: account === principal ? "原书架" : "新书架" },
        ],
      }),
    );
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    vi.stubGlobal("fetch", async (path: string) =>
      path.endsWith("/me") ? json(account) : list(),
    );
    render(<App />);
    await screen.findByText("原书架");
    fireEvent.click(screen.getByLabelText("我的"));
    account = { ...principal, ...change };
    fireEvent(window, new Event("online"));
    await waitFor(() => expect(screen.queryByText("原书架")).toBeNull());
    expect(localStorage.getItem(key)).toBeNull();
    await screen.findByText("新书架");
    expect(screen.queryByText("应用与阅读设置")).toBeNull();
    expect(list).toHaveBeenCalledTimes(2);
  },
);

it("鉴权之前不展示快照，重新挂载恢复筛选、版本和实际阅读页", async () => {
  let authenticated = true;
  const versions = [
    ...work.editions,
    { ...work.editions[0], id: 8, name: "版本二" },
  ];
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me"))
      return authenticated ? json(principal) : json({}, 401);
    if (path.endsWith("/works/2?ratingVersion=2"))
      return json({ ...work, editions: versions });
    if (path.includes("/pages")) return json({ ...comic, editionId: 8 });
    if (path.endsWith("/progress")) return json({ applied: true });
    return json({ items: [card], total: 1 });
  });
  vi.stubGlobal("fetch", fetcher);
  const nav = new Navigation();
  nav.start(key);
  nav.update({
    filters: { sort: "title", desc: false, includeTags: [11] },
    query: "sample",
  });
  const first = render(<App />);
  fireEvent.click(await screen.findByText(card.title));
  fireEvent.change(await screen.findByLabelText("切换版本"), {
    target: { value: "8" },
  });
  fireEvent.click(screen.getByText("开始阅读"));
  await waitFor(() =>
    expect(
      document.querySelector('.viewer .canvas img[alt="第 1 页"]'),
    ).toBeTruthy(),
  );
  const canvas = first.container.querySelector(".canvas")!;
  fireEvent.pointerDown(canvas, { pointerId: 1, clientX: 150, clientY: 10 });
  fireEvent.pointerUp(canvas, { pointerId: 1, clientX: 240, clientY: 10 });
  await waitFor(() =>
    expect(
      document.querySelector('.viewer .canvas img[alt="第 2 页"]'),
    ).toBeTruthy(),
  );
  first.unmount();
  const saved = localStorage.getItem(key);
  expect(JSON.parse(saved!).at(-1).reader).toEqual({
    workId: 2,
    editionId: 8,
    page: 1,
  });
  const restored = render(<App />);
  await waitFor(() =>
    expect(
      document.querySelector('.viewer .canvas img[alt="第 2 页"]'),
    ).toBeTruthy(),
  );
  act(() => {
    window.__BenziHandleBack?.();
  });
  expect(
    ((await screen.findByLabelText("切换版本")) as HTMLSelectElement).value,
  ).toBe("8");
  fireEvent.click(screen.getByLabelText("返回书架"));
  expect(
    fetcher.mock.calls.some(
      ([url]) =>
        url.includes("sort=title") &&
        url.includes("q=sample") &&
        url.includes("includeTags=11"),
    ),
  ).toBe(true);
  restored.unmount();
  authenticated = false;
  const denied = render(<App />);
  await screen.findByText("登录");
  expect(denied.container.querySelector(".viewer")).toBeNull();
  expect(localStorage.getItem(key)).toBeNull();
});
it("从我的进入历史，展开屏幕后仍按来源返回，退出清除快照", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      if (path.includes("/history")) return json({ entries: [], next: null });
      return json({ items: [], total: 0 });
    }),
  );
  render(<App />);
  await screen.findByText("共 0 本");
  fireEvent.click(screen.getByLabelText("我的"));
  fireEvent.click(screen.getByText("阅读历史"));
  vi.stubGlobal("innerWidth", 900);
  fireEvent(window, new Event("resize"));
  act(() => {
    window.__BenziHandleBack?.();
  });
  fireEvent.click(screen.getByText("退出登录"));
  await screen.findByText("登录");
  expect(localStorage.getItem(key)).toBeNull();
});
it("快照白名单剔除配对、路径、令牌和多余字段，按服务器、账户和角色隔离", () => {
  const nav = new Navigation();
  nav.start(key);
  nav.push({
    tab: 1,
    query: "https://example.test/mobile/?pair=secret",
    settingsQuery: "C:/secret",
    reader: { workId: 2, page: 4, token: "secret" },
    filter: { label: "token=secret" },
  } as Page);
  expect(localStorage.getItem(key)).not.toContain("secret");
  for (const change of [
    { userId: 8 },
    { role: "admin" as const },
    { serverId: "other" },
  ]) {
    nav.start(scope({ ...principal, ...change }));
    expect(nav.stack()).toEqual([{ tab: 0 }]);
  }
  nav.start(key);
  expect(nav.stack().at(-1)?.reader?.page).toBe(4);
  expect(scope({ ...principal, userId: undefined })).toBeUndefined();
});
it("锚点根据可见作品和偏移恢复，重排后无需沿用旧像素", () => {
  const root = document.createElement("main"),
    card = document.createElement("div");
  card.dataset.workId = "7";
  root.append(card);
  root.getBoundingClientRect = () => new DOMRect(0, 20, 400, 500);
  card.getBoundingClientRect = () => new DOMRect(0, -10, 100, 100);
  const page: Page = { tab: 0 };
  capture(root, page);
  expect(page.anchor).toEqual({ id: 7, index: 0, offset: -30 });
  card.getBoundingClientRect = () => new DOMRect(0, 190, 100, 100);
  expect(restore(root, page)).toBe(true);
  expect(root.scrollTop).toBe(200);
});
it("短暂断连保留快照，重连后已消失的作品退回来源页", async () => {
  const nav = new Navigation();
  nav.start(key);
  nav.push({ tab: 3 });
  nav.push({ tab: 3, detail: 2 });
  let disconnected = true;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (disconnected) throw Error("断连");
      if (path.endsWith("/me")) return json(principal);
      return json({}, 404);
    }),
  );
  render(<App />);
  await screen.findByText("登录");
  expect(JSON.parse(localStorage.getItem(key)!).at(-1).detail).toBe(2);
  disconnected = false;
  fireEvent(window, new Event("online"));
  await screen.findByText("应用与阅读设置");
  expect(JSON.parse(localStorage.getItem(key)!).at(-1).tab).toBe(3);
});

it("从详情打开系列，顶栏和原生返回都退到该详情，重启后仍有效", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      if (path.endsWith("/works/2?ratingVersion=2"))
        return json({
          ...work,
          series: [{ id: 4, name: "合成系列", ordinal: 1 }],
        });
      if (path.includes("/pages")) return json(comic);
      return json({ items: [card], total: 1 });
    }),
  );
  const first = render(<App />);
  fireEvent.click(await screen.findByText(card.title));
  fireEvent.click(await screen.findByText("打开系列"));
  fireEvent.click(await screen.findByLabelText("返回系列"));
  fireEvent.click(await screen.findByText("打开系列"));
  await screen.findByLabelText("返回系列");
  first.unmount();
  render(<App />);
  await screen.findByLabelText("返回系列");
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  await screen.findByText("打开系列");
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  await screen.findByText(card.title);
  expect(window.__BenziHandleBack?.()).toBe(false);
});

it("系列搜索在选择系列再返回及重新启动后保留", async () => {
  const series = {
    seriesId: 4,
    name: "合成系列",
    workCount: 1,
    coverEditionId: 3,
  };
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me")) return json(principal);
    if (path.includes("/library/series")) return json({ items: [series] });
    return json({ items: [], total: 0 });
  });
  vi.stubGlobal("fetch", fetcher);
  const first = render(<App />);
  await screen.findByText("共 0 本");
  fireEvent.click(screen.getByLabelText("收藏"));
  fireEvent.click(screen.getByText("系列"));
  const search = await screen.findByLabelText("搜索系列");
  fireEvent.change(search, { target: { value: "合成" } });
  await waitFor(() =>
    expect(
      fetcher.mock.calls.some(([path]) => path.includes("/library/series?q=")),
    ).toBe(true),
  );
  fireEvent.click(await screen.findByRole("button", { name: "名称排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "名称降序" }));
  fireEvent.click(await screen.findByText(series.name));
  fireEvent.click(await screen.findByLabelText("返回系列"));
  expect(
    ((await screen.findByLabelText("搜索系列")) as HTMLInputElement).value,
  ).toBe("合成");
  expect(
    (await screen.findByRole("button", { name: "名称排序" })).textContent,
  ).toContain("名称降序");
  first.unmount();
  render(<App />);
  expect(
    ((await screen.findByLabelText("搜索系列")) as HTMLInputElement).value,
  ).toBe("合成");
  expect(
    (await screen.findByRole("button", { name: "名称排序" })).textContent,
  ).toContain("名称降序");
});

it("扫码切换账户时迟到的鉴权结果不得恢复其他账户", async () => {
  const next = { ...principal, userId: 8 };
  const stale = { ...principal, userId: 9 };
  const nav = new Navigation();
  nav.start(scope(next));
  nav.push({ tab: 3 });
  nav.start(scope(stale));
  nav.push({ tab: 1 });
  let resolveOld!: (response: Response) => void;
  let resolvePair!: (response: Response) => void;
  let checks = 0;
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) {
        if (checks++ === 0) return json(principal);
        return new Promise<Response>((resolve) => {
          resolveOld = resolve;
        });
      }
      if (path.endsWith("/pair"))
        return new Promise<Response>((resolve) => {
          resolvePair = resolve;
        });
      return json({ items: [], total: 0 });
    }),
  );
  render(<App />);
  await screen.findByText("共 0 本");
  fireEvent(window, new Event("online"));
  expect(checks).toBe(2);
  await act(async () => {
    window.dispatchEvent(
      new CustomEvent("benzi:qrResult", {
        detail: { raw: location.origin + "/mobile/?pair=synthetic" },
      }),
    );
  });
  await act(async () => resolveOld(json(stale)));
  expect(screen.queryByText("共 0 本")).toBeNull();
  await act(async () => resolvePair(json(next)));
  await screen.findByText("共 0 本");
  expect(localStorage.getItem(key)).toBeNull();
  expect(localStorage.getItem(scope(stale)!)).toBeNull();
  expect(JSON.parse(localStorage.getItem(scope(next)!)!).at(-1).tab).toBe(0);
});

it("扫码尚未完成时明确退出先清除快照，待配对返回后注销", async () => {
  const next = { ...principal, userId: 8 };
  let resolvePair!: (response: Response) => void;
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me")) return json(principal);
    if (path.endsWith("/pair"))
      return new Promise<Response>((resolve) => {
        resolvePair = resolve;
      });
    if (path.endsWith("/logout")) return new Response(null, { status: 204 });
    return json({ items: [], total: 0 });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText("共 0 本");
  fireEvent.click(screen.getByLabelText("我的"));
  await act(async () => {
    window.dispatchEvent(
      new CustomEvent("benzi:qrResult", {
        detail: { raw: location.origin + "/mobile/?pair=synthetic" },
      }),
    );
  });
  fireEvent.click(screen.getByText("退出登录"));
  await screen.findByText("登录");
  expect(localStorage.getItem(key)).toBeNull();
  expect(fetcher.mock.calls.some(([path]) => path.endsWith("/logout"))).toBe(
    false,
  );
  await act(async () => resolvePair(json(next)));
  await waitFor(() =>
    expect(fetcher.mock.calls.some(([path]) => path.endsWith("/logout"))).toBe(
      true,
    ),
  );
  expect(screen.getByText("登录")).toBeTruthy();
  expect(localStorage.getItem(scope(next)!)).toBeNull();
});

it("评分保存优先于较晚返回的初始读取，失败保留已保存分数", async () => {
  const { api } = fixture();
  const report = vi.fn();
  let finish!: (value: Detail) => void;
  vi.spyOn(api, "getWorkDetail").mockImplementationOnce(
    () =>
      new Promise<Detail>((resolve) => {
        finish = resolve;
      }),
  );
  vi.spyOn(api, "setWorkRating")
    .mockResolvedValueOnce({ workId: 2, rating: 9 })
    .mockRejectedValueOnce(new Error("offline"));
  const { result } = renderHook(() => useWorkRating(api, 2, undefined, report));
  await act(() => result.current.saveRating(9));
  await act(async () => finish({ ...work, rating: 1 }));
  expect(result.current.rating).toBe(9);
  await act(() => result.current.saveRating(null));
  expect(result.current.rating).toBe(9);
  expect(result.current.saving).toBe(false);
  expect(report).toHaveBeenLastCalledWith("评分失败，请重试");
});

it("首次评分保存失败后仍接受原评分的读取结果", async () => {
  const { api } = fixture();
  let finish!: (value: Detail) => void;
  vi.mocked(api.getWorkDetail).mockImplementationOnce(
    () => new Promise<Detail>((resolve) => (finish = resolve)),
  );
  vi.spyOn(api, "setWorkRating").mockRejectedValueOnce(new Error("offline"));
  const { result } = renderHook(() =>
    useWorkRating(api, 2, undefined, vi.fn()),
  );
  await act(() => result.current.saveRating(10));
  await act(async () => finish({ ...work, rating: 6 }));
  expect(result.current.rating).toBe(6);
  expect(result.current.saving).toBe(false);
});

it("重叠保存中最后一次失败时保留此前成功保存的评分", async () => {
  const { api } = fixture();
  const report = vi.fn();
  let finish!: (value: { workId: number; rating: number }) => void;
  vi.spyOn(api, "setWorkRating")
    .mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)))
    .mockRejectedValueOnce(new Error("offline"));
  const { result } = renderHook(() => useWorkRating(api, 2, 1, report));
  let first!: Promise<void>;
  await act(async () => {
    first = result.current.saveRating(9);
    await result.current.saveRating(10);
  });
  await act(async () => {
    finish({ workId: 2, rating: 9 });
    await first;
  });
  expect(result.current.rating).toBe(9);
  expect(result.current.saving).toBe(false);
  expect(report).toHaveBeenLastCalledWith("评分失败，请重试");
});

it("书架更多复用注音和完整标题，访客不能多选", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listWorks").mockResolvedValue({ items: [card], total: 1 });
  vi.spyOn(api, "glossTexts").mockResolvedValue({ items: [] });
  const shelf = (hidden: boolean) => (
    <Wrapper identity={{ role: "reader" }}>
      <LibraryView
        initial={{}}
        clear={vi.fn()}
        detail={vi.fn()}
        hidden={hidden}
      />
    </Wrapper>
  );
  const { rerender } = render(shelf(false));
  await screen.findByText(card.title);
  const more = screen.getByRole("button", { name: "更多" });
  fireEvent.click(more);
  expect(screen.queryByText("多选")).toBeNull();
  expect(
    document.querySelectorAll(".moreItems button > svg:first-child"),
  ).toHaveLength(3);
  fireEvent.click(screen.getByText("完整标题"));
  expect(document.querySelector(".wall")?.hasAttribute("data-full-title")).toBe(
    true,
  );
  fireEvent.click(more);
  fireEvent.click(screen.getByText("片假名注音"));
  fireEvent.click(more);
  for (const name of ["完整标题", "片假名注音"])
    expect(
      screen.getByText(name).closest("button")?.getAttribute("aria-pressed"),
    ).toBe("true");
  fireEvent.click(screen.getByText("完整标题"));
  expect(document.querySelector(".wall")?.hasAttribute("data-full-title")).toBe(
    false,
  );
  fireEvent.click(more);
  expect(screen.getByRole("menu", { name: "更多" })).toBeTruthy();
  rerender(shelf(true));
  expect(screen.queryByRole("menu", { name: "更多" })).toBeNull();
  rerender(shelf(false));
  expect(screen.getByLabelText("更多").getAttribute("aria-expanded")).toBe(
    "false",
  );
});
it("合集可搜索及自然排序，系列达到查询上限时禁用排序", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listCollections").mockResolvedValue({
    items: [10, 2].map((id) => ({
      id,
      name: "合集" + id,
      query: {},
      tags: [],
      seriesName: null,
    })),
  });
  vi.spyOn(api, "listSeries").mockResolvedValue({
    items: Array.from({ length: 100 }, (_, i) => ({
      seriesId: i + 1,
      name: "编号" + (100 - i),
      coverEditionId: null,
      workCount: 1,
    })),
  });
  const view = (segment: number) => (
    <Wrapper>
      <CollectionsView
        segment={segment}
        select={vi.fn()}
        choose={vi.fn()}
        detail={vi.fn()}
        change={vi.fn()}
      />
    </Wrapper>
  );
  const { rerender } = render(view(0));
  await screen.findByText("合集10");
  expect(screen.queryByRole("heading", { name: "智能合集" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "名称排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "名称升序" }));
  expect(document.querySelector(".series .card")?.textContent).toContain(
    "合集2",
  );
  fireEvent.change(screen.getByLabelText("搜索合集"), {
    target: { value: "10" },
  });
  await waitFor(() => expect(screen.queryByText("合集2")).toBeNull());
  rerender(view(1));
  await screen.findByText("编号100");
  expect(
    (screen.getByRole("button", { name: "名称排序" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  expect(document.querySelector(".series .card")?.textContent).toContain(
    "编号100",
  );
});

it("手机阅读器评分覆盖未评/1/2/9/10/清除及重开回读，红心与收藏图标状态准确", async () => {
  const { Wrapper, api } = fixture();
  let serverRating: number | null = null;
  const save = vi
    .spyOn(api, "setWorkRating")
    .mockImplementation(async (workId, rating) => {
      serverRating = rating;
      return { workId, rating };
    });
  const unratedWork = { ...work, rating: null };
  const view = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter
        work={unratedWork}
        target={{ workId: 2 }}
        exit={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(view.container);

  const rateBtn = screen.getByLabelText("作品评分");
  expect(rateBtn.querySelector("svg")?.dataset.icon).toBe("heart");
  fireEvent.click(rateBtn);

  const firstHeart = screen.getByRole("button", { name: "1 颗心" });
  const fifthHeart = screen.getByRole("button", { name: "5 颗心" });
  vi.spyOn(firstHeart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 40, 44),
  );
  vi.spyOn(fifthHeart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(160, 0, 40, 44),
  );

  await act(async () => fireEvent.click(firstHeart, { clientX: 8, detail: 1 }));
  expect(save).toHaveBeenLastCalledWith(2, 1);
  expect(rateBtn.querySelector("svg")?.dataset.icon).toBe("heartFilled");

  await act(async () =>
    fireEvent.click(firstHeart, { clientX: 32, detail: 1 }),
  );
  expect(save).toHaveBeenLastCalledWith(2, 2);

  await act(async () =>
    fireEvent.click(fifthHeart, { clientX: 168, detail: 1 }),
  );
  expect(save).toHaveBeenLastCalledWith(2, 9);

  await act(async () =>
    fireEvent.click(fifthHeart, { clientX: 192, detail: 1 }),
  );
  expect(save).toHaveBeenLastCalledWith(2, 10);

  await act(async () => fireEvent.click(screen.getByLabelText("重置评分")));
  expect(save).toHaveBeenLastCalledWith(2, null);
  expect(rateBtn.querySelector("svg")?.dataset.icon).toBe("heart");

  // 写入 9 分后卸载并重新打开阅读器，验证重开回读
  await act(async () =>
    fireEvent.click(fifthHeart, { clientX: 168, detail: 1 }),
  );
  expect(serverRating).toBe(9);
  view.unmount();

  vi.mocked(api.getWorkDetail).mockResolvedValue({
    ...work,
    rating: serverRating,
  });
  const reopened = render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter
        work={{ ...work, rating: serverRating }}
        target={{ workId: 2 }}
        exit={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
  await openHud(reopened.container);
  const reopenedRate = screen.getByLabelText("作品评分");
  expect(reopenedRate.querySelector("svg")?.dataset.icon).toBe("heartFilled");
  expect(reopenedRate.getAttribute("aria-pressed")).toBe("true");
});

it("手机排序与更多菜单支持再点收起、一步切换、外部点卡片不穿透且选当前排序零请求", async () => {
  const { Wrapper, api } = fixture();
  const listWorks = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ items: [card], total: 1 });
  const openDetail = vi.fn();
  render(
    <Wrapper>
      <LibraryView initial={{}} clear={vi.fn()} detail={openDetail} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  const baseline = listWorks.mock.calls.length;

  const sortBtn = screen.getByRole("button", { name: "排序" });
  const moreBtn = screen.getByRole("button", { name: "更多" });

  // 反复开关排序菜单：零额外请求
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(sortBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(sortBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(listWorks).toHaveBeenCalledTimes(baseline);

  // 排序打开时点更多：一步切换
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(moreBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(screen.getByText("完整标题")).toBeTruthy();

  // 更多打开时再点更多：收起
  fireEvent.click(moreBtn);
  expect(screen.queryByText("完整标题")).toBeNull();

  // 更多打开时点排序：一步切换
  fireEvent.click(moreBtn);
  expect(screen.getByText("完整标题")).toBeTruthy();
  fireEvent.click(sortBtn);
  expect(screen.queryByText("完整标题")).toBeNull();
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();

  // 选中当前已选中的“入库时间”：直接收起且零请求不重挂载
  fireEvent.click(screen.getByRole("menuitemradio", { name: "入库时间" }));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(listWorks).toHaveBeenCalledTimes(baseline);

  // 菜单打开时点外部卡片：只关闭菜单，绝不穿透打开详情
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  const cardBtn = screen.getByText(card.title).closest("button")!;
  fireEvent.pointerDown(cardBtn);
  fireEvent.click(cardBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(openDetail).not.toHaveBeenCalled();

  // 菜单打开时按 Esc 关闭并把焦点返回触发器，且不产生查询
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(document.activeElement).toBe(sortBtn);
  expect(listWorks).toHaveBeenCalledTimes(baseline);
});

it("手机合集与系列名称排序采用自定义下拉、无原生 select，支持键盘交互", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listCollections").mockResolvedValue({
    items: [10, 2].map((id) => ({
      id,
      name: "合集" + id,
      query: {},
      tags: [],
      seriesName: null,
    })),
  });
  render(
    <Wrapper>
      <CollectionsView
        segment={0}
        select={vi.fn()}
        choose={vi.fn()}
        detail={vi.fn()}
        change={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("合集10");
  expect(document.querySelector(".catalog select")).toBeNull();

  const sortBtn = screen.getByRole("button", { name: "名称排序" });
  expect(sortBtn.getAttribute("aria-haspopup")).toBe("menu");
  fireEvent.keyDown(sortBtn, { key: "ArrowDown" });
  const menu = within(screen.getByRole("menu", { name: "名称排序" }));
  const defOpt = menu.getByRole("menuitemradio", { name: "默认顺序" });
  expect(defOpt.getAttribute("aria-checked")).toBe("true");
  fireEvent.keyDown(defOpt, { key: "ArrowDown" });
  const ascOpt = menu.getByRole("menuitemradio", { name: "名称升序" });
  expect(document.activeElement).toBe(ascOpt);
  fireEvent.keyDown(ascOpt, { key: "Enter" });
  expect(screen.queryByRole("menu", { name: "名称排序" })).toBeNull();
  expect(document.activeElement).toBe(sortBtn);
  expect(document.querySelector(".series .card")?.textContent).toContain(
    "合集2",
  );
});

it("手机柔光渐变独立保存、重启保留、非法旧值回退纯色并与日夜主题联动", async () => {
  // 非法旧值回退 solid
  localStorage.setItem(
    "mobile.settings",
    JSON.stringify({
      theme: "dark",
      surface: "legacy-invalid",
      accent: "#FFD54F",
    }),
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      return json({ items: [], total: 0 });
    }),
  );
  const first = render(<App />);
  await screen.findByText("共 0 本");
  expect(document.querySelector(".mobile")?.getAttribute("data-surface")).toBe(
    "solid",
  );

  // 打开设置 -> 外观与主题 -> 切换柔光渐变并独立切换浅色主题
  fireEvent.click(screen.getByLabelText("我的"));
  fireEvent.click(screen.getByText("应用与阅读设置"));
  fireEvent.click(screen.getByRole("button", { name: /外观与主题/ }));
  const accent = () =>
    document.documentElement.style.getPropertyValue("--accent");
  expect(accent()).toBe("#FFCC00");
  const colors = within(screen.getByRole("group", { name: "主题色" }));
  expect(colors.getAllByRole("button")).toHaveLength(7);
  fireEvent.click(colors.getByRole("button", { name: "樱花粉" }));
  expect(accent()).toBe("#FB7299");
  fireEvent.click(colors.getByRole("button", { name: "活力黄" }));
  expect(accent()).toBe("#FFCC00");
  fireEvent.click(colors.getByRole("button", { name: "薄荷绿" }));
  const surfaceGroup = screen.getByRole("group", { name: "背景风格" });
  fireEvent.click(
    within(surfaceGroup).getByRole("button", { name: "柔光渐变" }),
  );
  expect(document.querySelector(".mobile")?.getAttribute("data-surface")).toBe(
    "gradient",
  );
  expect(document.querySelector(".mobile")?.getAttribute("data-theme")).toBe(
    "dark",
  );

  const themeGroup = screen.getByRole("group", { name: "主题" });
  fireEvent.click(within(themeGroup).getByRole("button", { name: "浅色" }));
  expect(document.querySelector(".mobile")?.getAttribute("data-theme")).toBe(
    "light",
  );
  expect(document.querySelector(".mobile")?.getAttribute("data-surface")).toBe(
    "gradient",
  );
  expect(JSON.parse(localStorage.getItem("mobile.settings")!).surface).toBe(
    "gradient",
  );
  expect(JSON.parse(localStorage.getItem("mobile.settings")!).theme).toBe(
    "light",
  );

  // 重启保留
  expect(accent()).toBe("#50BBA7");
  first.unmount();
  expect(accent()).toBe("");
  render(<App />);
  expect(accent()).toBe("#50BBA7");
  await screen.findByText("应用与阅读设置");
  expect(document.querySelector(".mobile")?.getAttribute("data-surface")).toBe(
    "gradient",
  );
  expect(document.querySelector(".mobile")?.getAttribute("data-theme")).toBe(
    "light",
  );
});

it("手机菜单外部长按超 400ms 不穿透，pointercancel 与右键关闭后下一次点击正常响应", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "listWorks").mockResolvedValue({ items: [card], total: 1 });
  const openDetail = vi.fn();
  render(
    <Wrapper>
      <LibraryView initial={{}} clear={vi.fn()} detail={openDetail} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  const sortBtn = screen.getByRole("button", { name: "排序" });
  const cardBtn = screen.getByText(card.title).closest("button")!;

  // 1. 外部长按 >400ms（800ms）后松手派发 click：不穿透打开详情
  vi.useFakeTimers();
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.pointerDown(cardBtn, { button: 0 });
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  act(() => vi.advanceTimersByTime(800));
  fireEvent.pointerUp(cardBtn, { button: 0 });
  fireEvent.click(cardBtn);
  expect(openDetail).not.toHaveBeenCalled();

  // 2. 外部滑动触发 pointercancel 后立即点击卡片：不被误吞，正常打开详情
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.pointerDown(cardBtn, { button: 0 });
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  fireEvent.pointerCancel(window);
  fireEvent.click(cardBtn);
  expect(openDetail).toHaveBeenCalledTimes(1);

  // 3. 外部右键（button: 2）关闭菜单后立即左键点击卡片：不被误吞，正常打开详情
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.pointerDown(cardBtn, { button: 2 });
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  fireEvent.click(cardBtn);
  expect(openDetail).toHaveBeenCalledTimes(2);

  // 4. 触屏异步 GestureTap：pointerDown(touch) -> 600ms -> pointerUp(touch) -> 10ms -> click 不穿透卡片
  const touchEvent = (type: "pointerdown" | "pointerup") => {
    const ev = new Event(type, { bubbles: true, cancelable: true });
    Object.assign(ev, { button: 0, pointerType: "touch" });
    return ev;
  };
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent(cardBtn, touchEvent("pointerdown"));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  act(() => vi.advanceTimersByTime(600));
  fireEvent(cardBtn, touchEvent("pointerup"));
  act(() => vi.advanceTimersByTime(10));
  fireEvent.click(cardBtn);
  expect(openDetail).toHaveBeenCalledTimes(2);

  // 5. 触屏松手未触发 click 后 30ms 内发起下一次新 pointerDown+pointerUp+click：正常响应不被误吞
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent(cardBtn, touchEvent("pointerdown"));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  fireEvent(cardBtn, touchEvent("pointerup"));
  act(() => vi.advanceTimersByTime(30));
  fireEvent(cardBtn, touchEvent("pointerdown"));
  fireEvent(cardBtn, touchEvent("pointerup"));
  fireEvent.click(cardBtn);
  expect(openDetail).toHaveBeenCalledTimes(3);
});

it("手机作者页使用自定义排序下拉而非原生 select，切换有效且选同值零查询", async () => {
  const { Wrapper, api } = fixture();
  const listWorks = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ items: [card], total: 1 });
  render(
    <Wrapper>
      <AuthorView name="合成作者" id={99} back={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  expect(document.querySelector(".authorPage select")).toBeNull();

  const baseline = listWorks.mock.calls.length;
  const sortBtn = screen.getByRole("button", { name: "排序" });
  expect(sortBtn.getAttribute("aria-haspopup")).toBe("menu");

  // 选中当前已选的“入库时间”：直接收起且零查询
  fireEvent.click(sortBtn);
  fireEvent.click(screen.getByRole("menuitemradio", { name: "入库时间" }));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(listWorks).toHaveBeenCalledTimes(baseline);

  // 切换到“评分”：触发一次新查询
  fireEvent.click(sortBtn);
  fireEvent.click(screen.getByRole("menuitemradio", { name: "评分" }));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  await waitFor(() => expect(listWorks).toHaveBeenCalledTimes(baseline + 1));
  expect(listWorks).toHaveBeenLastCalledWith(
    expect.objectContaining({ includeTags: [99], sort: "rating" }),
    expect.any(AbortSignal),
  );
});

it("07 手机阅读历史详情按钮在删除左侧且为普通操作色，只读账号保留详情，返回恢复分页与滚动位置", async () => {
  vi.stubGlobal("innerWidth", 850);
  let role: "admin" | "reader" = "admin";
  const page1Entries = [
    {
      ...card,
      id: 901,
      sessionId: 901,
      workId: 2,
      editionId: 301,
      title: "第一页历史作品",
      endedAt: Date.now(),
      startedAt: Date.now() - 120_000,
      endPage: 4,
      pageCount: 20,
      available: true,
    },
    {
      ...card,
      id: 902,
      sessionId: 902,
      workId: 404,
      editionId: 302,
      title: "已移除历史作品",
      endedAt: Date.now() - 86_400_000,
      startedAt: Date.now() - 86_460_000,
      endPage: 2,
      pageCount: 15,
      available: false,
    },
  ];
  const page2Entries = [
    {
      ...card,
      id: 903,
      sessionId: 903,
      workId: 55,
      editionId: 303,
      title: "第二页历史作品",
      endedAt: Date.now() - 172_800_000,
      startedAt: Date.now() - 172_860_000,
      endPage: 8,
      pageCount: 30,
      available: true,
    },
  ];
  const detailRequests: string[] = [];
  const deleteRequests: string[] = [];
  const pageRequests: string[] = [];
  const fetcher = vi.fn(async (path: string, init?: RequestInit) => {
    if (path.endsWith("/me")) return json({ ...server, role });
    if (init?.method === "DELETE" && path.includes("/history/")) {
      deleteRequests.push(path);
      return new Response(null, { status: 204 });
    }
    if (path.includes("/history")) {
      if (path.includes("beforeId=902"))
        return json({ entries: page2Entries, next: null });
      return json({
        entries: page1Entries,
        next: { endedAt: page1Entries[1].endedAt, id: 902 },
      });
    }
    if (path.includes("/works/404"))
      return json({ error: { code: "not_found", message: "作品不存在" } }, 404);
    if (path.includes("/works/55")) {
      detailRequests.push(path);
      return json({
        ...work,
        workId: 55,
        title: "第二页历史作品",
        ratingVersion: 2,
      });
    }
    if (path.includes("/works/2")) {
      detailRequests.push(path);
      return json({ ...work, workId: 2, ratingVersion: 2 });
    }
    if (path.includes("/pages")) {
      pageRequests.push(path);
      return json({});
    }
    return json({ items: [card], total: 1 });
  });
  vi.stubGlobal("fetch", fetcher);

  const view = render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("历史"));
  await screen.findByText("第一页历史作品");

  // 检查第一行按钮顺序、图标与样式类
  const firstMoment = screen
    .getByText("第一页历史作品")
    .closest(".moment") as HTMLElement;
  const detailBtn = within(firstMoment).getByRole("button", {
    name: "查看作品详情",
  });
  const deleteBtn = within(firstMoment).getByRole("button", {
    name: "删除历史",
  });
  expect(detailBtn.classList.contains("historyDetailBtn")).toBe(true);
  expect(detailBtn.classList.contains("danger")).toBe(false);
  expect(deleteBtn.classList.contains("danger")).toBe(true);
  expect(detailBtn.querySelector("svg")?.dataset.icon).toBe("article");
  expect(
    Boolean(
      detailBtn.compareDocumentPosition(deleteBtn) &
      Node.DOCUMENT_POSITION_FOLLOWING,
    ),
  ).toBe(true);

  // 已移除作品：标题按钮禁用，但详情按钮可点击；404 时由详情页优雅回退到历史页
  const missingMoment = screen
    .getByText("已移除历史作品")
    .closest(".moment") as HTMLElement;
  expect(
    (missingMoment.querySelector(".historyTitleBtn") as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  const missingDetailBtn = within(missingMoment).getByRole("button", {
    name: "查看作品详情",
  }) as HTMLButtonElement;
  expect(missingDetailBtn.disabled).toBe(false);
  fireEvent.click(missingDetailBtn);
  await screen.findByText("第一页历史作品");

  // 翻到第二页并记录滚动位置 -> 点详情直达完整详情（workId=55，不进阅读器、不删历史）
  fireEvent.click(screen.getByText("下一页"));
  await screen.findByText("第二页历史作品");
  const main = document.querySelector(
    ".mobile main:not([hidden])",
  ) as HTMLElement;
  Object.defineProperty(main, "scrollTop", {
    value: 180,
    writable: true,
    configurable: true,
  });
  fireEvent.scroll(main);
  fireEvent.click(screen.getByRole("button", { name: "查看作品详情" }));
  await waitFor(() =>
    expect(detailRequests.some((p) => p.includes("/works/55"))).toBe(true),
  );
  expect(pageRequests).toHaveLength(0);
  expect(deleteRequests).toHaveLength(0);

  // 返回后恢复第二页历史、原分组、滚动位置，且 admin 删除权限不变
  fireEvent.click(screen.getByLabelText("返回书架"));
  await screen.findByText("第二页历史作品");
  const restoredMain = document.querySelector(
    ".mobile main:not([hidden])",
  ) as HTMLElement;
  await waitFor(() => expect(restoredMain.scrollTop).toBe(180));
  expect(screen.getByRole("button", { name: "删除历史" })).toBeTruthy();

  // 只读 reader 账号：隐藏删除按钮，但仍保留详情按钮且可点击
  view.unmount();
  localStorage.clear();
  role = "reader";
  render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("历史"));
  await screen.findByText("第一页历史作品");
  expect(screen.queryByRole("button", { name: "删除历史" })).toBeNull();
  const readerDetailBtns = screen.getAllByRole("button", {
    name: "查看作品详情",
  });
  expect(readerDetailBtns).toHaveLength(2);
  fireEvent.click(readerDetailBtns[0]);
  await waitFor(() =>
    expect(detailRequests.some((p) => p.includes("/works/2"))).toBe(true),
  );
});

it("09 手机筛选页始终显示已选条件并支持单删、取消丢弃草稿、长尾/离线占位与清空筛选保留原查询", async () => {
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ total: 0, items: [] });
  let failTags = false;
  vi.spyOn(api, "getFacets").mockImplementation(async () => {
    if (failTags) throw new Error("网络断开");
    return {
      tags: [
        { id: 11, namespace: "language", name: "chinese", count: 8 },
        { id: 12, namespace: "female", name: "猫耳", count: 5 },
      ],
      ratings: [],
    };
  });
  vi.spyOn(api, "listTags").mockImplementation(async (params) => {
    if (failTags) throw new Error("网络断开");
    if (params?.q === "深渊") {
      return {
        items: [{ id: 99, namespace: "other", name: "深渊", workCount: 1 }],
      };
    }
    return { items: [] };
  });

  render(
    <Wrapper>
      <LibraryView
        initial={{
          collectionId: 4,
          seriesId: 9,
          sort: "random",
          desc: false,
          randomSeed: 202604,
          label: "合集甲",
        }}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("共 0 本");
  fireEvent.change(screen.getByLabelText("搜索作品"), {
    target: { value: "初始关键词" },
  });
  await waitFor(() =>
    expect(list).toHaveBeenLastCalledWith(
      expect.objectContaining({
        q: "初始关键词",
        collectionId: 4,
        seriesId: 9,
        sort: "random",
        desc: false,
        randomSeed: 202604,
      }),
      expect.any(AbortSignal),
    ),
  );

  // 打开筛选：选择包含、排除、媒体类型与评分下限，实时展示已选条件区
  fireEvent.click(screen.getByLabelText("筛选"));
  await screen.findByText(/中文 · 8/);
  fireEvent.change(screen.getByLabelText("媒体类型"), {
    target: { value: "comic" },
  });
  fireEvent.change(screen.getByLabelText("最低分"), { target: { value: "7" } });
  const zhRow = (await screen.findByText(/中文 · 8/)).closest(
    ".tagRow",
  ) as HTMLElement;
  fireEvent.click(within(zhRow).getByText("包含"));

  // 搜索长尾标签（不在前 30 聚合中）并排除
  const tagSearch = screen.getByLabelText("搜索 Tag");
  fireEvent.change(tagSearch, { target: { value: "深渊" } });
  await screen.findByText(/深渊 · 1/);
  const tailRow = screen
    .getByText(/深渊 · 1/)
    .closest(".tagRow") as HTMLElement;
  fireEvent.click(within(tailRow).getByText("排除"));

  // 搜索无结果关键词 -> 候选区显示“暂无匹配的 Tag”，顶部已选条件区仍始终可见
  fireEvent.change(tagSearch, { target: { value: "不存在的标签" } });
  await screen.findByText("暂无匹配的 Tag");
  const activeGroup = screen.getByRole("group", { name: "已选条件" });
  expect(within(activeGroup).getByText("类型：漫画")).toBeTruthy();
  expect(within(activeGroup).getByText("评分 ≥ 7")).toBeTruthy();
  expect(within(activeGroup).getByText("包含：中文")).toBeTruthy();
  expect(within(activeGroup).getByText("排除：深渊")).toBeTruthy();

  // 逐项移除“评分 ≥ 7” -> 仅该条件移除，其他保留
  fireEvent.click(
    within(activeGroup).getByRole("button", { name: "移除条件 评分 ≥ 7" }),
  );
  expect(within(activeGroup).queryByText("评分 ≥ 7")).toBeNull();
  expect(within(activeGroup).getByText("包含：中文")).toBeTruthy();
  expect(within(activeGroup).getByText("排除：深渊")).toBeTruthy();

  // 取消 -> 丢弃草稿，不触发新查询；重开仍无已选条件
  const callsBeforeCancel = list.mock.calls.length;
  fireEvent.click(screen.getByText("取消"));
  expect(list).toHaveBeenCalledTimes(callsBeforeCancel);
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  await screen.findByText(/中文 · 8/);
  expect(screen.queryByRole("group", { name: "已选条件" })).toBeNull();

  // 点遮罩与 Esc 同样丢弃草稿不改列表
  fireEvent.change(screen.getByLabelText("最低分"), { target: { value: "9" } });
  expect(
    within(screen.getByRole("group", { name: "已选条件" })).getByText(
      "评分 ≥ 9",
    ),
  ).toBeTruthy();
  const dialog = screen.getByRole("dialog", { name: "筛选" });
  fireEvent.click(dialog);
  expect(list).toHaveBeenCalledTimes(callsBeforeCancel);
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  await screen.findByText(/中文 · 8/);
  expect(screen.queryByRole("group", { name: "已选条件" })).toBeNull();

  fireEvent.change(screen.getByLabelText("最高分"), { target: { value: "5" } });
  fireEvent(
    screen.getByRole("dialog", { name: "筛选" }),
    new Event("cancel", { cancelable: true }),
  );
  expect(list).toHaveBeenCalledTimes(callsBeforeCancel);
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  await screen.findByText(/中文 · 8/);
  expect(screen.queryByRole("group", { name: "已选条件" })).toBeNull();

  // 重新选择包含“中文”与排除“深渊”并点击应用 -> 生效查询一致
  const zhRow2 = screen.getByText(/中文 · 8/).closest(".tagRow") as HTMLElement;
  fireEvent.click(within(zhRow2).getByText("包含"));
  fireEvent.change(screen.getByLabelText("搜索 Tag"), {
    target: { value: "深渊" },
  });
  await screen.findByText(/深渊 · 1/);
  const tailRow2 = screen
    .getByText(/深渊 · 1/)
    .closest(".tagRow") as HTMLElement;
  fireEvent.click(within(tailRow2).getByText("排除"));
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() =>
    expect(list).toHaveBeenLastCalledWith(
      expect.objectContaining({
        q: "初始关键词",
        includeTags: [11],
        excludeTags: [99],
        collectionId: 4,
        seriesId: 9,
        sort: "random",
        desc: false,
        randomSeed: 202604,
      }),
      expect.any(AbortSignal),
    ),
  );

  // 即使标签接口失败，重开筛选抽屉时已选包含/排除仍可见且可单删
  failTags = true;
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  const reopenedGroup = screen.getByRole("group", { name: "已选条件" });
  expect(within(reopenedGroup).getByText("包含：中文")).toBeTruthy();
  expect(within(reopenedGroup).getByText("排除：深渊")).toBeTruthy();

  // 清空筛选仅清空筛选条件，严格保留原搜索词、排序、方向、随机种子、系列和合集
  fireEvent.click(screen.getByText("清空筛选"));
  expect(screen.queryByRole("group", { name: "已选条件" })).toBeNull();
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() => {
    const lastQuery = list.mock.calls.at(-1)?.[0];
    expect(lastQuery).toMatchObject({
      q: "初始关键词",
      collectionId: 4,
      seriesId: 9,
      sort: "random",
      desc: false,
      randomSeed: 202604,
    });
    expect(lastQuery?.includeTags).toBeUndefined();
    expect(lastQuery?.excludeTags).toBeUndefined();
    expect(lastQuery?.kind).toBeUndefined();
    expect(lastQuery?.ratingMin).toBeUndefined();
  });
});

it("09 未知标签且接口加载失败时显示可辨识占位标签并允许移除", async () => {
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ total: 0, items: [] });
  vi.spyOn(api, "getFacets").mockRejectedValue(new Error("离线"));
  vi.spyOn(api, "listTags").mockRejectedValue(new Error("离线"));

  render(
    <Wrapper>
      <LibraryView
        initial={{ includeTags: [777], excludeTags: [888] }}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("共 0 本");
  fireEvent.click(screen.getByLabelText("筛选"));
  const activeGroup = screen.getByRole("group", { name: "已选条件" });
  expect(within(activeGroup).getByText("包含：Tag #777")).toBeTruthy();
  expect(within(activeGroup).getByText("排除：Tag #888")).toBeTruthy();

  fireEvent.click(
    within(activeGroup).getByRole("button", {
      name: "移除条件 包含：Tag #777",
    }),
  );
  fireEvent.click(
    within(activeGroup).getByRole("button", {
      name: "移除条件 排除：Tag #888",
    }),
  );
  expect(screen.queryByRole("group", { name: "已选条件" })).toBeNull();
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() => {
    const lastQuery = list.mock.calls.at(-1)?.[0];
    expect(lastQuery?.includeTags).toBeUndefined();
    expect(lastQuery?.excludeTags).toBeUndefined();
  });
});

it("09 取消勾选仅看可用再移除状态标签或重勾后应用不残留 status=ok、不冗余重查且不劫持返回键", async () => {
  const workRequests: string[] = [];
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me")) return json({ ...server, role: "admin" });
    if (path.includes("/library/works")) {
      workRequests.push(path);
      return json({ items: [card], total: 1 });
    }
    if (path.includes("/library/facets"))
      return json({ tags: [], ratings: [] });
    if (path.includes("/library/tags")) return json({ items: [] });
    return json({ items: [], total: 0 });
  });
  vi.stubGlobal("fetch", fetcher);
  render(<App />);
  await screen.findByText(card.title);
  const initialCalls = workRequests.length;

  // 路径 A：取消勾选「仅看可用」→ 点顶部「状态：全部」移除 → 点「应用」
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  fireEvent.click(screen.getByLabelText("仅看可用"));
  const activeGroup = screen.getByRole("group", { name: "已选条件" });
  fireEvent.click(
    within(activeGroup).getByRole("button", { name: "移除条件 状态：全部" }),
  );
  expect(screen.queryByRole("group", { name: "已选条件" })).toBeNull();
  fireEvent.click(screen.getByText("应用"));
  // 等待抽屉关闭动画结束
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "筛选" })).toBeNull(),
  );
  expect(workRequests).toHaveLength(initialCalls);
  expect(workRequests.some((url) => url.includes("status=ok"))).toBe(false);
  // 根页未残留筛选条件，系统返回键不被 library 返回层误拦截
  expect(window.__BenziHandleBack?.()).toBe(false);

  // 路径 B：取消勾选「仅看可用」→ 重新勾选「仅看可用」→ 点「应用」
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  const onlyOk = screen.getByLabelText("仅看可用") as HTMLInputElement;
  fireEvent.click(onlyOk);
  expect(onlyOk.checked).toBe(false);
  fireEvent.click(onlyOk);
  expect(onlyOk.checked).toBe(true);
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "筛选" })).toBeNull(),
  );
  expect(workRequests).toHaveLength(initialCalls);
  expect(workRequests.some((url) => url.includes("status=ok"))).toBe(false);
  expect(window.__BenziHandleBack?.()).toBe(false);
});

it("09 随机排序下打开筛选直接应用或清空筛选均保留原 randomSeed 不重排，切离随机后不残留", async () => {
  const { Wrapper, api } = fixture();
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ total: 1, items: [card] });
  const facets = vi
    .spyOn(api, "getFacets")
    .mockResolvedValue({ tags: [], ratings: [] });
  vi.spyOn(api, "listTags").mockResolvedValue({ items: [] });

  render(
    <Wrapper>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText(card.title);

  // 通过排序菜单切换到“随机”
  fireEvent.click(screen.getByRole("button", { name: "排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "随机" }));
  await waitFor(() => expect(list.mock.calls.at(-1)?.[0]?.sort).toBe("random"));
  const originalSeed = list.mock.calls.at(-1)?.[0]?.randomSeed;
  expect(typeof originalSeed).toBe("number");
  const callsAfterRandom = list.mock.calls.length;

  // 打开筛选直接点「应用」：不触发冗余重载，randomSeed 保持一致
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "筛选" })).toBeNull(),
  );
  expect(list).toHaveBeenCalledTimes(callsAfterRandom);

  // 添加条件并应用，再「清空筛选 → 应用」：保留同一 randomSeed 不重排
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  fireEvent.change(screen.getByLabelText("最低分"), { target: { value: "8" } });
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() =>
    expect(list.mock.calls.at(-1)?.[0]).toMatchObject({
      sort: "random",
      ratingMin: 8,
      randomSeed: originalSeed,
    }),
  );
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  fireEvent.click(screen.getByText("清空筛选"));
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() => {
    const query = list.mock.calls.at(-1)?.[0];
    expect(query).toMatchObject({ sort: "random", randomSeed: originalSeed });
    expect(query?.ratingMin).toBeUndefined();
  });

  // 切离随机排序后再打开筛选：facets 不残留 randomSeed
  fireEvent.click(screen.getByRole("button", { name: "排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "入库时间" }));
  await waitFor(() => expect(list.mock.calls.at(-1)?.[0]?.sort).toBe("added"));
  expect(list.mock.calls.at(-1)?.[0]?.randomSeed).toBeUndefined();
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  await waitFor(() =>
    expect(facets.mock.calls.at(-1)?.[0]?.randomSeed).toBeUndefined(),
  );
});

function swipeTouch(
  target: Element,
  points: { x: number; y: number; touches?: number }[],
  { cancel = false, identifier = 1 } = {},
) {
  const mk = (x: number, y: number, count = 1) =>
    Array.from({ length: count }, (_, idx) => ({
      identifier: identifier + idx,
      clientX: x + idx * 20,
      clientY: y,
      pageX: x + idx * 20,
      pageY: y,
      target,
    }));
  const first = points[0];
  fireEvent.touchStart(target, {
    touches: mk(first.x, first.y, first.touches ?? 1),
    changedTouches: mk(first.x, first.y, 1),
  });
  for (let i = 1; i < points.length; i++) {
    const p = points[i];
    fireEvent.touchMove(target, {
      touches: mk(p.x, p.y, p.touches ?? 1),
      changedTouches: mk(p.x, p.y, 1),
    });
  }
  const last = points.at(-1)!;
  if (cancel) {
    fireEvent.touchCancel(target, {
      touches: [],
      changedTouches: mk(last.x, last.y, 1),
    });
  } else {
    fireEvent.touchEnd(target, {
      touches: [],
      changedTouches: mk(last.x, last.y, 1),
    });
  }
}

it("10 手机收藏支持合集→系列→单页书签横滑、首尾不循环、点击混用、防误点卡片、各段独立现场与返回不逐段回退", async () => {
  const collections = Array.from({ length: 12 }, (_, i) => ({
    id: i + 1,
    name: `合集${12 - i}`,
    previewCovers: [],
  }));
  const seriesItems = Array.from({ length: 12 }, (_, i) => ({
    seriesId: i + 101,
    name: `系列${12 - i}`,
    workCount: 2,
    coverEditionId: 3,
  }));
  const makeFavGroups = (offset: number) => ({
    groupedByWork: true,
    workCount: 40,
    favoriteCount: 40,
    groups: Array.from({ length: 20 }, (_, i) => {
      const workId = offset + i + 1;
      return {
        workId,
        count: 1,
        items: [
          {
            ...card,
            id: workId * 10,
            workId,
            title: `书签作品${workId}`,
            pageIndex: 0,
            pageName: "01.jpg",
            createdAt: 1,
          },
        ],
      };
    }),
  });
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith("/me")) return json(principal);
    if (path.includes("/collections")) return json({ items: collections });
    if (path.includes("/library/series")) return json({ items: seriesItems });
    if (path.includes("/favorites")) {
      const params = new URL(path, location.origin).searchParams;
      return json(makeFavGroups(Number(params.get("offset") ?? 0)));
    }
    return json({ items: [card], total: 1 });
  });
  vi.stubGlobal("fetch", fetcher);
  vi.stubGlobal("innerWidth", 390);

  render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("收藏"));
  const colCard = await screen.findByText("合集12");
  expect(colCard.closest(".card")?.getAttribute("data-scroll-anchor")).toBe(
    "1",
  );

  // 1) 在合集段设置名称升序、滚动并尝试右滑（首段越界不循环）
  fireEvent.click(screen.getByRole("button", { name: "名称排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "名称升序" }));
  expect(document.querySelector(".series .card")?.textContent).toContain(
    "合集1",
  );
  const main = screen.getByRole("main");
  fireEvent.scroll(main, { target: { scrollTop: 320 } });
  const firstColBtn = document.querySelector(".series .card")!;
  swipeTouch(firstColBtn, [
    { x: 120, y: 260 },
    { x: 220, y: 264 },
  ]);
  // 仍在合集段，且紧随其后的合成 click 不误打开该合集
  expect(screen.getByText("合集").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(firstColBtn);
  expect(screen.getByText("合集").getAttribute("aria-pressed")).toBe("true");

  // 2) 在合集卡片上左滑 → 切到「系列」，且合成 click 不误点卡片
  swipeTouch(firstColBtn, [
    { x: 260, y: 260 },
    { x: 140, y: 265 },
  ]);
  fireEvent.click(firstColBtn);
  await screen.findByText("系列12");
  expect(screen.getByText("系列").getAttribute("aria-pressed")).toBe("true");
  // 系列段排序独立，默认为默认顺序（不被合集的名称升序污染）
  expect(
    screen.getByRole("button", { name: "名称排序" }).textContent,
  ).toContain("默认顺序");
  expect(
    screen
      .getByText("系列12")
      .closest(".card")
      ?.getAttribute("data-scroll-anchor"),
  ).toBe("101");

  // 在系列段设置为名称降序并滚动到 480px
  fireEvent.click(screen.getByRole("button", { name: "名称排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "名称降序" }));
  fireEvent.scroll(main, { target: { scrollTop: 480 } });

  // 3) 在系列卡片上左滑 → 切到「书签」
  const seriesBtn = document.querySelector(".series .card")!;
  swipeTouch(seriesBtn, [
    { x: 280, y: 240 },
    { x: 160, y: 245 },
  ]);
  fireEvent.click(seriesBtn);
  await screen.findByText("书签作品1");
  expect(screen.getByText("书签").getAttribute("aria-pressed")).toBe("true");

  // 翻到第 2 页并滚动到 610px，末段左滑越界不循环
  fireEvent.click(screen.getByText("下一页"));
  await screen.findByText("书签作品21");
  fireEvent.scroll(main, { target: { scrollTop: 610 } });
  const favCard = document.querySelector(".favGroup .card")!;
  swipeTouch(favCard, [
    { x: 280, y: 280 },
    { x: 150, y: 285 },
  ]);
  expect(screen.getByText("书签").getAttribute("aria-pressed")).toBe("true");

  // 4) 右滑回「系列」：恢复名称降序与 480px 滚动位置
  swipeTouch(favCard, [
    { x: 120, y: 280 },
    { x: 240, y: 284 },
  ]);
  await screen.findByText("系列12");
  expect(screen.getByText("系列").getAttribute("aria-pressed")).toBe("true");
  expect(
    screen.getByRole("button", { name: "名称排序" }).textContent,
  ).toContain("名称降序");
  expect(main.scrollTop).toBe(480);

  // 5) 点击与横滑混用：点击「合集」恢复名称升序与 320px 滚动位置
  fireEvent.click(screen.getByText("合集"));
  await screen.findByText("合集1");
  expect(
    screen.getByRole("button", { name: "名称排序" }).textContent,
  ).toContain("名称升序");
  expect(main.scrollTop).toBe(320);

  // 6) 点击「书签」恢复第 2 页（offset=20）与 610px 滚动位置
  fireEvent.click(screen.getByText("书签"));
  await screen.findByText("书签作品21");
  expect(main.scrollTop).toBe(610);

  // 7) 快速反向连滑：书签 → 系列 → 书签
  swipeTouch(main.querySelector(".favoritesSwipeArea")!, [
    { x: 120, y: 260 },
    { x: 240, y: 262 },
  ]);
  expect(screen.getByText("系列").getAttribute("aria-pressed")).toBe("true");
  swipeTouch(main.querySelector(".favoritesSwipeArea")!, [
    { x: 260, y: 260 },
    { x: 130, y: 262 },
  ]);
  expect(screen.getByText("书签").getAttribute("aria-pressed")).toBe("true");
  await screen.findByText("书签作品21");
  expect(main.scrollTop).toBe(610);

  // 8) 多次换段后按一次系统返回直接退出收藏回到书架，不在分段间逐个回退
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  await screen.findByText(card.title);
  expect(screen.getByLabelText("书架").getAttribute("aria-current")).toBe(
    "page",
  );
});

it("10 收藏空列表可横滑、折叠转屏恢复锚点、登出/切号清理现场且仅挂载当前单段 DOM", async () => {
  const account = principal;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(account);
      if (path.includes("/collections")) return json({ items: [] });
      if (path.includes("/library/series")) return json({ items: [] });
      if (path.includes("/favorites"))
        return json({
          groupedByWork: true,
          workCount: 0,
          favoriteCount: 0,
          groups: [],
        });
      if (path.endsWith("/logout")) return new Response(null, { status: 204 });
      return json({ items: [], total: 0 });
    }),
  );
  vi.stubGlobal("innerWidth", 390);
  render(<App />);
  await screen.findByText("共 0 本");
  fireEvent.click(screen.getByLabelText("收藏"));
  await screen.findByText("暂无智能合集");

  // 仅挂载当前段 DOM（不同时挂载书签与系列）
  expect(document.querySelector(".favGroup")).toBeNull();
  expect(screen.queryByText("暂无单页收藏")).toBeNull();

  // 空列表区域横滑：合集 → 系列 → 单页书签
  const emptyArea = document.querySelector(".favoritesSwipeArea")!;
  swipeTouch(emptyArea, [
    { x: 280, y: 300 },
    { x: 150, y: 302 },
  ]);
  await screen.findByText("暂无系列");
  expect(screen.queryByText("暂无智能合集")).toBeNull();

  swipeTouch(emptyArea, [
    { x: 280, y: 300 },
    { x: 150, y: 304 },
  ]);
  await screen.findByText("暂无单页收藏");
  expect(screen.queryByText("暂无系列")).toBeNull();

  // 折叠展开转屏后仍保留当前段与锚点恢复
  const main = screen.getByRole("main");
  fireEvent.scroll(main, { target: { scrollTop: 240 } });
  vi.stubGlobal("innerWidth", 840);
  fireEvent(window, new Event("resize"));
  expect(main.scrollTop).toBe(240);

  // 退出登录后清理已存现场
  fireEvent.click(screen.getByLabelText("我的"));
  fireEvent.click(screen.getByText("退出登录"));
  await screen.findByText("登录");
  expect(localStorage.getItem(key)).toBeNull();

  // 切换账号后不串用旧现场
  const nav = new Navigation();
  nav.start(key);
  nav.push({
    tab: 1,
    segment: 1,
    segmentStates: {
      0: { sort: "title", desc: true, query: "token=secret", top: 300 },
      1: { sort: "added", query: "C:\\private\\path", top: 400 },
      2: { offset: 20, top: 500 },
    },
  });
  const stored = localStorage.getItem(key)!;
  expect(stored).not.toContain("secret");
  expect(stored).not.toContain("private");
  expect(JSON.parse(stored).at(-1).segmentStates[2]).toEqual({
    offset: 20,
    top: 500,
  });
  nav.start(scope({ ...principal, userId: 99 }));
  expect(nav.stack()).toEqual([{ tab: 0 }]);
});

it("10 书架保活回归：80 本作品滚动约 1450px 后切换收藏并横滑再返回，首帧保持原位且零额外首屏请求", async () => {
  const more: (() => void)[] = [];
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
        more.push(() => cb([{ isIntersecting: true }]));
      }
      observe() {}
      disconnect() {}
    },
  );
  const allWorks = Array.from({ length: 80 }, (_, i) => ({
    ...card,
    workId: i + 1,
    title: `书架作品${i + 1}`,
  }));
  const workOffsets: number[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      if (path.includes("/library/works")) {
        const params = new URL(path, location.origin).searchParams;
        const offset = Number(params.get("offset") ?? 0);
        const limit = Number(params.get("limit") ?? 40);
        workOffsets.push(offset);
        return json({
          total: allWorks.length,
          items: allWorks.slice(offset, offset + limit),
        });
      }
      if (path.includes("/collections"))
        return json({ items: [{ id: 1, name: "合集A", previewCovers: [] }] });
      if (path.includes("/library/series"))
        return json({
          items: [{ seriesId: 2, name: "系列B", workCount: 1 }],
        });
      if (path.includes("/favorites"))
        return json({
          groupedByWork: true,
          workCount: 0,
          favoriteCount: 0,
          groups: [],
        });
      return json({ items: [], total: 0 });
    }),
  );
  vi.stubGlobal("innerWidth", 390);

  render(<App />);
  await screen.findByText("书架作品1");
  // 首张卡出现时用于翻页的观察器可能尚未挂载，等它就绪再触发第二批。
  await waitFor(() => expect(more.length).toBeGreaterThan(0));
  if (workOffsets.length < 2) act(() => more.at(-1)!());
  const lastCard = await screen.findByText("书架作品80");
  const callsBeforeLeave = workOffsets.length;
  const shelfMain = lastCard.closest("main")!;
  fireEvent.scroll(shelfMain, { target: { scrollTop: 1450 } });
  expect(shelfMain.scrollTop).toBe(1450);

  // 切到收藏并在三段之间横滑
  fireEvent.click(screen.getByLabelText("收藏"));
  await screen.findByText("合集A");
  expect(shelfMain.hidden).toBe(true);
  const area = document.querySelector(".favoritesSwipeArea")!;
  swipeTouch(area, [
    { x: 280, y: 260 },
    { x: 140, y: 262 },
  ]);
  await screen.findByText("系列B");
  swipeTouch(area, [
    { x: 280, y: 260 },
    { x: 140, y: 262 },
  ]);
  await screen.findByText("暂无单页收藏");

  // 系统返回回到书架：首帧保持 1450px 原位，且零额外 listWorks 请求
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  expect(shelfMain.hidden).toBe(false);
  expect(shelfMain.scrollTop).toBe(1450);
  expect(workOffsets).toHaveLength(callsBeforeLeave);
});

it("api 正确追踪并在登出或 401 时复位 libraryRefresh 能力", async () => {
  const onUnauthorized = vi.fn();
  const api = createApi(onUnauthorized);
  const onChange = vi.fn();
  const unsubscribe = api.onCapabilitiesChanged(onChange);
  expect(api.supportsLibraryRefresh()).toBe(false);

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      if (input.endsWith("/health"))
        return json({
          ok: true,
          serverId: "s1",
          serverName: "桌面端",
          appVersion: "0.4.3",
          apiVersion: 1,
          capabilities: ["comic", "integerRatings", "libraryRefresh"],
        });
      if (input.endsWith("/auth/logout"))
        return new Response(null, { status: 204 });
      if (input.endsWith("/auth/login"))
        return json({
          token: "t",
          sessionId: "1",
          role: "admin",
          userId: 1,
          expiresAt: 1,
          deviceName: "手机",
          serverId: "s1",
          serverName: "桌面端",
          capabilities: ["comic", "integerRatings", "libraryRefresh"],
        });
      if (input.endsWith("/auth/me"))
        return rawJson(
          { error: { code: "unauthorized", message: "过期" } },
          401,
        );
      return json({});
    }),
  );

  await api.health();
  expect(api.supportsLibraryRefresh()).toBe(true);
  await api.logout();
  expect(api.supportsLibraryRefresh()).toBe(false);
  await api.login("123456", "手机");
  expect(api.supportsLibraryRefresh()).toBe(true);
  await expect(api.me()).rejects.toBeInstanceOf(ApiError);
  expect(onUnauthorized).toHaveBeenCalledTimes(1);
  expect(api.supportsLibraryRefresh()).toBe(false);
  expect(onChange.mock.calls.length).toBeGreaterThanOrEqual(4);
  unsubscribe();
});

it("管理员在支持 libraryRefresh 时触发扫描、防连点、退避轮询并在完成后刷新列表且保留锚点", async () => {
  vi.useFakeTimers();
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);

  const initialCards = Array.from({ length: 3 }, (_, i) => ({
    ...card,
    workId: i + 1,
    editionId: i + 10,
    title: `旧作品${i + 1}`,
  }));
  const updatedCards = [
    { ...card, workId: 99, editionId: 199, title: "新下载作品" },
    ...initialCards,
  ];
  let refreshed = false;
  const listWorks = vi.spyOn(api, "listWorks").mockImplementation(async () => ({
    items: refreshed ? updatedCards : initialCards,
    total: refreshed ? updatedCards.length : initialCards.length,
  }));
  const triggerRefresh = vi
    .spyOn(api, "triggerLibraryRefresh")
    .mockResolvedValue({
      state: "queued",
      jobIds: [77],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 0,
      totalJobs: 1,
      failedJobs: 0,
    });
  let polls = 0;
  const getRefreshStatus = vi
    .spyOn(api, "getLibraryRefreshStatus")
    .mockImplementation(async (jobIds) => {
      expect(jobIds).toEqual([77]);
      polls++;
      if (polls === 1) {
        return {
          state: "running",
          jobIds: [77],
          deduped: false,
          rootsTotal: 1,
          rootsOnline: 1,
          rootsOffline: 0,
          completedJobs: 0,
          totalJobs: 1,
          failedJobs: 0,
        };
      }
      refreshed = true;
      return {
        state: "done",
        addedWorks: 6,
        jobIds: [77],
        deduped: false,
        rootsTotal: 1,
        rootsOnline: 1,
        rootsOffline: 0,
        completedJobs: 1,
        totalJobs: 1,
        failedJobs: 0,
      };
    });

  render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <main>
        <LibraryView
          initial={{ sort: "title", desc: false }}
          clear={vi.fn()}
          detail={vi.fn()}
        />
      </main>
    </Wrapper>,
  );

  await act(async () => {
    await Promise.resolve();
  });
  expect(screen.getByText("旧作品1")).toBeTruthy();

  // 模拟用户滚动到中部并锚定旧作品2，验证刷新不跳顶且保持可见锚点
  const main = document.querySelector("main")!;
  main.scrollTop = 320;
  vi.spyOn(main, "getBoundingClientRect").mockReturnValue({
    top: 0,
    bottom: 600,
    left: 0,
    right: 390,
    width: 390,
    height: 600,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  const card2 = document.querySelector<HTMLElement>('[data-work-id="2"]')!;
  vi.spyOn(card2, "getBoundingClientRect").mockImplementation(() => {
    const top = document.querySelector('[data-work-id="99"]') ? 300 : 120;
    return {
      top,
      bottom: top + 200,
      left: 0,
      right: 180,
      width: 180,
      height: 200,
      x: 0,
      y: top,
      toJSON: () => ({}),
    };
  });

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const refreshItem = screen.getByRole("menuitem", {
    name: "刷新",
  });
  expect(refreshItem.getAttribute("title")).toContain("扫描");
  fireEvent.click(refreshItem);
  await act(async () => {
    await Promise.resolve();
  });

  // 入队后只显示“扫描中…”，绝不伪报成功，且菜单项禁用防连点
  expect(triggerRefresh).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("status").textContent).toContain("扫描中…");
  expect(screen.queryByText("刷新成功")).toBeNull();
  expect(screen.queryByText(/新增 .* 部作品/)).toBeNull();
  expect(
    document.querySelector(
      '.refreshIndicator[data-busy="true"] svg[data-icon="refresh"]',
    ),
  ).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const scanningMenuItem = screen.getByRole("menuitem", { name: "扫描中…" });
  expect((scanningMenuItem as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(scanningMenuItem);
  expect(triggerRefresh).toHaveBeenCalledTimes(1);

  // 400ms 第一次轮询：running
  await act(async () => {
    await vi.advanceTimersByTimeAsync(400);
  });
  expect(getRefreshStatus).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("status").textContent).toContain("扫描中…");

  // 800ms 第二次轮询：done -> 重取当前排序列表，新卡插入使旧作品2下移 180px
  await act(async () => {
    await vi.advanceTimersByTimeAsync(800);
  });
  expect(getRefreshStatus).toHaveBeenCalledTimes(2);
  expect(screen.getByText("新下载作品")).toBeTruthy();
  expect(screen.getByRole("status").textContent).toBe("新增 6 部作品");
  expect(
    screen.getByRole("status").querySelector('svg[data-icon="checkSharp"]'),
  ).toBeTruthy();
  expect(document.querySelector(".refreshToast, .refreshBanner")).toBeNull();
  act(() => vi.advanceTimersByTime(499));
  expect(screen.getByText("新增 6 部作品")).toBeTruthy();
  act(() => vi.advanceTimersByTime(1));
  expect(screen.queryByText("新增 6 部作品")).toBeNull();
  // 验证保留了原始排序参数且未跳回页首，而是按旧作品2锚点修正滚动位置
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
    sort: "title",
    desc: false,
    offset: 0,
  });
  expect(main.scrollTop).toBe(500);
});

it("错配任务不报告新增，重查去重，列表回刷失败保留重试", async () => {
  vi.useFakeTimers();
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  const list = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ items: [card], total: 1 });
  const done = {
    state: "done" as const,
    jobIds: [7],
    deduped: false,
    rootsTotal: 1,
    rootsOnline: 1,
    rootsOffline: 0,
    completedJobs: 1,
    totalJobs: 1,
    failedJobs: 0,
    addedWorks: 5,
  };
  const start = vi
    .spyOn(api, "triggerLibraryRefresh")
    .mockResolvedValue({ ...done, state: "queued", jobIds: [7, 7] });
  const poll = vi
    .spyOn(api, "getLibraryRefreshStatus")
    .mockResolvedValueOnce({ ...done, jobIds: [8] })
    .mockResolvedValueOnce(done);
  render(
    <Wrapper identity={{ role: "admin" }}>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await act(async () => {
    await Promise.resolve();
  });
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await act(async () => {
    await vi.advanceTimersByTimeAsync(400);
  });
  expect(poll.mock.calls[0][0]).toEqual([7]);
  expect(screen.getByRole("alert").textContent).toContain("扫描任务不匹配");
  expect(list).toHaveBeenCalledTimes(1);
  list.mockRejectedValueOnce(new Error("合成回刷错误"));
  fireEvent.click(screen.getByText("重新查看"));
  await act(async () => {
    await vi.advanceTimersByTimeAsync(3000);
  });
  expect(start).toHaveBeenCalledTimes(1);
  expect(screen.getByText("扫描已完成，但刷新列表失败，请重试")).toBeTruthy();
  expect(screen.queryByText("新增 5 部作品")).toBeNull();
  expect(screen.getByText(/合成回刷错误.*重试/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "重试列表" }));
  await act(async () => {
    await Promise.resolve();
  });
  expect(start).toHaveBeenCalledTimes(1);
  expect(poll).toHaveBeenCalledTimes(2);
  expect(screen.getByText("新增 5 部作品")).toBeTruthy();
});

it("普通阅读账号与旧服务仅刷新已入库列表，且空列表与短列表均可操作", async () => {
  const { Wrapper, api } = fixture();
  let items: (typeof card)[] = [];
  const listWorks = vi.spyOn(api, "listWorks").mockImplementation(async () => ({
    items,
    total: items.length,
  }));
  const triggerRefresh = vi.spyOn(api, "triggerLibraryRefresh");
  const getRefreshStatus = vi.spyOn(api, "getLibraryRefreshStatus");

  // 1) 普通阅读账号 + 空列表，即使服务端支持能力也只能刷新已入库列表
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  const { unmount } = render(
    <Context.Provider
      value={{
        clean: true,
        identity: { role: "reader", userId: 1 },
        api,
        settings: defaults,
        update: () => {},
        open: () => {},
      }}
    >
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Context.Provider>,
  );
  await screen.findByText("暂无作品");
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  expect(screen.queryByRole("menuitem", { name: "刷新" })).toBeNull();
  items = [card];
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新列表" }));
  await screen.findByText(card.title);
  expect(screen.getByRole("status").textContent).toContain("刷新成功");
  expect(triggerRefresh).not.toHaveBeenCalled();
  expect(getRefreshStatus).not.toHaveBeenCalled();
  unmount();

  // 2) 管理员遇到旧服务返回 501：准确降级刷新列表，不伪报扫描成功
  triggerRefresh.mockRejectedValueOnce(
    new ApiError(501, "not_implemented", "旧服务不支持", 0),
  );
  render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  const callsBefore = listWorks.mock.calls.length;
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("刷新成功"),
  );
  expect(listWorks.mock.calls.length).toBeGreaterThan(callsBefore);
  expect(screen.queryByText(/扫描完成/)).toBeNull();
});

it("扫描部分失败、无在线根、网络中断与超时重查都不重复入队且反馈准确", async () => {
  vi.useFakeTimers();
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  vi.spyOn(api, "listWorks").mockResolvedValue({ items: [card], total: 1 });

  // 1) 部分失败 -> 刷新可用作品并明确提示
  const triggerRefresh = vi
    .spyOn(api, "triggerLibraryRefresh")
    .mockResolvedValueOnce({
      state: "queued",
      jobIds: [11, 12],
      deduped: false,
      rootsTotal: 2,
      rootsOnline: 2,
      rootsOffline: 0,
      completedJobs: 0,
      totalJobs: 2,
      failedJobs: 0,
    });
  const getRefreshStatus = vi
    .spyOn(api, "getLibraryRefreshStatus")
    .mockResolvedValueOnce({
      state: "partial_failure",
      jobIds: [11, 12],
      deduped: false,
      rootsTotal: 2,
      rootsOnline: 2,
      rootsOffline: 0,
      completedJobs: 2,
      totalJobs: 2,
      failedJobs: 1,
    });

  render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await act(async () => {
    await Promise.resolve();
  });

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await act(async () => {
    await vi.advanceTimersByTimeAsync(400);
  });
  expect(screen.getByRole("status").textContent).toContain(
    "部分目录扫描失败，已刷新可用作品",
  );

  await act(async () => {
    await vi.advanceTimersByTimeAsync(2600);
  });
  expect(screen.getByText("部分目录扫描失败，已刷新可用作品")).toBeTruthy();

  // 2) 无在线根 409
  triggerRefresh.mockRejectedValueOnce(
    new ApiError(409, "no_online_roots", "当前没有在线的资料库目录", 0),
  );
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await act(async () => {
    await Promise.resolve();
  });
  expect(screen.getByRole("alert").textContent).toContain(
    "当前没有在线的资料库目录",
  );

  // 3) 轮询中网络中断 -> 点“重新查看”只查状态不重复 POST
  triggerRefresh.mockResolvedValueOnce({
    state: "queued",
    jobIds: [21],
    deduped: false,
    rootsTotal: 1,
    rootsOnline: 1,
    rootsOffline: 0,
    completedJobs: 0,
    totalJobs: 1,
    failedJobs: 0,
  });
  getRefreshStatus
    .mockRejectedValueOnce(new TypeError("Failed to fetch"))
    .mockResolvedValueOnce({
      state: "done",
      jobIds: [21],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 1,
      totalJobs: 1,
      failedJobs: 0,
    });

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await act(async () => {
    await vi.advanceTimersByTimeAsync(400);
  });
  expect(screen.getByRole("alert").textContent).toContain("网络连接中断");
  const postsBeforeRecheck = triggerRefresh.mock.calls.length;
  fireEvent.click(screen.getByRole("button", { name: "重新查看" }));
  await act(async () => {
    await Promise.resolve();
  });
  expect(triggerRefresh).toHaveBeenCalledTimes(postsBeforeRecheck);
  expect(screen.getByRole("status").textContent).toContain("刷新成功");

  // 4) 超时后提供“仍在扫描，点此重新查看”，点此不重复入队
  triggerRefresh.mockResolvedValueOnce({
    state: "queued",
    jobIds: [31],
    deduped: false,
    rootsTotal: 1,
    rootsOnline: 1,
    rootsOffline: 0,
    completedJobs: 0,
    totalJobs: 1,
    failedJobs: 0,
  });
  getRefreshStatus.mockResolvedValue({
    state: "running",
    jobIds: [31],
    deduped: false,
    rootsTotal: 1,
    rootsOnline: 1,
    rootsOffline: 0,
    completedJobs: 0,
    totalJobs: 1,
    failedJobs: 0,
  });
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  // 推进超过 24 次退避轮询触发超时提示
  await act(async () => {
    await vi.advanceTimersByTimeAsync(50_000);
  });
  const recheckBtn = screen.getByRole("button", {
    name: "仍在扫描，点此重新查看",
  });
  const postsBeforeTimeoutRecheck = triggerRefresh.mock.calls.length;
  getRefreshStatus.mockResolvedValueOnce({
    state: "done",
    jobIds: [31],
    deduped: false,
    rootsTotal: 1,
    rootsOnline: 1,
    rootsOffline: 0,
    completedJobs: 1,
    totalJobs: 1,
    failedJobs: 0,
  });
  fireEvent.click(recheckBtn);
  await act(async () => {
    await Promise.resolve();
  });
  expect(triggerRefresh).toHaveBeenCalledTimes(postsBeforeTimeoutRecheck);
  expect(screen.getByRole("status").textContent).toContain("刷新成功");
});

it("翻页中刷新取消旧分页、新增被筛选过滤时仍准确完成，且离开或切服丢弃晚到响应", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);

  const page1 = Array.from({ length: 40 }, (_, i) => ({
    ...card,
    workId: i + 1,
    editionId: i + 1,
    title: `分页作品${i + 1}`,
  }));
  const page2 = Array.from({ length: 10 }, (_, i) => ({
    ...card,
    workId: 41 + i,
    editionId: 41 + i,
    title: `分页作品${41 + i}`,
  }));

  let page2Aborted = false;
  let triggerSecondPage!: () => void;
  let interceptSecondPage = true;
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(
        private cb: (entries: { isIntersecting: boolean }[]) => void,
      ) {
        triggerSecondPage = () => this.cb([{ isIntersecting: true }]);
      }
      observe() {}
      disconnect() {}
    },
  );
  const listWorks = vi
    .spyOn(api, "listWorks")
    .mockImplementation(async (params, signal) => {
      if (params?.offset === 40 && interceptSecondPage) {
        interceptSecondPage = false;
        return new Promise((_resolve, reject) => {
          signal?.addEventListener("abort", () => {
            page2Aborted = true;
            reject(new DOMException("Aborted", "AbortError"));
          });
        });
      }
      if (params?.offset === 40) return { items: page2, total: 50 };
      return { items: page1, total: 50 };
    });

  let resolveRefresh!: (
    v: Awaited<ReturnType<typeof api.triggerLibraryRefresh>>,
  ) => void;
  vi.spyOn(api, "triggerLibraryRefresh").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        resolveRefresh = resolve;
      }),
  );

  // 1) 翻页中刷新 + 过滤掉新增作品（列表结果总数保持 50 仍准确提示完成）
  const { rerender } = render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <LibraryView
        initial={{ ratingMin: 8 }}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("分页作品1");
  await waitFor(() => expect(triggerSecondPage).toBeTypeOf("function"));
  act(() => triggerSecondPage());
  await waitFor(() =>
    expect(listWorks.mock.calls.some(([p]) => p?.offset === 40)).toBe(true),
  );

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await act(async () => {
    resolveRefresh({
      state: "done",
      jobIds: [41],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 1,
      totalJobs: 1,
      failedJobs: 0,
    });
  });

  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("刷新成功"),
  );
  expect(page2Aborted).toBe(true);
  await screen.findByText("分页作品50");
  // 验证新查询仍保留 ratingMin: 8
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({ ratingMin: 8 });

  // 2) 离开书架（hidden=true）或切换服务器时取消在途刷新并丢弃晚到响应
  let lateSignalAborted = false;
  let resolveLate!: (
    v: Awaited<ReturnType<typeof api.triggerLibraryRefresh>>,
  ) => void;
  vi.spyOn(api, "triggerLibraryRefresh").mockImplementationOnce((signal) => {
    signal?.addEventListener("abort", () => {
      lateSignalAborted = true;
    });
    return new Promise((resolve) => {
      resolveLate = resolve;
    });
  });
  const callsBeforeLeave = listWorks.mock.calls.length;
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  expect(screen.getByRole("status").textContent).toContain("扫描中…");

  // 离开书架
  rerender(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <LibraryView
        initial={{ ratingMin: 8 }}
        hidden
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>,
  );
  expect(lateSignalAborted).toBe(true);

  // 晚到响应抵达后被彻底丢弃，不会触发多余 listWorks 也不渲染过期状态
  await act(async () => {
    resolveLate({
      state: "done",
      jobIds: [42],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 1,
      totalJobs: 1,
      failedJobs: 0,
    });
    await Promise.resolve();
  });
  expect(listWorks).toHaveBeenCalledTimes(callsBeforeLeave);
  expect(screen.queryByRole("status")).toBeNull();
});

it("切换服务器或登出时取消刷新监听并丢弃晚到响应", async () => {
  const nav = new Navigation();
  nav.start(scope({ serverId: "server-a", role: "admin", userId: 1 }));
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  const listWorks = vi
    .spyOn(api, "listWorks")
    .mockResolvedValue({ items: [card], total: 1 });

  let signalAborted = false;
  let resolveLate!: (
    v: Awaited<ReturnType<typeof api.triggerLibraryRefresh>>,
  ) => void;
  vi.spyOn(api, "triggerLibraryRefresh").mockImplementationOnce((signal) => {
    signal?.addEventListener("abort", () => {
      signalAborted = true;
    });
    return new Promise((resolve) => {
      resolveLate = resolve;
    });
  });

  const { rerender } = render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <Route.Provider value={{ nav, page: nav.stack()[0] }}>
        <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
      </Route.Provider>
    </Wrapper>,
  );
  await screen.findByText(card.title);
  const callsBeforeSwitch = listWorks.mock.calls.length;

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  expect(screen.getByRole("status").textContent).toContain("扫描中…");

  // 切换到另一台服务器（session 变更）
  nav.start(scope({ serverId: "server-b", role: "admin", userId: 1 }));
  rerender(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <Route.Provider value={{ nav, page: nav.stack()[0] }}>
        <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
      </Route.Provider>
    </Wrapper>,
  );
  expect(signalAborted).toBe(true);
  expect(screen.queryByRole("status")).toBeNull();

  // 旧服务器的晚到响应被丢弃，不会触发新服务器额外列表刷新或弹出过期提示
  await act(async () => {
    resolveLate({
      state: "done",
      jobIds: [91],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 1,
      totalJobs: 1,
      failedJobs: 0,
    });
    await Promise.resolve();
  });
  expect(listWorks).toHaveBeenCalledTimes(callsBeforeSwitch);
  expect(screen.queryByRole("status")).toBeNull();
});

it("保活书架扫描中或列表刷新中切后台再返回不会死锁，且普通账号和旧服务刷新均失效其他保活书架", async () => {
  // 1) 管理员扫描中 hidden: false -> true -> false 返回后横幅清空、按钮可用并可完成新一轮扫描
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  const updatedCard = { ...card, workId: 88, editionId: 88, title: "二轮新作" };
  let secondRoundDone = false;
  vi.spyOn(api, "listWorks").mockImplementation(async () => ({
    items: secondRoundDone ? [updatedCard, card] : [card],
    total: secondRoundDone ? 2 : 1,
  }));
  let firstAbort = false;
  const triggerRefresh = vi
    .spyOn(api, "triggerLibraryRefresh")
    .mockImplementationOnce(
      (signal) =>
        new Promise(() => {
          signal?.addEventListener("abort", () => {
            firstAbort = true;
          });
        }),
    )
    .mockImplementationOnce(async () => {
      secondRoundDone = true;
      return {
        state: "done",
        jobIds: [95],
        deduped: false,
        rootsTotal: 1,
        rootsOnline: 1,
        rootsOffline: 0,
        completedJobs: 1,
        totalJobs: 1,
        failedJobs: 0,
      };
    });

  const renderAdminShelf = (hidden: boolean) => (
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <LibraryView
        initial={{}}
        hidden={hidden}
        clear={vi.fn()}
        detail={vi.fn()}
      />
    </Wrapper>
  );
  const { rerender, unmount } = render(renderAdminShelf(false));
  await screen.findByText(card.title);

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  expect(screen.getByRole("status").textContent).toContain("扫描中…");

  // 切出到后台（hidden=true）再返回同一书架（hidden=false）
  rerender(renderAdminShelf(true));
  expect(firstAbort).toBe(true);
  expect(screen.queryByRole("status")).toBeNull();
  rerender(renderAdminShelf(false));
  expect(screen.queryByRole("status")).toBeNull();

  // 返回后刷新菜单项恢复可点，能够正常完成新一轮扫描刷新
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const retryItem = screen.getByRole("menuitem", {
    name: "刷新",
  }) as HTMLButtonElement;
  expect(retryItem.disabled).toBe(false);
  fireEvent.click(retryItem);
  await screen.findByText("二轮新作");
  expect(triggerRefresh).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("status").textContent).toContain("刷新成功");
  unmount();

  // 2) 列表刷新中（普通阅读账号）hidden: false -> true -> false 返回不死锁，且失效其他保活书架
  const nav = new Navigation();
  nav.start(scope({ serverId: "s-reader", role: "reader", userId: 1 }));
  const invalidateSpy = vi.spyOn(nav, "invalidateShelves");
  const readerFixture = fixture();
  let resolveSlowList!: (value: {
    items: (typeof card)[];
    total: number;
  }) => void;
  const readerListWorks = vi
    .spyOn(readerFixture.api, "listWorks")
    .mockResolvedValueOnce({ items: [card], total: 1 })
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveSlowList = resolve;
        }),
    )
    .mockResolvedValue({ items: [card], total: 1 });

  const renderReaderShelf = (hidden: boolean) => (
    <readerFixture.Wrapper identity={{ role: "reader", userId: 1 }}>
      <Route.Provider value={{ nav, page: nav.stack()[0] }}>
        <LibraryView
          initial={{}}
          hidden={hidden}
          clear={vi.fn()}
          detail={vi.fn()}
        />
      </Route.Provider>
    </readerFixture.Wrapper>
  );
  const readerView = render(renderReaderShelf(false));
  await screen.findByText(card.title);

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新列表" }));
  expect(screen.getByRole("status").textContent).toContain("正在刷新列表…");
  expect(invalidateSpy).toHaveBeenCalledTimes(1);

  readerView.rerender(renderReaderShelf(true));
  readerView.rerender(renderReaderShelf(false));
  resolveSlowList({ items: [card], total: 1 });
  expect(screen.queryByRole("status")).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const readerRefreshItem = screen.getByRole("menuitem", {
    name: "刷新列表",
  }) as HTMLButtonElement;
  expect(readerRefreshItem.disabled).toBe(false);
  fireEvent.click(readerRefreshItem);
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("刷新成功"),
  );
  expect(invalidateSpy).toHaveBeenCalledTimes(2);
  expect(readerListWorks.mock.calls.length).toBeGreaterThanOrEqual(3);
  readerView.unmount();

  // 3) 旧服务返回 501 降级刷新时也失效其他保活书架
  const legacyNav = new Navigation();
  legacyNav.start(scope({ serverId: "s-legacy", role: "admin", userId: 1 }));
  const legacyInvalidateSpy = vi.spyOn(legacyNav, "invalidateShelves");
  const legacyFixture = fixture();
  vi.spyOn(legacyFixture.api, "supportsLibraryRefresh").mockReturnValue(true);
  vi.spyOn(legacyFixture.api, "listWorks").mockResolvedValue({
    items: [card],
    total: 1,
  });
  vi.spyOn(legacyFixture.api, "triggerLibraryRefresh").mockRejectedValueOnce(
    new ApiError(501, "not_implemented", "旧服务不支持", 0),
  );
  render(
    <legacyFixture.Wrapper identity={{ role: "admin", userId: 1 }}>
      <Route.Provider value={{ nav: legacyNav, page: legacyNav.stack()[0] }}>
        <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
      </Route.Provider>
    </legacyFixture.Wrapper>,
  );
  await screen.findByText(card.title);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "刷新" }));
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("刷新成功"),
  );
  expect(legacyInvalidateSpy).toHaveBeenCalledTimes(1);
});

it("T-P3-033-r2 B1/B2：柔光渐变同步根背景与滚动状态，收藏末段命名为「书签」", async () => {
  localStorage.setItem(
    "mobile.settings",
    JSON.stringify({ theme: "light", surface: "gradient" }),
  );
  let themeMeta = document.querySelector<HTMLMetaElement>(
    'meta[name="theme-color"]',
  );
  const createdMeta = !themeMeta;
  if (!themeMeta) {
    themeMeta = document.createElement("meta");
    themeMeta.name = "theme-color";
    document.head.append(themeMeta);
  }
  const detailWork = {
    ...card,
    notes: null,
    notesUpdatedAt: null,
    ratingSource: null,
    acquiredAt: null,
    tags: [{ id: 23, name: "合成作者", namespace: "author" }],
    series: [],
    editions: [
      {
        ...card,
        id: card.editionId,
        name: "默认版本",
        sizeBytes: 1024,
        unavailableReason: null,
      },
    ],
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      if (path.includes(`/works/${card.workId}`)) return json(detailWork);
      if (path.includes("/collections")) return json({ items: [] });
      if (path.includes("/favorites"))
        return json({
          groupedByWork: true,
          workCount: 0,
          favoriteCount: 0,
          groups: [],
        });
      return json({ items: [card], total: 1 });
    }),
  );
  try {
    const view = render(<App />);
    await screen.findByText(card.title);

    // 1) 柔光渐变将 surface/theme 同步到 html 并让 body 透明，不在 html 写内联实色覆盖渐变底
    expect(document.documentElement.dataset.surface).toBe("gradient");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.body.style.backgroundColor).toBe("transparent");
    expect(document.documentElement.style.backgroundColor).toBe("");
    expect(themeMeta.getAttribute("content")).toBe("#e4ecf7");

    // 2) 首屏未滚动无 data-scrolled，滚动离开顶部后置 true，回到顶部后清除
    const shelfMain =
      document.querySelector<HTMLElement>("main:not([hidden])")!;
    expect(shelfMain.dataset.scrolled).toBeUndefined();
    fireEvent.scroll(shelfMain, { target: { scrollTop: 96 } });
    expect(shelfMain.dataset.scrolled).toBe("true");
    fireEvent.scroll(shelfMain, { target: { scrollTop: 0 } });
    expect(shelfMain.dataset.scrolled).toBeUndefined();

    // 3) 切到收藏核对顶部分段名称为「书签」且保留单页书签功能与文案
    fireEvent.scroll(shelfMain, { target: { scrollTop: 120 } });
    expect(shelfMain.dataset.scrolled).toBe("true");
    fireEvent.click(screen.getByLabelText("收藏"));
    const favMain = document.querySelector<HTMLElement>("main:not([hidden])")!;
    expect(favMain.dataset.scrolled).toBeUndefined();
    expect(
      Array.from(document.querySelectorAll(".favorites button"), (el) =>
        el.textContent?.trim(),
      ),
    ).toEqual(["合集", "系列", "书签"]);
    const bookmarkBtn = screen.getByRole("button", { name: "书签" });
    fireEvent.click(bookmarkBtn);
    await screen.findByText("暂无单页收藏");
    expect(bookmarkBtn.getAttribute("aria-pressed")).toBe("true");

    // 4) 进入作品详情页：未滚动无 data-scrolled 且 --raised 为空，滚动后置 data-scrolled 与 --raised
    fireEvent.click(screen.getByLabelText("书架"));
    await new Promise((r) => setTimeout(r, 180));
    fireEvent.click(await screen.findByText(card.title));
    await screen.findByRole("button", { name: "返回书架" });
    const detailMain = document.querySelector<HTMLElement>(
      "main.workPage:not([hidden])",
    )!;
    expect(detailMain.dataset.scrolled).toBeUndefined();
    expect(detailMain.style.getPropertyValue("--raised")).toBe("");
    fireEvent.scroll(detailMain, { target: { scrollTop: 90 } });
    expect(detailMain.dataset.scrolled).toBe("true");
    expect(Number(detailMain.style.getPropertyValue("--raised"))).toBeCloseTo(
      0.75,
      2,
    );

    // 4b) 从滚动后的详情页切到作者页（同享 main.workPage）时同步复位 data-scrolled 与 --raised
    const authorLink = await waitFor(() => {
      const el = document.querySelector<HTMLElement>(".creditLink");
      expect(el).toBeTruthy();
      return el!;
    });
    fireEvent.click(authorLink);
    await screen.findByRole("button", { name: "返回作品详情" });
    expect(detailMain.scrollTop).toBe(0);
    expect(detailMain.dataset.scrolled).toBeUndefined();
    expect(detailMain.style.getPropertyValue("--raised")).toBe("");
    fireEvent.click(screen.getByRole("button", { name: "返回作品详情" }));
    await screen.findByRole("button", { name: "返回书架" });

    fireEvent.scroll(detailMain, { target: { scrollTop: 0 } });
    expect(detailMain.dataset.scrolled).toBeUndefined();
    expect(detailMain.style.getPropertyValue("--raised")).toBe("0");

    // 5) 切回纯色模式恢复实色 body/html 背景，卸载时清理内联背景
    fireEvent.click(screen.getByRole("button", { name: "返回书架" }));
    fireEvent.click(screen.getByLabelText("我的"));
    fireEvent.click(screen.getByText("应用与阅读设置"));
    fireEvent.click(screen.getByRole("button", { name: /外观与主题/ }));
    const surfaceGroup = screen.getByRole("group", { name: "背景风格" });
    fireEvent.click(within(surfaceGroup).getByRole("button", { name: "纯色" }));
    expect(document.documentElement.dataset.surface).toBe("solid");
    expect(document.body.style.backgroundColor).toBe("#e9e9e6");
    expect(document.documentElement.style.backgroundColor).toBe("#e9e9e6");
    expect(themeMeta.getAttribute("content")).toBe("#e9e9e6");
    view.unmount();
    expect(document.body.style.backgroundColor).toBe("");
    expect(document.documentElement.style.backgroundColor).toBe("");
  } finally {
    if (createdMeta) themeMeta.remove();
  }
});

it("T-P3-033-r2 B1：外屏搜索层滚动后关闭再重开不残留 data-scrolled", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 840);
  localStorage.setItem(
    "mobile.settings",
    JSON.stringify({ theme: "dark", surface: "gradient" }),
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      return json({ items: [card], total: 1 });
    }),
  );
  const view = render(<App />);
  await screen.findByText(card.title);

  fireEvent.click(screen.getByLabelText("搜索"));
  const searchLayer = document.querySelector<HTMLElement>(".searchLayer")!;
  expect(searchLayer).toBeTruthy();
  expect(searchLayer.dataset.scrolled).toBeUndefined();

  fireEvent.scroll(searchLayer, { target: { scrollTop: 120 } });
  expect(searchLayer.dataset.scrolled).toBe("true");

  fireEvent.click(screen.getByLabelText("关闭搜索"));
  const shelfSurface = document.querySelector<HTMLElement>(".shelfSurface")!;
  expect(shelfSurface).toBeTruthy();
  expect(shelfSurface.scrollTop).toBe(0);
  expect(shelfSurface.dataset.scrolled).toBeUndefined();

  fireEvent.click(screen.getByLabelText("搜索"));
  const reopenedLayer = document.querySelector<HTMLElement>(".searchLayer")!;
  expect(reopenedLayer).toBeTruthy();
  expect(reopenedLayer.scrollTop).toBe(0);
  expect(reopenedLayer.dataset.scrolled).toBeUndefined();
  view.unmount();
});

it("T-P3-033-r2 C1：跨标签快切、即时切换与详情返回不触发书架回顶，已激活主页真双击正常回顶", async () => {
  vi.stubGlobal("innerWidth", 840);
  vi.stubGlobal("innerHeight", 970);
  const works80 = Array.from({ length: 80 }, (_, idx) => ({
    ...card,
    workId: idx + 1,
    editionId: idx + 1001,
    title: `合成书架作品 ${idx + 1}`,
  }));
  let listCalls = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      if (path.includes("/works/") && !path.endsWith("/works")) {
        return json({
          ...work,
          workId: 1,
          title: "合成书架作品 1",
          tags: [{ id: 88, namespace: "author", name: "合成作者" }],
        });
      }
      if (path.includes("/works")) {
        listCalls++;
        const params = new URL(path, location.origin).searchParams;
        const offset = Number(params.get("offset") ?? 0);
        const limit = Number(params.get("limit") ?? 40);
        return json({
          total: works80.length,
          items: works80.slice(offset, offset + limit),
        });
      }
      if (path.includes("/collections"))
        return json({
          items: [{ id: 1, name: "合成合集 1", previewCovers: [] }],
        });
      if (path.includes("/series"))
        return json({
          items: [{ seriesId: 1, name: "合成系列 1", workCount: 2 }],
        });
      if (path.includes("/favorites"))
        return json({
          groupedByWork: true,
          workCount: 0,
          favoriteCount: 0,
          groups: [],
        });
      return json({ items: [], total: 0 });
    }),
  );

  const view = render(<App />);
  const firstTitle = await screen.findByText("合成书架作品 1");
  const shelfMain = firstTitle.closest("main")!;
  const scrollToSpy = vi.fn();
  shelfMain.scrollTo = scrollToSpy;
  const initialListCalls = listCalls;

  // 1) 未等异步 scroll 事件派发即切换（直接更新 scrollTop 后立刻点收藏）：返回书架仍须保持 1450
  shelfMain.scrollTop = 1450;
  fireEvent.click(screen.getByLabelText("收藏"));
  expect(shelfMain.hidden).toBe(true);
  // 模拟 Chromium 对 hidden/display:none 容器把 scrollTop 清零
  shelfMain.scrollTop = 0;
  fireEvent.click(screen.getByLabelText("书架"));
  expect(shelfMain.hidden).toBe(false);
  expect(shelfMain.scrollTop).toBe(1450);
  expect(scrollToSpy).not.toHaveBeenCalled();

  // 2) 返回书架后立即轻微上滑（1450 -> 1440），不得因旧 p.top=0 误判为下滑收栏
  fireEvent.scroll(shelfMain, { target: { scrollTop: 1440 } });
  expect(shelfMain.dataset.collapsed).toBeUndefined();

  // 3) 书架→收藏→书架 连续 10 轮快切（每次模拟 Chromium 隐藏清零），始终保持 1440 且不重挂/不重复请求
  for (let round = 0; round < 10; round++) {
    fireEvent.click(screen.getByLabelText("收藏"));
    expect(shelfMain.hidden).toBe(true);
    shelfMain.scrollTop = 0;
    fireEvent.click(screen.getByLabelText("书架"));
    expect(shelfMain.hidden).toBe(false);
    expect(shelfMain.scrollTop).toBe(1440);
  }
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(listCalls).toBe(initialListCalls);
  expect(screen.getByText("合成书架作品 1").closest("main")).toBe(shelfMain);

  // 4) 跨标签切回书架后紧接第二次点击（触摸连点 detail=1 与原生 dblclick detail=2）均不得误触回顶
  fireEvent.click(screen.getByLabelText("收藏"));
  shelfMain.scrollTop = 0;
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  expect(scrollToSpy).not.toHaveBeenCalled();

  fireEvent.click(screen.getByLabelText("收藏"));
  shelfMain.scrollTop = 0;
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  fireEvent.click(screen.getByLabelText("书架"), { detail: 2 });
  fireEvent.doubleClick(screen.getByLabelText("书架"));
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(shelfMain.scrollTop).toBe(1440);

  // 5) 书架点击一次后进入详情再返回，随后单击书架不得与进详情前的点击凑成双击
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  await new Promise((r) => setTimeout(r, 170));
  fireEvent.click(firstTitle);
  await screen.findByRole("button", { name: "返回书架" });
  expect(shelfMain.hidden).toBe(true);
  shelfMain.scrollTop = 0;
  fireEvent.click(screen.getByRole("button", { name: "返回书架" }));
  expect(shelfMain.hidden).toBe(false);
  expect(shelfMain.scrollTop).toBe(1440);
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  expect(scrollToSpy).not.toHaveBeenCalled();

  // 6) 在详情页点书架切回并立刻连点/触发 dblclick，不得误触回顶
  await new Promise((r) => setTimeout(r, 170));
  fireEvent.click(firstTitle);
  await screen.findByRole("button", { name: "返回书架" });
  shelfMain.scrollTop = 0;
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  fireEvent.click(screen.getByLabelText("书架"), { detail: 2 });
  fireEvent.doubleClick(screen.getByLabelText("书架"));
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(shelfMain.scrollTop).toBe(1440);

  // 7) 在已激活书架主页进行真实双击（连续两次 detail=1 点击），正常回顶
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  expect(scrollToSpy).toHaveBeenCalledTimes(1);
  expect(scrollToSpy).toHaveBeenCalledWith({ top: 0, behavior: "smooth" });

  // 8) 在已激活书架主页进行原生鼠标双击（detail=1 -> detail=2 -> dblclick），只回顶一次
  scrollToSpy.mockClear();
  fireEvent.click(screen.getByLabelText("书架"), { detail: 1 });
  fireEvent.click(screen.getByLabelText("书架"), { detail: 2 });
  fireEvent.doubleClick(screen.getByLabelText("书架"));
  expect(scrollToSpy).toHaveBeenCalledTimes(1);
  expect(scrollToSpy).toHaveBeenCalledWith({ top: 0, behavior: "smooth" });

  view.unmount();
});

it("T-P3-033-r2 C2：收藏横滑与点击标签具备一致方向过渡、指示器同步且不新增返回栈", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 844);
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(principal);
      if (path.includes("/collections"))
        return json({
          items: [{ id: 1, name: "合成合集甲", previewCovers: [] }],
        });
      if (path.includes("/series"))
        return json({
          items: [{ seriesId: 2, name: "合成系列乙", workCount: 3 }],
        });
      if (path.includes("/favorites"))
        return json({
          groupedByWork: true,
          workCount: 0,
          favoriteCount: 0,
          groups: [],
        });
      return json({ items: [card], total: 1 });
    }),
  );

  const view = render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("收藏"));
  await screen.findByText("合成合集甲");

  const bar = view.container.querySelector<HTMLElement>(".segments.favorites")!;
  const indicator = bar.querySelector<HTMLElement>(".segmentIndicator")!;
  expect(indicator).toBeTruthy();
  expect(indicator.getAttribute("aria-hidden")).toBe("true");
  expect(bar.style.getPropertyValue("--segment-index")).toBe("0");

  const getPane = () =>
    view.container.querySelector<HTMLElement>(".favoritesSegmentPane")!;
  expect(getPane().dataset.transition).toBeUndefined();

  const area = view.container.querySelector<HTMLElement>(
    ".favoritesSwipeArea",
  )!;
  const swipe = (fromX: number, toX: number) => {
    const t0 = [
      {
        identifier: 1,
        clientX: fromX,
        clientY: 220,
        pageX: fromX,
        pageY: 220,
        target: area,
      },
    ];
    const t1 = [
      {
        identifier: 1,
        clientX: toX,
        clientY: 222,
        pageX: toX,
        pageY: 222,
        target: area,
      },
    ];
    fireEvent.touchStart(area, { touches: t0 });
    fireEvent.touchMove(area, { touches: t1 });
    fireEvent.touchEnd(area, { touches: [], changedTouches: t1 });
  };

  // 左滑：合集(0) -> 系列(1)
  swipe(280, 140);
  await screen.findByText("合成系列乙");
  expect(bar.style.getPropertyValue("--segment-index")).toBe("1");
  expect(getPane().dataset.transition).toBe("forward");
  expect(view.container.querySelectorAll(".favoritesSegmentPane").length).toBe(
    1,
  );

  // 左滑：系列(1) -> 书签(2)
  swipe(280, 140);
  await screen.findByText("暂无单页收藏");
  expect(bar.style.getPropertyValue("--segment-index")).toBe("2");
  expect(getPane().dataset.transition).toBe("forward");
  expect(view.container.querySelector(".catalog")).toBeNull();

  // 末段左滑越界不切段、不产生空白
  const paneBeforeBoundary = getPane();
  swipe(280, 140);
  expect(bar.style.getPropertyValue("--segment-index")).toBe("2");
  expect(getPane()).toBe(paneBeforeBoundary);

  // 右滑：书签(2) -> 系列(1)
  swipe(120, 260);
  await screen.findByText("合成系列乙");
  expect(bar.style.getPropertyValue("--segment-index")).toBe("1");
  expect(getPane().dataset.transition).toBe("backward");

  // 点击顶部标签：系列(1) -> 合集(0)（向后）与 合集(0) -> 书签(2)（向前）
  fireEvent.click(within(bar).getByRole("button", { name: "合集" }));
  await screen.findByText("合成合集甲");
  expect(bar.style.getPropertyValue("--segment-index")).toBe("0");
  expect(getPane().dataset.transition).toBe("backward");

  fireEvent.click(within(bar).getByRole("button", { name: "书签" }));
  await screen.findByText("暂无单页收藏");
  expect(bar.style.getPropertyValue("--segment-index")).toBe("2");
  expect(getPane().dataset.transition).toBe("forward");

  // 多次横滑与点击不新增返回栈：一次返回即回到书架
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  expect(screen.getByText(card.title).closest("main")?.hidden).toBe(false);
  view.unmount();
});

it("T-P3-033-r2 D1：列表模式双指缩放单列不变、独立与内外屏持久化、不误点卡片不跳顶", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 844);
  const { Wrapper, api } = fixture();
  const detail = vi.fn();
  const sampleBooks = Array.from({ length: 6 }, (_, i) => ({
    ...card,
    workId: i + 1,
    editionId: i + 1,
    title: `合成列表作品 ${i + 1}`,
    pageCount: 120 + i,
    rating: i % 2 === 0 ? 9 : null,
    progress: { page: 10 + i, pageCount: 120 + i, updatedAt: 1 },
  }));
  vi.spyOn(api, "listWorks").mockResolvedValue({
    items: sampleBooks,
    total: sampleBooks.length,
  });

  const { container } = render(
    <Wrapper>
      <main>
        <LibraryView initial={{}} clear={vi.fn()} detail={detail} />
      </main>
    </Wrapper>,
  );
  await screen.findByText("合成列表作品 1");

  // 图墙先缩放到 4 列（外屏）
  const wall = container.querySelector<HTMLElement>(".wall")!;
  pinch(wall, 160, 100);
  pinch(wall, 160, 100);
  expect(wall.style.gridTemplateColumns).toContain("repeat(4");

  // 切到列表模式并滚动到 420px
  fireEvent.click(screen.getByLabelText("列表"));
  const main = container.querySelector<HTMLElement>("main")!;
  main.scrollTop = 420;
  const rows = () => container.querySelector<HTMLElement>(".rows")!;
  const pinchArea = () =>
    container.querySelector<HTMLElement>(".shelfPinchArea")!;
  expect(rows().dataset.listSize).toBe("1");
  expect(container.querySelector(".wall")).toBeNull();

  // 在列表空白区域两指张开放大（1 -> 2 -> 3，且确认 touchmove 调用 preventDefault）
  const startEv = new Event("touchstart", { bubbles: true, cancelable: true });
  Object.defineProperty(startEv, "touches", {
    value: [
      { identifier: 1, clientX: 80, clientY: 500, target: pinchArea() },
      { identifier: 2, clientX: 180, clientY: 500, target: pinchArea() },
    ],
  });
  fireEvent(pinchArea(), startEv);

  const move1 = new Event("touchmove", { bubbles: true, cancelable: true });
  Object.defineProperty(move1, "touches", {
    value: [
      { identifier: 1, clientX: 70, clientY: 500, target: pinchArea() },
      { identifier: 2, clientX: 192, clientY: 500, target: pinchArea() },
    ],
  });
  fireEvent(pinchArea(), move1);
  expect(move1.defaultPrevented).toBe(true);
  expect(rows().dataset.listSize).toBe("2");

  const move2 = new Event("touchmove", { bubbles: true, cancelable: true });
  Object.defineProperty(move2, "touches", {
    value: [
      { identifier: 1, clientX: 55, clientY: 500, target: pinchArea() },
      { identifier: 2, clientX: 205, clientY: 500, target: pinchArea() },
    ],
  });
  fireEvent(pinchArea(), move2);
  expect(rows().dataset.listSize).toBe("3");

  const endEv = new Event("touchend", { bubbles: true, cancelable: true });
  Object.defineProperty(endEv, "touches", { value: [] });
  fireEvent(pinchArea(), endEv);

  // 残余 click 不误开详情，滚动位置不跳顶，文字与进度评分完整保留
  fireEvent.click(screen.getByText("合成列表作品 1"));
  expect(detail).not.toHaveBeenCalled();
  expect(main.scrollTop).toBe(420);
  expect(rows().textContent).toContain("120 页");
  expect(rows().textContent).toContain("读至 11 页");
  expect(localStorage.getItem("mobile.listSize.view.shelf.outer")).toBe("3");
  expect(localStorage.getItem("mobile.columns.view.shelf.outer")).toBe("4");

  // 切回宫格仍为 4 列，再切回列表仍为 3 档
  fireEvent.click(screen.getByLabelText("宫格"));
  expect(
    container.querySelector<HTMLElement>(".wall")!.style.gridTemplateColumns,
  ).toContain("repeat(4");
  fireEvent.click(screen.getByLabelText("列表"));
  expect(rows().dataset.listSize).toBe("3");

  // 折叠展开至内屏：读取独立内屏列表档位（默认 1），捏合缩小到 0 且不影响外屏
  vi.stubGlobal("innerWidth", 840);
  vi.stubGlobal("innerHeight", 970);
  act(() => {
    fireEvent.resize(window);
  });
  expect(rows().dataset.listSize).toBe("1");
  pinch(rows(), 160, 130);
  expect(rows().dataset.listSize).toBe("0");
  expect(localStorage.getItem("mobile.listSize.view.shelf.inner")).toBe("0");
  expect(localStorage.getItem("mobile.listSize.view.shelf.outer")).toBe("3");

  // 合屏回到外屏恢复 3 档
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 844);
  act(() => {
    fireEvent.resize(window);
  });
  expect(rows().dataset.listSize).toBe("3");
});

it("T-P3-033-r2 D1：收藏三区与系列详情全内容区双指起手、跨书签分组缩放、无双层重复触发且不干扰横滑与搜索", async () => {
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("innerHeight", 844);
  const previewCovers = [{ editionId: 1, coverRev: null }];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string) => {
      if (path.endsWith("/me")) return json(server);
      if (path.includes("/collections")) {
        return json({
          items: [
            { id: 1, name: "合成合集一", previewCovers },
            { id: 2, name: "合成合集二", previewCovers },
          ],
        });
      }
      if (path.includes("/series")) {
        return json({
          items: [
            { seriesId: 10, name: "合成系列一", workCount: 2, previewCovers },
          ],
        });
      }
      if (path.includes("/favorites")) {
        return json({
          groupedByWork: true,
          workCount: 2,
          favoriteCount: 2,
          groups: [
            {
              workId: 101,
              count: 1,
              items: [
                {
                  ...card,
                  id: 1001,
                  workId: 101,
                  editionId: 101,
                  title: "合成书签作品甲",
                  pageIndex: 0,
                },
              ],
            },
            {
              workId: 102,
              count: 1,
              items: [
                {
                  ...card,
                  id: 1002,
                  workId: 102,
                  editionId: 102,
                  title: "合成书签作品乙",
                  pageIndex: 1,
                },
              ],
            },
          ],
        });
      }
      if (path.includes("seriesId=10")) {
        return json({
          seriesOrdinals: true,
          items: [
            { ...card, workId: 201, editionId: 201, title: "卷一", ordinal: 1 },
            { ...card, workId: 202, editionId: 202, title: "卷二", ordinal: 2 },
          ],
          total: 2,
        });
      }
      return json({ items: [card], total: 1 });
    }),
  );

  const view = render(<App />);
  await screen.findByText(card.title);
  fireEvent.click(screen.getByLabelText("收藏"));
  await screen.findByText("合成合集一");

  const activeMain = () =>
    view.container.querySelector<HTMLElement>("main:not([hidden])")!;
  activeMain().scrollTop = 180;

  // 1) 合集：在 .catalog 空白区域双指捏合（默认 3 -> 4），且搜索框/工具栏排除
  const catalog = () => activeMain().querySelector<HTMLElement>(".catalog")!;
  const wall = () => activeMain().querySelector<HTMLElement>(".wall")!;
  expect(wall().style.gridTemplateColumns).toContain("repeat(3");

  const searchInput =
    activeMain().querySelector<HTMLElement>(".searchField input")!;
  pinch(searchInput, 160, 100);
  expect(wall().style.gridTemplateColumns).toContain("repeat(3");

  pinch(catalog(), 160, 100);
  expect(wall().style.gridTemplateColumns).toContain("repeat(4");
  expect(activeMain().scrollTop).toBe(180);
  // 残余 click 不误开合集，也未切段
  fireEvent.click(screen.getByText("合成合集一"));
  expect(screen.getByText("合集").getAttribute("aria-pressed")).toBe("true");
  expect(screen.queryByText("合成合集一")).toBeTruthy();

  // 2) 系列及系列详情：空白区均可双指缩放
  let now = Date.now();
  vi.spyOn(Date, "now").mockImplementation(() => now);
  fireEvent.click(screen.getByText("系列"));
  await screen.findByText("合成系列一");
  expect(wall().style.gridTemplateColumns).toContain("repeat(3");
  pinch(catalog(), 100, 160);
  expect(wall().style.gridTemplateColumns).toContain("repeat(2");

  // 超过短时防误点窗口后进入系列详情，在 .seriesPinchArea 空白区缩放卷列表
  now += 170;
  fireEvent.pointerDown(screen.getByText("合成系列一"));
  fireEvent.click(screen.getByText("合成系列一"));
  await screen.findByText("卷一");
  const seriesArea =
    activeMain().querySelector<HTMLElement>(".seriesPinchArea")!;
  expect(wall().style.gridTemplateColumns).toContain("repeat(3");
  pinch(seriesArea, 160, 100);
  expect(wall().style.gridTemplateColumns).toContain("repeat(4");
  fireEvent.click(screen.getByLabelText("返回系列"));
  await screen.findByText("合成系列一");

  // 3) 书签（两分组）：跨书签分组两指起手缩放 + 单层不重复触发 + 第二指按下取消横滑
  fireEvent.click(screen.getByText("书签"));
  await screen.findByText("合成书签作品甲");
  const walls = () =>
    Array.from(activeMain().querySelectorAll<HTMLElement>(".favGroup .wall"));
  expect(walls()).toHaveLength(2);
  expect(walls()[0].style.gridTemplateColumns).toContain("repeat(2");
  expect(walls()[1].style.gridTemplateColumns).toContain("repeat(2");

  const card1 = screen.getByText("第 1 页").closest("button")!;
  const card2 = screen.getByText("第 2 页").closest("button")!;
  const favArea = activeMain().querySelector<HTMLElement>(
    ".favoritesPinchArea",
  )!;

  // 先单指开始向右横滑，随后第二指落在第二组卡片上转为跨组双指捏合：
  // 横滑立即让出（不切回「系列」），两个分组同步 2 -> 3（仅 1 档，绝无双层重复触发）
  const t1Start = new Event("touchstart", { bubbles: true, cancelable: true });
  Object.defineProperty(t1Start, "touches", {
    value: [{ identifier: 1, clientX: 120, clientY: 180, target: card1 }],
  });
  fireEvent(card1, t1Start);

  const t1Move = new Event("touchmove", { bubbles: true, cancelable: true });
  Object.defineProperty(t1Move, "touches", {
    value: [{ identifier: 1, clientX: 160, clientY: 180, target: card1 }],
  });
  fireEvent(card1, t1Move);

  const crossStart = new Event("touchstart", {
    bubbles: true,
    cancelable: true,
  });
  Object.defineProperty(crossStart, "touches", {
    value: [
      { identifier: 1, clientX: 160, clientY: 180, target: card1 },
      { identifier: 2, clientX: 160, clientY: 360, target: card2 },
    ],
  });
  fireEvent(card2, crossStart);

  const crossMove = new Event("touchmove", { bubbles: true, cancelable: true });
  Object.defineProperty(crossMove, "touches", {
    value: [
      { identifier: 1, clientX: 160, clientY: 200, target: card1 },
      { identifier: 2, clientX: 160, clientY: 330, target: card2 },
    ],
  });
  fireEvent(card2, crossMove);
  expect(crossMove.defaultPrevented).toBe(true);

  const crossEnd = new Event("touchend", { bubbles: true, cancelable: true });
  Object.defineProperty(crossEnd, "touches", { value: [] });
  Object.defineProperty(crossEnd, "changedTouches", {
    value: [{ identifier: 1, clientX: 240, clientY: 200, target: card1 }],
  });
  fireEvent(card2, crossEnd);

  // 两个分组均只变化 1 档（2 -> 3），未切错段，残余 click 不打开阅读器
  expect(walls()[0].style.gridTemplateColumns).toContain("repeat(3");
  expect(walls()[1].style.gridTemplateColumns).toContain("repeat(3");
  expect(screen.getByText("书签").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(card1);
  expect(view.container.querySelector(".viewer")).toBeNull();

  // 在书签内层 .wall 上再次捏合也只触发 1 档（3 -> 4），确认无内外双层重复触发
  pinch(walls()[0], 160, 100);
  expect(walls()[0].style.gridTemplateColumns).toContain("repeat(4");
  expect(walls()[1].style.gridTemplateColumns).toContain("repeat(4");

  // 在书签空白区张开放大（4 -> 3）
  pinch(favArea, 100, 160);
  expect(walls()[0].style.gridTemplateColumns).toContain("repeat(3");
  expect(walls()[1].style.gridTemplateColumns).toContain("repeat(3");

  // touchcancel 后干净复位，紧接着正常单指右滑可切回「系列」
  const cancelStart = new Event("touchstart", {
    bubbles: true,
    cancelable: true,
  });
  Object.defineProperty(cancelStart, "touches", {
    value: [
      { identifier: 1, clientX: 100, clientY: 300, target: favArea },
      { identifier: 2, clientX: 200, clientY: 300, target: favArea },
    ],
  });
  fireEvent(favArea, cancelStart);
  const cancelEv = new Event("touchcancel", {
    bubbles: true,
    cancelable: true,
  });
  Object.defineProperty(cancelEv, "touches", { value: [] });
  fireEvent(favArea, cancelEv);

  const swipeArea = activeMain().querySelector<HTMLElement>(
    ".favoritesSwipeArea",
  )!;
  fireEvent.touchStart(swipeArea, {
    touches: [{ identifier: 9, clientX: 100, clientY: 260, target: swipeArea }],
  });
  fireEvent.touchMove(swipeArea, {
    touches: [{ identifier: 9, clientX: 240, clientY: 262, target: swipeArea }],
  });
  fireEvent.touchEnd(swipeArea, {
    touches: [],
    changedTouches: [
      { identifier: 9, clientX: 240, clientY: 262, target: swipeArea },
    ],
  });
  await screen.findByText("合成系列一");
  expect(screen.getByText("系列").getAttribute("aria-pressed")).toBe("true");
  view.unmount();
});

it("T-P3-033-r2 E1：书架更多菜单刷新置顶、单行短文案、无选中勾，保留说明与权限降级", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  vi.spyOn(api, "listWorks").mockResolvedValue({ items: [card], total: 1 });
  const triggerRefresh = vi
    .spyOn(api, "triggerLibraryRefresh")
    .mockRejectedValueOnce(
      new ApiError(501, "not_implemented", "旧服务不支持", 0),
    );

  // 1) 管理员 + 主书架支持扫描：刷新位于第一项（完整标题之前），短文案「刷新」，无 aria-pressed / 选中勾
  const adminView = render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const items = Array.from(
    document.querySelectorAll<HTMLButtonElement>(
      ".moreItems [role='menuitem']",
    ),
  );
  expect(items.map((b) => b.textContent?.trim())).toEqual([
    "刷新",
    "完整标题",
    "多选",
    "片假名注音",
  ]);
  const refreshBtn = items[0];
  expect(refreshBtn.getAttribute("aria-pressed")).toBeNull();
  expect(refreshBtn.querySelector('svg[data-icon="refresh"]')).toBeTruthy();
  expect(refreshBtn.querySelector('svg[data-icon="checkSharp"]')).toBeNull();
  expect(refreshBtn.getAttribute("title")).toContain("扫描");
  expect(refreshBtn.getAttribute("aria-description")).toContain("扫描");

  // 点击刷新触发 501 降级，菜单自动收起并弹出横幅反馈
  fireEvent.click(refreshBtn);
  expect(screen.queryByRole("menu", { name: "更多" })).toBeNull();
  expect(triggerRefresh).toHaveBeenCalledTimes(1);
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain("刷新成功"),
  );
  adminView.unmount();

  // 2) 访客账号：刷新仍在第一项，文案为「刷新列表」，无选中勾且不显示多选
  const readerView = render(
    <Wrapper identity={{ role: "reader", userId: 2 }}>
      <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText(card.title);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const readerItems = Array.from(
    document.querySelectorAll<HTMLButtonElement>(
      ".moreItems [role='menuitem']",
    ),
  );
  expect(readerItems.map((b) => b.textContent?.trim())).toEqual([
    "刷新列表",
    "完整标题",
    "片假名注音",
  ]);
  expect(readerItems[0].getAttribute("aria-pressed")).toBeNull();
  expect(
    readerItems[0].querySelector('svg[data-icon="checkSharp"]'),
  ).toBeNull();
  readerView.unmount();
});

it("T-P3-033-r2 E2：主书架下拉刷新复用并发锁与切出复位，合集与标签子页仅刷新当前查询不触发全库扫描", async () => {
  const pullDown = (el: Element, target: Element, endY = 260) => {
    const start = new Event("touchstart", { bubbles: true, cancelable: true });
    Object.defineProperty(start, "touches", {
      value: [{ identifier: 1, clientX: 120, clientY: 100, target }],
    });
    fireEvent(el, start);

    const move = new Event("touchmove", { bubbles: true, cancelable: true });
    Object.defineProperty(move, "touches", {
      value: [{ identifier: 1, clientX: 122, clientY: endY, target }],
    });
    fireEvent(el, move);

    const end = new Event("touchend", { bubbles: true, cancelable: true });
    Object.defineProperty(end, "touches", { value: [] });
    Object.defineProperty(end, "changedTouches", {
      value: [{ identifier: 1, clientX: 122, clientY: endY, target }],
    });
    fireEvent(el, end);
  };

  // 1) 主书架（网格 + 空列表）：下拉达阈值复用 useLibraryRefresh 与并发锁，切出返回复位
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  let items: (typeof card)[] = [];
  const listWorks = vi.spyOn(api, "listWorks").mockImplementation(async () => ({
    items,
    total: items.length,
  }));
  let resolveScan!: (
    v: Awaited<ReturnType<typeof api.triggerLibraryRefresh>>,
  ) => void;
  const triggerRefresh = vi
    .spyOn(api, "triggerLibraryRefresh")
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveScan = resolve;
        }),
    )
    .mockResolvedValue({
      state: "done",
      jobIds: [61],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 1,
      totalJobs: 1,
      failedJobs: 0,
    });

  const renderMainShelf = (hidden = false) => (
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <main data-testid="shelf-main">
        <LibraryView
          initial={{}}
          hidden={hidden}
          clear={vi.fn()}
          detail={vi.fn()}
        />
      </main>
    </Wrapper>
  );
  const mainView = render(renderMainShelf(false));
  await screen.findByText("暂无作品");
  const mainEl = screen.getByTestId("shelf-main");
  const pinchArea = mainEl.querySelector<HTMLElement>(".shelfPinchArea")!;

  // 非顶部不触发
  mainEl.scrollTop = 64;
  pullDown(pinchArea, pinchArea, 260);
  expect(triggerRefresh).not.toHaveBeenCalled();
  mainEl.scrollTop = 0;

  // 空列表顶部下拉达阈值触发扫描
  pullDown(pinchArea, pinchArea, 260);
  expect(triggerRefresh).toHaveBeenCalledTimes(1);
  expect(
    pinchArea.querySelector(".pullRefresh")?.getAttribute("data-state"),
  ).toBe("refreshing");

  // 扫描中再次下拉或点菜单均被并发锁拦截，不重复入队
  pullDown(pinchArea, pinchArea, 260);
  expect(triggerRefresh).toHaveBeenCalledTimes(1);

  // 切出后台再返回：复位指示器与锁，可再次拉动并正常完成
  mainView.rerender(renderMainShelf(true));
  mainView.rerender(renderMainShelf(false));
  expect(
    pinchArea.querySelector(".pullRefresh")?.getAttribute("data-state"),
  ).toBe("idle");

  items = [card];
  pullDown(pinchArea, pinchArea, 260);
  await screen.findByText(card.title);
  expect(triggerRefresh).toHaveBeenCalledTimes(2);
  await waitFor(() =>
    expect(
      pinchArea.querySelector(".pullRefresh")?.getAttribute("data-state"),
    ).toBe("idle"),
  );
  // 清理挂起 promise
  resolveScan({
    state: "done",
    jobIds: [60],
    deduped: false,
    rootsTotal: 1,
    rootsOnline: 1,
    rootsOffline: 0,
    completedJobs: 1,
    totalJobs: 1,
    failedJobs: 0,
  });
  mainView.unmount();

  // 2) 合集作品页（collectionId != null）与标签过滤子页（includeTags）：管理员下拉/菜单均只刷新当前查询，绝不调用 triggerLibraryRefresh
  for (const initial of [
    { collectionId: 4, label: "合成合集" },
    { includeTags: [23], label: "合成标签" },
  ]) {
    const subTrigger = vi.spyOn(api, "triggerLibraryRefresh");
    subTrigger.mockClear();
    const callsBefore = listWorks.mock.calls.length;
    const subView = render(
      <Wrapper identity={{ role: "admin", userId: 1 }}>
        <main>
          <LibraryView initial={initial} clear={vi.fn()} detail={vi.fn()} />
        </main>
      </Wrapper>,
    );
    await screen.findByText(card.title);
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    const firstItem = document.querySelector<HTMLButtonElement>(
      ".moreItems [role='menuitem']",
    )!;
    expect(firstItem.textContent?.trim()).toBe("刷新列表");
    fireEvent.click(firstItem);
    await waitFor(() =>
      expect(listWorks.mock.calls.length).toBeGreaterThan(callsBefore + 1),
    );
    expect(subTrigger).not.toHaveBeenCalled();

    // 查询已发出时菜单刷新仍可能持锁，等本次成功反馈后才开始下一次手势。
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain("刷新成功"),
    );
    const callsBeforePull = listWorks.mock.calls.length;
    const subArea =
      subView.container.querySelector<HTMLElement>(".shelfPinchArea")!;
    pullDown(subArea, subArea, 260);
    await waitFor(() =>
      expect(listWorks.mock.calls.length).toBeGreaterThan(callsBeforePull),
    );
    expect(subTrigger).not.toHaveBeenCalled();
    subView.unmount();
  }
});

it("T-P3-033-r2 E2 返修：主书架勾选包含标签与搜索词仍支持全库扫描，标签子书架移除入口标签仍仅局部刷新", async () => {
  const pullDown = (el: Element, target: Element, endY = 260) => {
    const start = new Event("touchstart", { bubbles: true, cancelable: true });
    Object.defineProperty(start, "touches", {
      value: [{ identifier: 1, clientX: 120, clientY: 100, target }],
    });
    fireEvent(el, start);

    const move = new Event("touchmove", { bubbles: true, cancelable: true });
    Object.defineProperty(move, "touches", {
      value: [{ identifier: 1, clientX: 122, clientY: endY, target }],
    });
    fireEvent(el, move);

    const end = new Event("touchend", { bubbles: true, cancelable: true });
    Object.defineProperty(end, "touches", { value: [] });
    Object.defineProperty(end, "changedTouches", {
      value: [{ identifier: 1, clientX: 122, clientY: endY, target }],
    });
    fireEvent(el, end);
  };

  // 1) 主书架（initial = {}）：筛选抽屉勾选包含标签并叠加搜索词后，菜单与下拉仍显示「刷新」并触发全库扫描，完成后按当前筛选刷新
  const mainFixture = fixture();
  vi.spyOn(mainFixture.api, "supportsLibraryRefresh").mockReturnValue(true);
  vi.spyOn(mainFixture.api, "getFacets").mockResolvedValue({
    tags: [{ id: 11, namespace: "language", name: "合成标签甲", count: 2 }],
    ratings: [],
  });
  vi.spyOn(mainFixture.api, "listTags").mockResolvedValue({
    items: [
      { id: 11, namespace: "language", name: "合成标签甲", workCount: 2 },
    ],
  });
  const mainListWorks = vi
    .spyOn(mainFixture.api, "listWorks")
    .mockResolvedValue({ items: [card], total: 1 });
  const mainTriggerRefresh = vi
    .spyOn(mainFixture.api, "triggerLibraryRefresh")
    .mockResolvedValue({
      state: "done",
      jobIds: [71],
      deduped: false,
      rootsTotal: 1,
      rootsOnline: 1,
      rootsOffline: 0,
      completedJobs: 1,
      totalJobs: 1,
      failedJobs: 0,
    });

  const mainView = render(
    <mainFixture.Wrapper identity={{ role: "admin", userId: 1 }}>
      <main>
        <LibraryView initial={{}} clear={vi.fn()} detail={vi.fn()} />
      </main>
    </mainFixture.Wrapper>,
  );
  await screen.findByText(card.title);

  // 打开筛选抽屉，勾选「包含标签」并应用
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  const tagRow = (await screen.findByText(/合成标签甲 · 2/)).closest(
    ".tagRow",
  ) as HTMLElement;
  fireEvent.click(within(tagRow).getByText("包含"));
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() =>
    expect(mainListWorks).toHaveBeenLastCalledWith(
      expect.objectContaining({ includeTags: [11] }),
      expect.any(AbortSignal),
    ),
  );

  // 叠加搜索词
  fireEvent.change(screen.getByLabelText("搜索作品"), {
    target: { value: "合成词" },
  });
  await waitFor(() =>
    expect(mainListWorks).toHaveBeenLastCalledWith(
      expect.objectContaining({ includeTags: [11], q: "合成词" }),
      expect.any(AbortSignal),
    ),
  );

  // 更多菜单第一项仍显示「刷新」，点击触发 POST /api/v1/library/refresh，并按当前筛选刷新列表
  const mainCallsBeforeMenu = mainListWorks.mock.calls.length;
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const mainFirstItem = document.querySelector<HTMLButtonElement>(
    ".moreItems [role='menuitem']",
  )!;
  expect(mainFirstItem.textContent?.trim()).toBe("刷新");
  fireEvent.click(mainFirstItem);
  await waitFor(() => expect(mainTriggerRefresh).toHaveBeenCalledTimes(1));
  await waitFor(() =>
    expect(mainListWorks.mock.calls.length).toBeGreaterThan(
      mainCallsBeforeMenu,
    ),
  );
  expect(mainListWorks).toHaveBeenLastCalledWith(
    expect.objectContaining({ includeTags: [11], q: "合成词" }),
    expect.any(AbortSignal),
  );

  // 下拉刷新同样触发全库扫描，并在完成后按当前筛选刷新列表
  await waitFor(() =>
    expect(document.querySelector("dialog[open]")).toBeNull(),
  );
  const mainArea =
    mainView.container.querySelector<HTMLElement>(".shelfPinchArea")!;
  await waitFor(() =>
    expect(
      mainArea.querySelector(".pullRefresh")?.getAttribute("data-state"),
    ).toBe("idle"),
  );
  const mainCallsBeforePull = mainListWorks.mock.calls.length;
  pullDown(mainArea, mainArea, 260);
  await waitFor(() => expect(mainTriggerRefresh).toHaveBeenCalledTimes(2));
  await waitFor(() =>
    expect(mainListWorks.mock.calls.length).toBeGreaterThan(
      mainCallsBeforePull,
    ),
  );
  expect(mainListWorks).toHaveBeenLastCalledWith(
    expect.objectContaining({ includeTags: [11], q: "合成词" }),
    expect.any(AbortSignal),
  );
  mainView.unmount();

  // 2) 标签子书架（initial = { includeTags: [23], label: "合成标签乙" }）：即使在筛选抽屉移除入口标签，仍保持局部刷新（「刷新列表」），绝不触发全库扫描
  const tagFixture = fixture();
  vi.spyOn(tagFixture.api, "supportsLibraryRefresh").mockReturnValue(true);
  vi.spyOn(tagFixture.api, "getFacets").mockResolvedValue({
    tags: [{ id: 23, namespace: "theme", name: "合成标签乙", count: 1 }],
    ratings: [],
  });
  vi.spyOn(tagFixture.api, "listTags").mockResolvedValue({
    items: [{ id: 23, namespace: "theme", name: "合成标签乙", workCount: 1 }],
  });
  const tagListWorks = vi
    .spyOn(tagFixture.api, "listWorks")
    .mockResolvedValue({ items: [card], total: 1 });
  const tagTriggerRefresh = vi.spyOn(tagFixture.api, "triggerLibraryRefresh");

  const tagView = render(
    <tagFixture.Wrapper identity={{ role: "admin", userId: 1 }}>
      <main>
        <LibraryView
          initial={{ includeTags: [23], label: "合成标签乙" }}
          clear={vi.fn()}
          detail={vi.fn()}
        />
      </main>
    </tagFixture.Wrapper>,
  );
  await screen.findByText(card.title);

  // 打开筛选抽屉，移除入口标签并应用
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  const activeGroup = screen.getByRole("group", { name: "已选条件" });
  fireEvent.click(
    within(activeGroup).getByRole("button", {
      name: "移除条件 包含：合成标签乙",
    }),
  );
  fireEvent.click(screen.getByText("应用"));
  await waitFor(() => {
    const lastQuery = tagListWorks.mock.calls.at(-1)?.[0];
    expect(lastQuery?.includeTags).toBeUndefined();
  });
  await waitFor(() =>
    expect(document.querySelector("dialog[open]")).toBeNull(),
  );

  // 菜单第一项仍为「刷新列表」，点击仅局部刷新，不触发 triggerLibraryRefresh
  const tagCallsBeforeMenu = tagListWorks.mock.calls.length;
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const tagFirstItem = document.querySelector<HTMLButtonElement>(
    ".moreItems [role='menuitem']",
  )!;
  expect(tagFirstItem.textContent?.trim()).toBe("刷新列表");
  fireEvent.click(tagFirstItem);
  await waitFor(() =>
    expect(tagListWorks.mock.calls.length).toBeGreaterThan(tagCallsBeforeMenu),
  );
  expect(tagTriggerRefresh).not.toHaveBeenCalled();

  // 下拉同样仅局部刷新，不触发 triggerLibraryRefresh
  const tagArea =
    tagView.container.querySelector<HTMLElement>(".shelfPinchArea")!;
  await waitFor(() =>
    expect(
      tagArea.querySelector(".pullRefresh")?.getAttribute("data-state"),
    ).toBe("idle"),
  );
  const tagCallsBeforePull = tagListWorks.mock.calls.length;
  pullDown(tagArea, tagArea, 260);
  await waitFor(() =>
    expect(tagListWorks.mock.calls.length).toBeGreaterThan(tagCallsBeforePull),
  );
  expect(tagTriggerRefresh).not.toHaveBeenCalled();
  tagView.unmount();
});

it("T-P3-033-r2 E3：作者作品页对齐书架工具栏、网格/列表与双指缩放、更多菜单、多选刷新及局部下拉刷新", async () => {
  const { Wrapper, api } = fixture();
  vi.spyOn(api, "supportsLibraryRefresh").mockReturnValue(true);
  const triggerRefresh = vi.spyOn(api, "triggerLibraryRefresh");
  const books = [
    { ...card, workId: 101, editionId: 101, title: "[合成] 作者作甲" },
    { ...card, workId: 102, editionId: 102, title: "[合成] 作者作乙" },
  ];
  let currentBooks = books;
  const listWorks = vi.spyOn(api, "listWorks").mockImplementation(async () => ({
    items: currentBooks,
    total: currentBooks.length,
  }));
  const assignSeries = vi
    .spyOn(api, "assignSeries")
    .mockResolvedValue({ seriesId: 9, name: "作者系列", assigned: 1 });
  vi.spyOn(api, "listSeries").mockResolvedValue({ items: [] });

  const view = render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <main>
        <AuthorView name="合成作者" id={99} back={vi.fn()} detail={vi.fn()} />
      </main>
    </Wrapper>,
  );
  await screen.findByText("作者作甲");

  // 1) 保留返回、作者名、作品数；移除旧版独立净化图标按钮；工具栏复用 .actions 对齐书架
  expect(screen.getByRole("button", { name: "返回作品详情" })).toBeTruthy();
  expect(screen.getByRole("heading", { name: "合成作者" })).toBeTruthy();
  expect(view.container.querySelector(".authorPage small")?.textContent).toBe(
    "共 2 本",
  );
  expect(
    view.container.querySelector(".authorPage .tools > .actions"),
  ).toBeTruthy();
  expect(
    view.container.querySelector(
      '.authorPage .tools button[aria-label="完整标题"]',
    ),
  ).toBeNull();

  // 2) 切换列表模式并支持 4 档列表双指缩放
  fireEvent.click(screen.getByRole("button", { name: "列表" }));
  const rows = view.container.querySelector<HTMLElement>(".rows")!;
  expect(rows).toBeTruthy();
  expect(rows.dataset.listSize).toBe("1");
  const pinchArea =
    view.container.querySelector<HTMLElement>(".shelfPinchArea")!;
  const startEv = new Event("touchstart", { bubbles: true, cancelable: true });
  Object.defineProperty(startEv, "touches", {
    value: [
      { identifier: 1, clientX: 80, clientY: 220, target: rows },
      { identifier: 2, clientX: 160, clientY: 220, target: rows },
    ],
  });
  fireEvent(pinchArea, startEv);
  const moveEv = new Event("touchmove", { bubbles: true, cancelable: true });
  Object.defineProperty(moveEv, "touches", {
    value: [
      { identifier: 1, clientX: 80, clientY: 220, target: rows },
      { identifier: 2, clientX: 210, clientY: 220, target: rows },
    ],
  });
  fireEvent(pinchArea, moveEv);
  const endEv = new Event("touchend", { bubbles: true, cancelable: true });
  Object.defineProperty(endEv, "touches", { value: [] });
  fireEvent(pinchArea, endEv);
  expect(rows.dataset.listSize).toBe("2");

  // 3) 更多菜单：第一项「刷新列表」（仅刷作者查询，绝不触发全库扫描）+ 完整标题 + 多选 + 片假名注音
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const menuItems = Array.from(
    document.querySelectorAll<HTMLButtonElement>(
      ".moreItems [role='menuitem']",
    ),
  );
  expect(menuItems.map((b) => b.textContent?.trim())).toEqual([
    "刷新列表",
    "完整标题",
    "多选",
    "片假名注音",
  ]);
  const callsBeforeMenuRefresh = listWorks.mock.calls.length;
  fireEvent.click(menuItems[0]);
  await waitFor(() =>
    expect(listWorks.mock.calls.length).toBeGreaterThan(callsBeforeMenuRefresh),
  );
  expect(triggerRefresh).not.toHaveBeenCalled();
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
    includeTags: [99],
  });

  // 4) 多选归入系列触发当前作者列表刷新并保持 includeTags: [99]
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "多选" }));
  const firstAuthorCard = screen.getByText("作者作甲");
  fireEvent.pointerDown(firstAuthorCard);
  fireEvent.click(firstAuthorCard);
  fireEvent.click(screen.getByRole("button", { name: "归入系列" }));
  fireEvent.change(screen.getByLabelText("系列名"), {
    target: { value: "作者系列" },
  });
  const callsBeforeAssign = listWorks.mock.calls.length;
  currentBooks = [books[0]];
  fireEvent.click(screen.getByRole("button", { name: "确认归入系列" }));
  await waitFor(() =>
    expect(assignSeries).toHaveBeenCalledWith([101], "作者系列"),
  );
  await waitFor(() =>
    expect(listWorks.mock.calls.length).toBeGreaterThan(callsBeforeAssign),
  );
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
    includeTags: [99],
  });
  await screen.findByText("已归入 1 部");

  // 5) 作者页下拉刷新仅刷新当前作者查询，绝不触发 /library/refresh
  const callsBeforePull = listWorks.mock.calls.length;
  const pullStart = new Event("touchstart", {
    bubbles: true,
    cancelable: true,
  });
  Object.defineProperty(pullStart, "touches", {
    value: [{ identifier: 1, clientX: 120, clientY: 100, target: pinchArea }],
  });
  fireEvent(pinchArea, pullStart);
  const pullMove = new Event("touchmove", { bubbles: true, cancelable: true });
  Object.defineProperty(pullMove, "touches", {
    value: [{ identifier: 1, clientX: 120, clientY: 260, target: pinchArea }],
  });
  fireEvent(pinchArea, pullMove);
  const pullEnd = new Event("touchend", { bubbles: true, cancelable: true });
  Object.defineProperty(pullEnd, "touches", { value: [] });
  fireEvent(pinchArea, pullEnd);
  await waitFor(() =>
    expect(listWorks.mock.calls.length).toBeGreaterThan(callsBeforePull),
  );
  expect(triggerRefresh).not.toHaveBeenCalled();
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
    includeTags: [99],
  });

  // 6) 随机排序保留 randomSeed，并且通过 Navigation 详情返回后保留列表模式、排序、随机种子与 includeTags
  fireEvent.click(screen.getByRole("button", { name: "排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "随机" }));
  await waitFor(() =>
    expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
      includeTags: [99],
      sort: "random",
      randomSeed: expect.any(Number),
    }),
  );
  view.unmount();

  // 6b) 通过 Navigation 模拟作者页 -> 进详情 -> 返回，确认保留 list/sort/seed 与 includeTags
  const nav = new Navigation();
  nav.start(scope({ serverId: "author-return", role: "admin", userId: 1 }));
  nav.push({ tab: 0, author: { id: 99, name: "合成作者" } });
  const authorPage = nav.stack().at(-1)!;
  const navView = render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <Route.Provider value={{ nav, page: authorPage }}>
        <AuthorView name="合成作者" id={99} back={vi.fn()} detail={vi.fn()} />
      </Route.Provider>
    </Wrapper>,
  );
  await screen.findByText("作者作甲");
  fireEvent.click(screen.getByRole("button", { name: "列表" }));
  fireEvent.click(screen.getByRole("button", { name: "排序" }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "随机" }));
  await waitFor(() =>
    expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
      includeTags: [99],
      sort: "random",
      randomSeed: expect.any(Number),
    }),
  );
  const savedSeed = listWorks.mock.calls.at(-1)?.[0]?.randomSeed;
  navView.unmount();

  // 模拟从详情返回重新挂载 AuthorView（同 page 状态）
  const returnView = render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <Route.Provider value={{ nav, page: authorPage }}>
        <AuthorView name="合成作者" id={99} back={vi.fn()} detail={vi.fn()} />
      </Route.Provider>
    </Wrapper>,
  );
  await screen.findByText("作者作甲");
  expect(returnView.container.querySelector(".rows")).toBeTruthy();
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({
    includeTags: [99],
    sort: "random",
    randomSeed: savedSeed,
  });
  returnView.unmount();

  // 7) 访客在作者页看不到多选
  const readerAuthor = render(
    <Wrapper identity={{ role: "reader", userId: 2 }}>
      <AuthorView name="合成作者" id={99} back={vi.fn()} detail={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByText("作者作甲");
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  expect(screen.queryByRole("menuitem", { name: "多选" })).toBeNull();
  expect(screen.getByRole("menuitem", { name: "刷新列表" })).toBeTruthy();
  readerAuthor.unmount();
});

it("T-P3-033-r2 E3：系列卷列表保留卷号排序与编辑权限，并支持更多菜单置顶刷新列表", async () => {
  const { Wrapper, api } = fixture();
  const listWorks = vi.spyOn(api, "listWorks").mockResolvedValue({
    items: [
      { ...card, workId: 1, editionId: 1, title: "第一卷", ordinal: 1 },
      { ...card, workId: 2, editionId: 2, title: "第二卷", ordinal: 2 },
    ],
    total: 2,
    seriesOrdinals: true,
  });
  const selected = { seriesId: 7, name: "合成系列", workCount: 2 };
  render(
    <Wrapper identity={{ role: "admin", userId: 1 }}>
      <CollectionsView
        choose={vi.fn()}
        selected={selected}
        select={vi.fn()}
        detail={vi.fn()}
        segment={1}
        change={vi.fn()}
      />
    </Wrapper>,
  );
  await screen.findByText("第 1 卷");
  expect(screen.getByRole("button", { name: "重命名系列" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "更换封面" })).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  const items = Array.from(
    document.querySelectorAll<HTMLButtonElement>(
      ".moreItems [role='menuitem']",
    ),
  );
  expect(items.map((b) => b.textContent?.trim())).toEqual([
    "刷新列表",
    "完整标题",
    "删除系列",
  ]);
  const callsBefore = listWorks.mock.calls.length;
  fireEvent.click(items[0]);
  await waitFor(() =>
    expect(listWorks.mock.calls.length).toBeGreaterThan(callsBefore),
  );
  expect(listWorks.mock.calls.at(-1)?.[0]).toMatchObject({ seriesId: 7 });
  await screen.findByText("刷新成功");
});

it.each([
  [undefined, undefined],
  [true, false],
  [false, false],
  [true, true],
  [false, true],
])(
  "旧净化 %s 与完整标题 %s 迁移后跨重启使用单一开关",
  async (clean, fullTitle) => {
    if (clean !== undefined)
      localStorage.setItem("mobile.clean", String(clean));
    if (fullTitle !== undefined)
      localStorage.setItem("mobile.settings", JSON.stringify({ fullTitle }));
    const raw = "[测试] 星空 (合成)";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) =>
        path.endsWith("/me")
          ? json(server)
          : json({ total: 1, items: [{ ...card, title: raw }] }),
      ),
    );
    const first = render(<App />);
    await screen.findByText(fullTitle ? raw : "星空");
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.queryByText("净化标题")).toBeNull();
    const toggle = screen.getByRole("menuitem", { name: "完整标题" });
    expect(toggle.getAttribute("aria-pressed")).toBe(String(!!fullTitle));
    fireEvent.click(toggle);
    expect(screen.getByText(fullTitle ? "星空" : raw)).toBeTruthy();
    first.unmount();
    render(<App />);
    await screen.findByText(fullTitle ? "星空" : raw);
  },
);

it("手机每半心实时往返，失捕、取消、切书和合成点击不重复写分", () => {
  const save = vi.fn();
  const rating = (key: number) => (
    <MobileRating key={key} value={7} onChange={save} />
  );
  const view = render(rating(1));
  const row = screen.getByRole("group", { name: "评分" });
  const button = screen.getByLabelText("1 颗心");
  vi.spyOn(row, "getBoundingClientRect").mockReturnValue(
    new DOMRect(10, 0, 200, 44),
  );
  const event = (type: string, clientX: number, pointerId = 3) =>
    fireEvent(
      button,
      new PointerEvent(type, { pointerId, clientX, bubbles: true, button: 0 }),
    );
  const score = screen.getByLabelText("当前评分");
  event("pointerdown", 29);
  for (const n of [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1]) {
    event("pointermove", 10 + (n - 1) * 20);
    expect(score.textContent).toBe(n + " / 10");
    expect(button.getAttribute("aria-disabled")).not.toBe("true");
  }
  event("pointerup", 155, 4);
  expect(save).not.toHaveBeenCalled();
  event("pointerup", 155);
  fireEvent.click(button, { detail: 1 });
  expect(save).toHaveBeenCalledExactlyOnceWith(8);
  for (const reason of ["pointercancel", "lostpointercapture"]) {
    event("pointerdown", 20);
    event("pointermove", 195);
    event(reason, 195);
    event("pointerup", 195);
    expect(score.textContent).toBe("7 / 10");
  }
  event("pointerdown", 20);
  view.rerender(rating(2));
  event("pointerup", 195);
  expect(save).toHaveBeenCalledTimes(1);
});

it("禁用期间按下、启用后松手忽略合成点击，仍支持键盘和重置", () => {
  const save = vi.fn();
  const rating = (disabled: boolean) => (
    <MobileRating disabled={disabled} value={5} onChange={save} />
  );
  const view = render(rating(true));
  const heart = screen.getByLabelText("1 颗心");
  fireEvent.pointerDown(heart, { pointerId: 2, button: 0 });
  view.rerender(rating(false));
  fireEvent.pointerUp(heart, { pointerId: 2, button: 0 });
  fireEvent.click(heart, { detail: 1 });
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(heart, { detail: 0 });
  fireEvent.click(screen.getByLabelText("重置评分"), { detail: 1 });
  expect(save.mock.calls).toEqual([[2], [null]]);
});
