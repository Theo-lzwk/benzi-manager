import { useColumns } from "./useColumns";
import { tagLabel, groupTags, mediaName } from "./tags";
import { useWorkRating } from "./MobileRating";
import { useCleanTitle } from "./shared";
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

import { Navigation, scope, type Page } from "./navigation";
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
  }: {
    children: React.ReactNode;
    initial?: Partial<Settings>;
  }) {
    const [settings, set] = useState({ ...defaults, ...initial });
    return (
      <Context.Provider
        value={{
          ...useCleanTitle(),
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
  render(
    <Wrapper initial={{ layoutMode: "single" }}>
      <MediaViewerRouter work={work} target={{ workId: 2 }} exit={vi.fn()} />
    </Wrapper>,
  );
  await screen.findByAltText("第 1 页");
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
  fireEvent.click(screen.getByText("重置"));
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
  await act(async () => fireEvent.click(screen.getByLabelText("清除评分")));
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
  expect(screen.getByText("已加载全部")).toBeTruthy();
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
  expect(screen.getByText("已加载全部")).toBeTruthy();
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
  fireEvent.click(screen.getByText("净化标题"));
  expect(screen.queryByText(/未读|已读/)).toBeNull();
  const search = screen.getByLabelText("搜索作品");
  const clicked = vi.fn();
  search.addEventListener("click", clicked);
  fireEvent.click(screen.getByLabelText("筛选"));
  const drawer = screen.getByRole("dialog");
  expect((drawer as HTMLDialogElement).open).toBe(true);
  expect(drawer.querySelector(".drawer > .line + .drawerBody")).toBeTruthy();
  await screen.findByText("暂无匹配标签");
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
  ).toEqual(["合集", "系列", "单页书签"]);
  expect(container.querySelector(".favorites svg")).toBeNull();
  await screen.findByText("暂无智能合集");
  fireEvent.click(screen.getByText("单页书签"));
  await screen.findByText("暂无单页收藏");
  expect(screen.getByText("单页书签").getAttribute("aria-pressed")).toBe(
    "true",
  );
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
  fireEvent.click(screen.getByText("净化标题"));
  expect(screen.getByText("星海")).toBeTruthy();
  expect(document.querySelector(".sort [data-icon=chevron]")).toBeTruthy();
  expect(localStorage.getItem("mobile.clean")).toBe("true");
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
  fireEvent.click(screen.getByLabelText("关闭排序"));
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
  expect(active()).toEqual(urls([1, 2, 3, 4, 6, 7, 8, 9]));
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
          <div />
        </section>
      </MobileShell>
    </MediaPlayerProvider>,
  );
  const main = container.querySelector("main")!;
  const pane = container.querySelector(".detail div")!;
  for (const [top, value] of [
    [60, "0.5"],
    [240, "1"],
    [0, "0"],
  ] as const) {
    fireEvent.scroll(pane, { target: { scrollTop: top } });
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
  const clean = screen.getByText("净化标题").closest("button")!;
  expect(clean.closest(".actions")).toBeTruthy();
  expect(clean.querySelector('[data-icon="cleanTitle"]')).toBeTruthy();
  const grid = () => document.querySelector<HTMLElement>(".wall")!;
  const count = (n: number) =>
    expect(grid().style.gridTemplateColumns).toContain("repeat(" + n);
  pinch(grid(), 130, 110);
  count(2);
  pinch(grid(), 160, 100);
  count(3);
  pinch(grid(), 160, 100);
  pinch(grid(), 160, 100);
  count(4);
  pinch(grid(), 100, 160);
  count(3);
  fireEvent.click(clean);
  first.unmount();
  mount();
  await screen.findByText(card.title);
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  expect(
    screen
      .getByText("净化标题")
      .closest("button")
      ?.getAttribute("aria-pressed"),
  ).toBe("true");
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
  fireEvent.click(await screen.findByText(title));
  await screen.findByLabelText("采纳 合成甲");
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
  fireEvent.click(screen.getByText("净化标题"));
  expect(container.querySelector(".workTitle")?.textContent).toBe("星海");
  fireEvent.click(container.querySelector(".creditLink")!);
  await waitFor(() =>
    expect(container.querySelector(".authorPage .card")?.textContent).toContain(
      "星海",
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
  expect(screen.getByText("星海")).toBeTruthy();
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
  fireEvent.click(screen.getByText("单页书签"));
  await screen.findByText(/第 3 页/);
  const wall = container.querySelector<HTMLElement>(
    "main:not([hidden]) .wall",
  )!;
  pinch(wall, 160, 100);
  expect(wall.style.gridTemplateColumns).toContain("repeat(3");
  fireEvent.click(screen.getByText(/第 3 页/));
  expect(screen.getByText("单页书签")).toBeTruthy();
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
  fireEvent.click(screen.getByText("净化标题"));
  fireEvent.scroll(main, { target: { scrollTop: 150 } });
  expect(main.dataset.collapsed).toBeUndefined();
  act(() => vi.advanceTimersByTime(410));
  fireEvent.scroll(main, { target: { scrollTop: 199 } });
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
          suggestions: [{ id: 33, namespace: "ip", name: "建议" }],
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
    await screen.findByText("建议");
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.getByText("净化标题")).toBeTruthy();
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
  await screen.findByText("已加载全部");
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
  "切换身份 %o 销毁隐藏书架，冷启动不预取",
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
    expect(list).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByLabelText("书架"));
    await screen.findByText("新书架");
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
  authenticated = false;
  const denied = render(<App />);
  await screen.findByText("登录");
  expect(denied.container.querySelector(".viewer")).toBeNull();
  expect(localStorage.getItem(key)).toBe(saved);
  denied.unmount();
  authenticated = true;
  render(<App />);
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
  fireEvent.change(await screen.findByLabelText("名称排序"), {
    target: { value: "desc" },
  });
  fireEvent.click(await screen.findByText(series.name));
  fireEvent.click(await screen.findByLabelText("返回系列"));
  expect(
    ((await screen.findByLabelText("搜索系列")) as HTMLInputElement).value,
  ).toBe("合成");
  expect(
    ((await screen.findByLabelText("名称排序")) as HTMLSelectElement).value,
  ).toBe("desc");
  first.unmount();
  render(<App />);
  expect(
    ((await screen.findByLabelText("搜索系列")) as HTMLInputElement).value,
  ).toBe("合成");
  expect(
    ((await screen.findByLabelText("名称排序")) as HTMLSelectElement).value,
  ).toBe("desc");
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
  expect(screen.getByText("共 0 本")).toBeTruthy();
  await act(async () => resolvePair(json(next)));
  await screen.findByText("应用与阅读设置");
  expect(JSON.parse(localStorage.getItem(scope(next)!)!).at(-1).tab).toBe(3);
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
    <Wrapper>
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
  expect(screen.getByLabelText("关闭更多")).toBeTruthy();
  rerender(shelf(true));
  expect(screen.queryByLabelText("关闭更多")).toBeNull();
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
  fireEvent.change(screen.getByLabelText("名称排序"), {
    target: { value: "asc" },
  });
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
    (screen.getByLabelText("名称排序") as HTMLSelectElement).disabled,
  ).toBe(true);
  expect(document.querySelector(".series .card")?.textContent).toContain(
    "编号100",
  );
});
