import { cleanup, renderHook } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { Context, defaults } from "./shared";
import { usePagePreloader } from "./usePagePreloader";
import { afterEach, expect, it, vi } from "vitest";
import { createApi, type LibraryOption, type LibrarySelection } from "./api";

const server = {
  serverId: "server",
  serverName: "测试",
  sessionId: 11,
  role: "admin",
  capabilities: ["integerRatings", "multiLibrary", "libraryRefresh"],
};
const first: LibraryOption = {
  libraryUid: "first",
  name: "甲",
  role: "admin",
  workCount: "1",
  icon: "book",
  unavailable: false,
  dataGeneration: "9007199254740995",
};
const second: LibraryOption = {
  ...first,
  libraryUid: "second",
  name: "乙",
  role: "reader",
};
const selection: LibrarySelection = {
  libraries: [first, second],
  libraryUid: first.libraryUid,
  selectionEpoch: "9007199254740993",
};
const changed = {
  ...selection,
  libraryUid: second.libraryUid,
  selectionEpoch: "9007199254740994",
};
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

async function connect(session = server, list = selection) {
  const reset = vi.fn(),
    stale = vi.fn(),
    network = vi.fn();
  const fetcher = vi.fn<typeof fetch>().mockResolvedValueOnce(json(session));
  vi.stubGlobal("fetch", fetcher);
  const auth = createApi(reset, network, stale);
  const me = await auth.me();
  fetcher.mockResolvedValueOnce(json(list));
  const libraries = await auth.libraries();
  const api = auth.bind(me, libraries);
  return { auth, api, me, libraries, reset, stale, network, fetcher };
}

it("协商后按字符串代次绑定请求，切换仅发送目标和旧选择代次，业务快照及同号图片互斥", async () => {
  const { auth, api, me, libraries, fetcher } = await connect();
  expect(fetcher.mock.calls[1][0]).toBe("/api/v1/libraries");
  expect(fetcher.mock.calls[1][1]?.headers).toBeUndefined();
  const expected = {
    "X-Library-Uid": "first",
    "X-Data-Generation": first.dataGeneration,
    "X-Selection-Epoch": selection.selectionEpoch,
  };
  fetcher
    .mockResolvedValueOnce(json({}))
    .mockResolvedValueOnce(json({}))
    .mockResolvedValueOnce(json(changed));
  await api.comicPages(4);
  await api.setWorkNotes(1, "合成");
  expect(fetcher.mock.calls[2][1]).toMatchObject({
    cache: "no-store",
    credentials: "same-origin",
    headers: expected,
  });
  expect(fetcher.mock.calls[3][1]?.headers).toEqual({
    ...expected,
    "Content-Type": "application/json",
  });
  const cover = api.comicCoverUrl(4, "v&1");
  for (const path of [
    cover,
    api.comicThumbUrl(4, 0, "v&1", 192),
    api.comicPageUrl(4, 0, "v&1", "medium"),
  ]) {
    const url = new URL(path, location.href);
    expect(Object.fromEntries(url.searchParams)).toMatchObject({
      libraryUid: "first",
      dataGeneration: first.dataGeneration,
      selectionEpoch: selection.selectionEpoch,
      v: "v&1",
    });
    expect(path).not.toMatch(/token|sessionId|userId/i);
  }
  expect(api.comicCoverUrl(4, null)).toBe("");
  const next = await auth.selectLibrary(
    libraries.libraries[1],
    libraries.selectionEpoch,
  );
  expect(fetcher.mock.calls[4][0]).toBe("/api/v1/libraries/select");
  expect(JSON.parse(String(fetcher.mock.calls[4][1]?.body))).toEqual({
    libraryUid: "second",
    dataGeneration: second.dataGeneration,
    selectionEpoch: selection.selectionEpoch,
  });
  expect(api.isCurrent()).toBe(false);
  expect(api.comicCoverUrl(4, "v&1")).toBe("");
  expect(auth.bind(me, next).comicCoverUrl(4, "v&1")).toContain(
    "libraryUid=second",
  );
  await expect(api.setWorkNotes(1, "旧回调")).rejects.toMatchObject({
    code: "stale_context",
  });
  expect(fetcher).toHaveBeenCalledTimes(5);
});

it.each([
  [server, changed],
  [{ ...server, role: "reader" }, selection],
])(
  "会话和资料库的任何只读限制都阻止业务写，允许只读注音和选库",
  async (session, list) => {
    const { api, auth, fetcher } = await connect(session, list);
    expect(api.canWrite()).toBe(false);
    for (const request of [
      api.setWorkNotes(1, "x"),
      api.setWorkRating(1, 9),
      api.comicSetProgress(1, { page: 2 }),
      api.triggerLibraryRefresh(),
      api.comicAddFavorite(1, 0),
      api.trashWorks([1]),
      api.removeTag(1, 1),
      api.acceptTag(1, 3),
      api.deleteHistory(1),
    ])
      await expect(request).rejects.toMatchObject({ status: 403 });
    expect(fetcher).toHaveBeenCalledTimes(2);
    fetcher
      .mockResolvedValueOnce(json({ items: [] }))
      .mockResolvedValueOnce(json(changed));
    await api.glossTexts(["合成"]);
    await auth.selectLibrary(second, list.selectionEpoch);
    expect(fetcher).toHaveBeenCalledTimes(4);
  },
);

it("旧服务无能力位，仅单库，访客依旧不能写", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(
      json({ ...server, capabilities: ["integerRatings"], role: "reader" }),
    )
    .mockResolvedValueOnce(json({}));
  vi.stubGlobal("fetch", fetcher);
  const auth = createApi();
  const me = await auth.pair("pair", "test");
  const api = auth.bind(me);
  await expect(auth.libraries()).rejects.toMatchObject({ status: 409 });
  await expect(api.comicSetProgress(2, { page: 1 })).rejects.toMatchObject({
    status: 403,
  });
  await api.comicPages(2);
  expect(fetcher.mock.calls[1][1].headers).toBeUndefined();
  expect(fetcher.mock.calls[1][0]).toContain("?preview=1");
  expect(api.comicCoverUrl(2, "rev")).not.toContain("libraryUid");
});

it("协商后无选择或无可用库时拒绝回退，畸形列表拒绝绑定", async () => {
  const { auth, api, me, fetcher } = await connect(server, {
    ...selection,
    libraryUid: null,
    libraries: [],
  });
  expect(() => auth.bind(me)).toThrow();
  await expect(auth.getWorkDetail(1)).rejects.toMatchObject({ status: 409 });
  await expect(api.listSeries()).rejects.toMatchObject({ status: 409 });
  expect(api.comicCoverUrl(1, "rev")).toBe("");
  fetcher.mockResolvedValueOnce(json({ ...selection, selectionEpoch: 9 }));
  await expect(auth.libraries()).rejects.toMatchObject({ status: 409 });
  expect(fetcher).toHaveBeenCalledTimes(3);
});

it.each([
  [401, "unauthorized", true],
  [403, "forbidden", true],
  [404, "not_found", false],
  [409, "stale_context", true],
  [409, "conflict", false],
] as const)("区分权限失败与业务错误 %s %s", async (status, code, blocked) => {
  const { api, fetcher, reset, stale } = await connect();
  fetcher.mockResolvedValueOnce(json({ error: { code } }, status));
  await expect(api.comicPages(1)).rejects.toMatchObject({ status, code });
  expect(api.isCurrent()).toBe(!blocked);
  expect(reset).toHaveBeenCalledTimes(status === 401 ? 1 : 0);
  if (status === 401 || code === "conflict")
    expect(stale).not.toHaveBeenCalled();
  else expect(stale).toHaveBeenCalledWith(blocked);
});

it("注销清除在途和排队操作，迟到的旧身份 401 不注销新身份", async () => {
  const { api, auth, me, reset, fetcher } = await connect();
  let finish!: (r: Response) => void;
  fetcher
    .mockReturnValueOnce(
      new Promise<Response>((resolve) => {
        finish = resolve;
      }),
    )
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(json({ ...server, sessionId: 12 }));
  const old = expect(api.setWorkNotes(1, "旧")).rejects.toMatchObject({
    code: "stale_context",
  });
  const queued = expect(api.setWorkNotes(1, "待发")).rejects.toMatchObject({
    code: "stale_context",
  });
  await auth.logout();
  expect(fetcher.mock.calls[2][1]?.signal?.aborted).toBe(true);
  await auth.login("test", "test");
  expect(() => auth.bind(me, selection)).toThrow();
  finish(json({}, 401));
  await old;
  await queued;
  expect(fetcher).toHaveBeenCalledTimes(5);
  expect(reset).not.toHaveBeenCalled();
});

it("网络异常保留绑定，响应体解析期间失效拒绝迟到结果", async () => {
  const { api, auth, network, fetcher } = await connect();
  fetcher.mockRejectedValueOnce(new TypeError("断网"));
  await expect(api.comicPages(1)).rejects.toThrow("断网");
  expect(network).toHaveBeenLastCalledWith(false);
  expect(api.isCurrent()).toBe(true);
  const response = json({});
  vi.spyOn(response, "json").mockImplementation(async () => {
    auth.invalidate();
    return {};
  });
  fetcher.mockResolvedValueOnce(response);
  await expect(api.comicPages(1)).rejects.toMatchObject({
    code: "stale_context",
  });
});
it("切换发出立即冻结旧绑定，断网后只接受服务器复核的新选择", async () => {
  const { auth, api, me, libraries, fetcher } = await connect();
  fetcher
    .mockRejectedValueOnce(new Error("断网"))
    .mockResolvedValueOnce(json(changed));
  const switching = auth.selectLibrary(second, libraries.selectionEpoch);
  expect(api.isCurrent()).toBe(false);
  await expect(switching).rejects.toThrow("断网");
  expect(() => auth.bind(me, libraries)).toThrow();
  const fresh = await auth.libraries();
  expect(() => auth.bind(me, libraries)).toThrow();
  expect(auth.bind(me, fresh).isCurrent()).toBe(true);
});

it("重登同一资料库生成独立图片键，清理预加载并忽略迟到的解码", async () => {
  const { auth, api, fetcher } = await connect();
  const url = api.comicPageUrl(4, 1, "rev", "medium");
  let finish!: () => void;
  const decoded = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const image = document.createElement("img");
  image.decode = () => decoded;
  vi.stubGlobal(
    "Image",
    class {
      constructor() {
        return image;
      }
    },
  );
  const { result } = renderHook(() => usePagePreloader([url]), {
    wrapper: ({ children }: { children: ReactNode }) =>
      createElement(
        Context.Provider,
        {
          value: {
            api,
            settings: defaults,
            clean: false,
            update: vi.fn(),
            open: vi.fn(),
          },
        },
        children,
      ),
  });
  expect(result.current.images.size).toBe(1);
  expect(image.getAttribute("src")).toBe(url);
  fetcher
    .mockResolvedValueOnce(json({ ...server, sessionId: 44 }))
    .mockResolvedValueOnce(json(selection));
  const next = await auth.login("test", "test");
  const active = auth.bind(next, await auth.libraries());
  expect(active.comicPageUrl(4, 1, "rev", "medium")).not.toEqual(url);
  expect(image.hasAttribute("src")).toBe(false);
  expect(result.current.images.size).toBe(0);
  finish();
  await decoded;
  expect(result.current.decoded.size).toBe(0);
});
it("同会话不能移除多库能力回退单库，复核降权即撤销原业务对象", async () => {
  const { auth, api, me, fetcher } = await connect();
  fetcher
    .mockResolvedValueOnce(
      json({ ...selection, libraries: [{ ...first, role: "reader" }] }),
    )
    .mockResolvedValueOnce(
      json({ ...server, capabilities: ["integerRatings"] }),
    );
  const next = await auth.libraries();
  expect(api.isCurrent()).toBe(false);
  const readonly = auth.bind(me, next);
  expect(readonly.canWrite()).toBe(false);
  await expect(auth.me()).rejects.toMatchObject({ code: "stale_context" });
  expect(readonly.isCurrent()).toBe(false);
});
