import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, it, vi, expect } from "vitest";
import App from "./App";
import type { LibraryOption, LibrarySelection } from "./api";
import { Navigation, scope } from "./navigation";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  localStorage.clear();
  history.replaceState(null, "", "/");
});
const a: LibraryOption = {
  libraryUid: "uid-a",
  dataGeneration: "1",
  name: "画册",
  icon: "image",
  role: "admin",
  workCount: "24",
  unavailable: false,
};
const b: LibraryOption = {
  ...a,
  libraryUid: "uid-b",
  name: "文集",
  role: "reader",
  workCount: "11",
};
const json = (value: unknown, status = 200) =>
  new Response(JSON.stringify(value), { status });
function setup(selected: string | null = null) {
  const session = {
    serverId: "local",
    sessionId: 12,
    userId: 1,
    role: "admin" as const,
    serverName: "测试",
    capabilities: ["integerRatings", "multiLibrary"],
  };
  const selection: LibrarySelection = {
    libraryUid: selected,
    selectionEpoch: "1",
    libraries: [a, b],
  };
  const requests: string[] = [];
  const changes: unknown[] = [];
  const behavior = { denied: false, stale: false, lost: false };
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  vi.stubGlobal("innerWidth", 850);
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init: RequestInit) => {
      if (path.endsWith("/me"))
        return behavior.denied ? json({}, 401) : json(session);
      if (path.endsWith("/libraries")) return json(selection);
      if (path.endsWith("/libraries/select")) {
        const body = JSON.parse(String(init.body));
        changes.push(body);
        selection.selectionEpoch = String(+selection.selectionEpoch + 1);
        selection.libraryUid = body.libraryUid;
        if (behavior.lost) throw Error("响应丢失");
        return json(selection);
      }
      const uid = new Headers(init.headers).get("X-Library-Uid");
      requests.push(uid + ":" + path);
      if (behavior.stale) {
        behavior.stale = false;
        selection.libraryUid = null;
        selection.libraries = [];
        return json({ error: { code: "stale_context" } }, 409);
      }
      return json({
        items: [],
        total: uid === a.libraryUid ? 24 : 11,
        ratingVersion: 2,
      });
    }),
  );
  return { session, selection, requests, changes, behavior };
}
const trigger = () =>
  screen.getByRole("button", { name: /切换资料库，当前为/ });
it("首次仅展示获准资料库，手动选择后按实际角色呈现，系统返回先关菜单", async () => {
  const { requests, changes, selection } = setup();
  selection.libraries.push({
    ...a,
    libraryUid: "uid-c",
    name: "离线库",
    unavailable: true,
  });
  render(<App />);
  await screen.findByText("选择资料库");
  expect(requests).toEqual([]);
  expect(
    (screen.getByText("离线库").closest("button") as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  fireEvent.click(screen.getByText("文集"));
  await screen.findByText("共 11 本");
  expect(changes).toEqual([
    { libraryUid: "uid-b", dataGeneration: "1", selectionEpoch: "1" },
  ]);
  expect(requests.every((s) => s.startsWith("uid-b:"))).toBe(true);
  fireEvent.click(trigger());
  expect(screen.getByText("切换资料库")).toBeTruthy();
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  expect(screen.queryByText("切换资料库")).toBeNull();
  fireEvent.click(trigger());
  fireEvent(window, new PopStateEvent("popstate"));
  expect(screen.queryByText("切换资料库")).toBeNull();
  expect(trigger()).toBeTruthy();
  fireEvent.click(screen.getByLabelText("我的"));
  await screen.findByText("只读访客");
  expect(
    screen.queryByRole("button", { name: /切换资料库，当前为/ }),
  ).toBeNull();
  expect(screen.getByText("只读访客")).toBeTruthy();
});
it("A → B → A 恢复本库筛选，选择响应丢失时按服务端选择恢复，代次改变清空旧现场", async () => {
  const { session, selection, requests, behavior } = setup(a.libraryUid);
  const nav = new Navigation();
  nav.start(scope(session, a));
  nav.update({ query: "合成", filters: { sort: "title" } });
  render(<App />);
  await screen.findByText("共 24 本");
  fireEvent.click(trigger());
  fireEvent.click(screen.getByText("文集"));
  await screen.findByText("共 11 本");
  behavior.lost = true;
  fireEvent.click(trigger());
  fireEvent.click(screen.getByText("画册"));
  await screen.findByText("共 24 本");
  expect(
    requests.filter((s) => s.includes("sort=title") && s.includes("q=")),
  ).toHaveLength(2);
  expect(
    requests
      .filter((s) => s.startsWith("uid-b:"))
      .every((s) => !s.includes("sort=title")),
  ).toBe(true);
  selection.libraries = [{ ...a, dataGeneration: "2" }];
  fireEvent(window, new Event("focus"));
  await waitFor(() =>
    expect(localStorage.getItem(scope(session, a)!)).toBeNull(),
  );
  expect(requests.at(-1)).not.toContain("sort=title");
});
it("前台撤权清除导航和菜单，重试可再次选库，空列表仍能退出", async () => {
  const { session, selection } = setup(a.libraryUid);
  render(<App />);
  await screen.findByText("共 24 本");
  fireEvent.click(trigger());
  selection.libraries = [];
  selection.libraryUid = null;
  fireEvent(window, new Event("pageshow"));
  await screen.findByText(/暂无可用资料库/);
  expect(localStorage.getItem(scope(session, a)!)).toBeNull();
  expect(screen.queryByText("画册")).toBeNull();
  expect(window.__BenziHandleBack?.()).toBe(false);
  selection.libraries = [b];
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText("文集");
  fireEvent.click(screen.getByText("退出登录"));
  await screen.findByText("登录");
});
it("业务上下文冲突立即卸载，空列表不发业务请求", async () => {
  const { behavior, requests } = setup(a.libraryUid);
  behavior.stale = true;
  render(<App />);
  await screen.findByText(/暂无可用资料库/);
  expect(requests.length).toBe(1);
  expect(screen.queryByText("画册")).toBeNull();
});
it("同 userId 更换会话仍清除敏感现场，401 清理全部当前服务的库", async () => {
  const { session, behavior } = setup(a.libraryUid);
  const first = scope(session, a)!;
  const nav = new Navigation();
  nav.start(first);
  nav.push({ tab: 3 });
  render(<App />);
  await screen.findByText("应用与阅读设置");
  session.sessionId++;
  fireEvent(window, new Event("online"));
  await screen.findByText("共 24 本");
  expect(localStorage.getItem(first)).toBeNull();
  behavior.denied = true;
  fireEvent(window, new Event("focus"));
  await screen.findByText("登录");
  expect(localStorage.getItem(scope(session, a)!)).toBeNull();
});

it("后台恢复前隐藏业务，回前台权限降级销毁管理员现场，菜单不复现", async () => {
  const { session, selection } = setup(a.libraryUid);
  render(<App />);
  await screen.findByText("共 24 本");
  fireEvent.click(trigger());
  fireEvent(window, new Event("pagehide"));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(
    screen.queryByRole("button", { name: /切换资料库，当前为/ }),
  ).toBeNull();
  selection.libraries = [{ ...a, role: "reader" }];
  selection.selectionEpoch = "2";
  fireEvent(window, new Event("pageshow"));
  await waitFor(() =>
    expect(localStorage.getItem(scope(session, a)!)).toBeNull(),
  );
  fireEvent.click(screen.getByLabelText("我的"));
  await screen.findByText("只读访客");
});
it("前台定时检查撤权，空列表不重放上一个库", async () => {
  const { selection } = setup(a.libraryUid);
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  render(<App />);
  await screen.findByText("共 24 本");
  selection.libraries = [];
  selection.libraryUid = null;
  await act(async () => vi.advanceTimersByTimeAsync(5000));
  expect(screen.queryByText("共 24 本")).toBeNull();
  expect(screen.getByText(/暂无可用资料库/)).toBeTruthy();
});

function openDetail(recoverReader = false) {
  const state = setup(a.libraryUid);
  const nav = new Navigation();
  nav.start(scope(state.session, a));
  nav.push(
    recoverReader
      ? { tab: 0, reader: { workId: 2, editionId: 3, page: 0 } }
      : { tab: 0, detail: 2 },
  );
  const progress: { page: number; clientUpdatedAt: number }[] = [];
  const manifests: string[] = [];
  const reads: string[] = [],
    writes: string[] = [];
  const base = fetch;
  const fault = {
    conflict: false,
    offline: false,
    edition: 3,
    detailFailed: false,
    rev: "rev",
    acceptProgress: false,
    manifestFailed: false,
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    if (path.endsWith("/libraries") && fault.offline) throw Error("测试断开");
    const epoch = new Headers(init.headers).get("X-Selection-Epoch") ?? "";
    if (path.includes("/editions/3/pages")) {
      manifests.push(path);
      if (fault.manifestFailed) return json({}, 503);
      return json({
        workId: 2,
        editionId: 3,
        title: "合成作品",
        kind: "comic",
        rev: fault.rev,
        adPages: [],
        favoritePages: [],
        pageCount: 3,
        currentPage: progress.length ? 2 : 0,
        progressUpdatedAt: progress.length
          ? progress[0].clientUpdatedAt + 1
          : null,
      });
    }
    if (path.endsWith("/progress")) {
      progress.push(JSON.parse(String(init.body)));
      if (fault.acceptProgress) return json({ applied: true });
      return progress.length === 1 ? json({}, 503) : json({ applied: false });
    }
    if (path.endsWith("/notes")) {
      writes.push(epoch);
      return fault.conflict
        ? json({ error: { code: "stale_context" } }, 409)
        : json({ notes: "合成草稿", notesUpdatedAt: 5 });
    }
    if (path.includes("/works/2?")) {
      reads.push(epoch);
      if (fault.detailFailed) return json({}, 503);
      return json({
        workId: 2,
        kind: "comic",
        title: "合成作品",
        rating: null,
        ratingVersion: 2,
        tags: [],
        series: [],
        notes: "原稿",
        notesUpdatedAt: 1,
        editions: [
          {
            id: fault.edition,
            available: true,
            name: "卷",
            format: "ZIP",
            pageCount: 3,
            coverRev: "rev",
            adPages: [],
            progress: null,
            mediaProgress: null,
            sizeBytes: 123,
            unavailableReason: null,
          },
        ],
      });
    }
    return base(path, init);
  });
  const view = render(<App />);
  return { ...state, reads, writes, fault, manifests, progress, view };
}
async function readerPage(page = 1) {
  await waitFor(() =>
    expect(
      document.querySelector('.viewer .canvas img[alt="第 ' + page + ' 页"]'),
    ).toBeTruthy(),
  );
}
async function startReader() {
  const state = openDetail();
  fireEvent.click(await screen.findByText("开始阅读"));
  await readerPage();
  expect(state.manifests).toHaveLength(1);
  expect(state.manifests[0]).not.toContain("preview=1");
  return state;
}
async function editing() {
  const state = openDetail();
  fireEvent.click(await screen.findByText("原稿"));
  const editor = screen.getByLabelText("感想与笔记");
  fireEvent.change(editor, { target: { value: "合成草稿" } });
  state.selection.selectionEpoch = "2";
  state.selection.libraries = [a];
  return { ...state, editor };
}

it.each(["focus", "pageshow", "interval", "409"])(
  "权限刷新 %s 后同一可写库恢复草稿，显式重试前不重发",
  async (mode) => {
    if (mode === "interval")
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const { reads, writes, editor, fault } = await editing();
    if (mode === "409") {
      fault.conflict = true;
      fireEvent.blur(editor);
    } else if (mode === "interval") {
      await act(async () => vi.advanceTimersByTimeAsync(5000));
    } else {
      if (mode === "pageshow") fireEvent(window, new Event("pagehide"));
      fireEvent(window, new Event(mode));
    }
    await waitFor(() => expect(reads).toEqual(["1", "2"]));
    await waitFor(() => expect(editor.isConnected).toBe(false));
    await waitFor(() =>
      expect(
        (screen.queryByLabelText("感想与笔记") as HTMLTextAreaElement | null)
          ?.value,
      ).toBe("合成草稿"),
    );
    expect(JSON.stringify(localStorage)).not.toContain("合成草稿");
    expect(JSON.stringify(history.state)).not.toContain("合成草稿");
    const old = mode === "409" ? ["1"] : [];
    expect(writes).toEqual(old);
    fault.conflict = false;
    fireEvent.click(screen.getByLabelText("保存"));
    await waitFor(() => expect(writes).toEqual([...old, "2"]));
  },
);

it("409 后若复核离线，原编辑器立即失效；重试仅恢复经核实的原作品", async () => {
  const { editor, fault, writes } = await editing();
  fault.conflict = true;
  fault.offline = true;
  fireEvent.blur(editor);
  await screen.findByText(/未能确认资料库/);
  expect(editor.isConnected).toBe(false);
  expect(screen.queryByText("合成作品")).toBeNull();
  expect(screen.queryByDisplayValue("合成草稿")).toBeNull();
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  fireEvent.click(screen.getByText("取消"));
  expect(writes).toEqual(["1"]);
  localStorage.clear();
  fault.offline = false;
  fireEvent.click(screen.getByText("重试"));
  await screen.findByDisplayValue("合成草稿");
  expect(writes).toEqual(["1"]);
  act(() => {
    window.__BenziHandleBack?.();
  });
  await screen.findByRole("dialog", { name: "离开前保存" });
  fireEvent.click(screen.getByText("取消"));
  expect(screen.getByDisplayValue("合成草稿")).toBeTruthy();
});

it.each(["撤销", "降权", "新会话", "服务", "数据", "切库", "版本"])(
  "授权刷新不能在%s后重放同号笔记",
  async (reason) => {
    const { session, selection, editor, fault, writes } = await editing();
    switch (reason) {
      case "撤销":
        selection.libraryUid = null;
        selection.libraries = [];
        break;
      case "降权":
        selection.libraries = [{ ...a, role: "reader" }];
        break;
      case "新会话":
        session.sessionId++;
        break;
      case "服务":
        session.serverId = "server2";
        break;
      case "数据":
        selection.libraries = [{ ...a, dataGeneration: "2" }];
        break;
      case "切库":
        selection.libraryUid = b.libraryUid;
        selection.libraries = [a, { ...b, role: "admin" }];
        break;
      case "版本":
        fault.edition++;
        break;
    }
    // 在目标库也有同号详情，确保降权、换库或换人不是靠主页遮挡。
    const target = selection.libraries.find(
      (item) => item.libraryUid === selection.libraryUid,
    );
    if (target && reason !== "版本") {
      const n = new Navigation();
      n.start(scope(session, target));
      n.push({ tab: 0, detail: 2 });
    }
    fireEvent(window, new Event("focus"));
    await waitFor(() => expect(editor.isConnected).toBe(false));
    if (reason === "撤销") {
      await screen.findByText(/暂无可用资料库/);
      selection.libraryUid = a.libraryUid;
      selection.libraries = [a];
      selection.selectionEpoch = "3";
      const n = new Navigation();
      n.start(scope(session, a));
      n.push({ tab: 0, detail: 2 });
      fireEvent.click(screen.getByText("重试"));
    }
    await screen.findByText("原稿");
    expect(screen.queryByDisplayValue("合成草稿")).toBeNull();
    expect(screen.queryByText("合成草稿")).toBeNull();
    expect(writes).toEqual([]);
  },
);

it.each(["刷新授权", "暂不可用"])(
  "后台进度同步失败后%s，不把旧页当作新阅读，主动重试沿用原时间",
  async (mode) => {
    const { selection, manifests, progress } = await startReader();
    fireEvent(window, new Event("pagehide"));
    await waitFor(() => expect(progress.length).toBe(1));
    if (mode === "暂不可用") {
      await unavailable(selection, "pageshow");
      fireEvent.click(screen.getByText("文集"));
      fireEvent.click(screen.getByText("取消"));
      await unavailable(selection);
      selection.libraries = [a, b];
      fireEvent.click(screen.getByText("重试"));
    } else {
      selection.selectionEpoch = "2";
      selection.libraries = [a];
      fireEvent(window, new Event("pageshow"));
    }
    await waitFor(() => expect(manifests).toHaveLength(2));
    expect(manifests.at(-1)).toContain("preview=1");
    await waitFor(() =>
      expect(
        document.querySelector('.viewer .canvas img[alt="第 1 页"]'),
      ).toBeTruthy(),
    );
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 700));
    });
    fireEvent(window, new Event("pagehide"));
    expect(progress).toHaveLength(1);
    fireEvent(window, new Event("pageshow"));
    await waitFor(() =>
      expect(screen.queryByText("正在确认资料库访问权限…")).toBeNull(),
    );
    act(() => {
      window.__BenziHandleBack?.();
    });
    await screen.findByText("阅读进度尚未保存，离开前要重试吗？");
    fireEvent.click(screen.getByText("保存"));
    await waitFor(() => expect(progress).toHaveLength(2));
    expect(progress[0].clientUpdatedAt).toBeGreaterThan(0);
    expect(progress[1]).toEqual(progress[0]);
  },
);

it("后台返回核验失败不展示旧授权，重试成功恢复同一会话的输入", async () => {
  const { fault, editor, writes } = await editing();
  fireEvent(window, new Event("pagehide"));
  fault.offline = true;
  fireEvent(window, new Event("pageshow"));
  await screen.findByText(/未能确认资料库/);
  expect(editor.isConnected).toBe(false);
  expect(screen.queryByText("合成作品")).toBeNull();
  expect(writes).toHaveLength(0);
  fault.offline = false;
  fireEvent.click(screen.getByText("重试"));
  await screen.findByDisplayValue("合成草稿");
  expect(writes).toHaveLength(0);
});

const unavailableA = { ...a, unavailable: true, workCount: "0" };
async function unavailable(selection: LibrarySelection, event = "focus") {
  selection.libraries = [unavailableA, b];
  await act(async () => {
    fireEvent(window, new Event(event));
  });
  await screen.findByText("选择资料库");
  expect(screen.queryByText("合成作品")).toBeNull();
  expect(screen.queryByDisplayValue("合成草稿")).toBeNull();
  expect(document.body.textContent).not.toContain("合成草稿");
  expect(JSON.stringify(localStorage)).not.toContain("合成草稿");
  expect(JSON.stringify(history.state)).not.toContain("合成草稿");
}

it("同库重复暂不可用和离线、详情失败后重挂保留输入，取消离开不写库", async () => {
  const { selection, fault, reads, writes, changes } = await editing();
  selection.selectionEpoch = "1";
  await unavailable(selection);
  await unavailable(selection);
  fireEvent.click(screen.getByText("文集"));
  await screen.findByText(/要放弃未保存的更改/);
  expect(screen.queryByText("保存")).toBeNull();
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(changes).toEqual([]);
  fault.offline = true;
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText(/未能确认资料库/);
  fireEvent.click(screen.getByText("退出登录"));
  fireEvent.click(screen.getByText("取消"));
  expect(reads).toEqual(["1"]);
  localStorage.clear();
  fault.offline = false;
  fault.detailFailed = true;
  selection.libraries = [a];
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText(/请求失败 503/);
  selection.selectionEpoch = "2";
  await unavailable(selection);
  fault.detailFailed = false;
  selection.libraries = [a, b];
  fireEvent.click(screen.getByText("重试"));
  await screen.findByDisplayValue("合成草稿");
  expect(reads).toEqual(["1", "1", "2"]);
  expect(writes).toEqual([]);
  fireEvent.click(screen.getByLabelText("保存"));
  await screen.findByText("已保存");
  expect(writes).toEqual(["2"]);
});

it("暂不可用时退出需确认，放弃后不留现场", async () => {
  const { selection, writes, session } = await editing();
  await unavailable(selection);
  fireEvent.click(screen.getByText("退出登录"));
  await screen.findByText(/要放弃未保存的更改/);
  fireEvent.click(screen.getByText("放弃"));
  await screen.findByText("登录");
  expect(localStorage.getItem(scope(session, a)!)).toBeNull();
  expect(writes).toEqual([]);
});

it("封存后离线时正在确认退出，401 立即清掉确认框和旧会话", async () => {
  const { selection, fault, behavior, session, writes } = await editing();
  await unavailable(selection);
  fault.offline = true;
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText(/未能确认资料库/);
  fireEvent.click(screen.getByText("退出登录"));
  await screen.findByText(/要放弃未保存的更改/);
  behavior.denied = true;
  fireEvent(window, new Event("online"));
  await screen.findByText("登录");
  expect(screen.queryByText("放弃")).toBeNull();
  expect(localStorage.getItem(scope(session, a)!)).toBeNull();
  expect(writes).toEqual([]);
});

it("封存时同源扫码先询问，取消后仅恢复原会话", async () => {
  const { selection, requests, writes } = await editing();
  await unavailable(selection);
  fireEvent(
    window,
    new CustomEvent("benzi:qrResult", {
      detail: { raw: location.origin + "/mobile/?pair=synthetic" },
    }),
  );
  await screen.findByText(/要放弃未保存的更改/);
  fireEvent.click(screen.getByText("取消"));
  selection.libraries = [a];
  fireEvent.click(screen.getByText("重试"));
  await screen.findByDisplayValue("合成草稿");
  expect(requests.some((name) => name.endsWith("/auth/pair"))).toBe(false);
  expect(writes).toEqual([]);
});

it("确认放弃后切库请求未生效，恢复可用也不复活原编辑", async () => {
  const { selection, reads, writes } = await editing();
  await unavailable(selection);
  const original = fetch;
  let selects = 0;
  vi.stubGlobal("fetch", (path: string, init: RequestInit) => {
    if (path.endsWith("/libraries/select")) {
      selects++;
      return Promise.reject(Error("合成中断"));
    }
    return original(path, init);
  });
  fireEvent.click(screen.getByText("文集"));
  fireEvent.click(screen.getByText("放弃"));
  await screen.findByText(/未能切换资料库/);
  expect(selects).toBe(1);
  selection.libraries = [a, b];
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText("共 24 本");
  expect(reads).toEqual(["1"]);
  expect(writes).toEqual([]);
});

it("暂不可用后恢复期间迟到的旧授权列表不能复活旧库的输入", async () => {
  const { selection, session, writes } = await editing();
  await unavailable(selection);
  const old = json({ ...selection, libraries: [a, b] });
  let finish!: (value: Response) => void;
  const original = fetch;
  let wait = true;
  vi.stubGlobal("fetch", (path: string, init: RequestInit) => {
    if (path.endsWith("/libraries") && wait) {
      wait = false;
      return new Promise<Response>((resolve) => {
        finish = resolve;
      });
    }
    return original(path, init);
  });
  await act(async () => {
    fireEvent(window, new Event("focus"));
  });
  selection.libraries = [b];
  selection.libraryUid = null;
  fireEvent.click(screen.getByText("重试"));
  await waitFor(() => expect(screen.queryByText("画册")).toBeNull());
  await act(async () => finish(old));
  expect(screen.queryByText("画册")).toBeNull();
  selection.libraries = [a, b];
  selection.libraryUid = a.libraryUid;
  const nav = new Navigation();
  nav.start(scope(session, a));
  nav.push({ tab: 0, detail: 2 });
  fireEvent.click(screen.getByText("重试"));
  await screen.findByText("原稿");
  expect(screen.queryByDisplayValue("合成草稿")).toBeNull();
  expect(writes).toEqual([]);
});

it.each(["降权", "换人", "数据代次", "改选", "版本"])(
  "封存中%s，恢复同号作品不重放旧输入",
  async (mode) => {
    const { selection, session, fault, writes } = await editing();
    await unavailable(selection);
    if (mode === "降权")
      selection.libraries = [{ ...unavailableA, role: "reader" }];
    if (mode === "换人") session.sessionId++;
    if (mode === "数据代次")
      selection.libraries = [{ ...unavailableA, dataGeneration: "2" }];
    if (mode === "改选") selection.libraryUid = null;
    if (mode === "版本") fault.edition++;
    await act(async () => {
      fireEvent(window, new Event("focus"));
    });
    if (mode === "换人") session.sessionId--;
    selection.libraryUid = a.libraryUid;
    selection.libraries = [a];
    const nav = new Navigation();
    nav.start(scope(session, a));
    nav.push({ tab: 0, detail: 2 });
    fireEvent.click(screen.getByText("重试"));
    await screen.findByText("原稿");
    expect(screen.queryByDisplayValue("合成草稿")).toBeNull();
    expect(writes).toEqual([]);
  },
);

it.each(["放弃", "已确认"])(
  "暂不可用时进度%s，选择其他库再回来不重开旧页",
  async (mode) => {
    const { selection, fault, manifests, progress, changes } =
      await startReader();
    fault.acceptProgress = mode === "已确认";
    await act(async () => {
      fireEvent(window, new Event("pagehide"));
    });
    await unavailable(selection, "pageshow");
    fireEvent.click(screen.getByText("文集"));
    if (mode === "放弃") {
      expect(changes).toEqual([]);
      fireEvent.click(screen.getByText("放弃"));
    }
    await screen.findByText("共 11 本");
    selection.libraries = [a, b];
    fireEvent.click(trigger());
    await waitFor(() =>
      expect(
        (screen.getByText("画册").closest("button") as HTMLButtonElement)
          .disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByText("画册"));
    await screen.findByText("共 24 本");
    expect(manifests).toHaveLength(1);
    expect(progress).toHaveLength(1);
    expect(changes).toHaveLength(2);
  },
);

it("暂不可用恢复时版本修订变化，旧页只预览且不再提示重发", async () => {
  const { selection, fault, manifests, progress } = await startReader();
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  await unavailable(selection, "pageshow");
  fault.rev = "changed";
  selection.libraries = [a, b];
  fireEvent.click(screen.getByText("重试"));
  await readerPage();
  expect(manifests.at(-1)).toContain("preview=1");
  act(() => {
    expect(window.__BenziHandleBack?.()).toBe(true);
  });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(progress).toHaveLength(1);
});

it("首次主动阅读已确认后刷新仅预览，后台与重排不覆盖桌面，翻页才重新同步", async () => {
  const { view, fault, manifests, progress } = await startReader();
  fault.acceptProgress = true;
  await waitFor(() => expect(progress).toHaveLength(1));
  expect(progress[0].page).toBe(0);
  view.unmount();
  render(<App />);
  await readerPage();
  expect(manifests).toHaveLength(2);
  expect(manifests[1]).toContain("preview=1");
  fireEvent(window, new Event("resize"));
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 700));
    fireEvent(window, new Event("pagehide"));
  });
  expect(progress).toHaveLength(1);
  fireEvent(window, new Event("pageshow"));
  await waitFor(() =>
    expect(screen.queryByText("正在确认资料库访问权限…")).toBeNull(),
  );
  fireEvent(
    window,
    new CustomEvent("benzi:volumeKey", { detail: { direction: "down" } }),
  );
  await readerPage(2);
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  expect(progress.map((item) => item.page)).toEqual([0, 1]);
  expect(progress[1].clientUpdatedAt).toBeGreaterThan(
    progress[0].clientUpdatedAt,
  );
});

it.each(["详情", "清单"])("主动打开后%s首次失败，重试只预览", async (kind) => {
  const { fault, manifests, progress } = openDetail();
  const start = await screen.findByText("开始阅读");
  expect(
    screen.queryByRole("button", { name: /切换资料库，当前为/ }),
  ).toBeNull();
  fault.detailFailed = kind === "详情";
  fault.manifestFailed = kind === "清单";
  fireEvent.click(start);
  await screen.findByText(/请求失败 503/);
  expect(trigger().closest(".viewer")).toBeTruthy();
  fault.detailFailed = fault.manifestFailed = false;
  fireEvent.click(screen.getByText("重试"));
  await readerPage();
  expect(
    screen.queryByRole("button", { name: /切换资料库，当前为/ }),
  ).toBeNull();
  expect(manifests.at(-1)).toContain("preview=1");
  fireEvent(window, new Event("pagehide"));
  expect(progress).toEqual([]);
});

it("重挂详情尚不可读时放弃进度，选择失败回到原库仍只预览", async () => {
  const added = vi.spyOn(window, "addEventListener");
  const removed = vi.spyOn(window, "removeEventListener");
  const { selection, fault, manifests, progress } = openDetail(true);
  await readerPage();
  // 首帧可能早于 effect，只认本次挂载后仍未注销的音量键监听。
  await waitFor(() => {
    const active = added.mock.calls.filter(
      ([type, listener]) =>
        type === "benzi:volumeKey" &&
        !removed.mock.calls.some(
          ([name, fn]) => name === type && fn === listener,
        ),
    );
    expect(active).toHaveLength(1);
  });
  fireEvent(
    window,
    new CustomEvent("benzi:volumeKey", { detail: { direction: "down" } }),
  );
  await readerPage(2);
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  expect(progress).toHaveLength(1);
  await unavailable(selection, "pageshow");
  selection.libraries = [a, b];
  fault.detailFailed = true;
  fireEvent.click(screen.getByText("重试"));
  await screen.findAllByText(/请求失败 503/);
  // 恢复的阅读页可能叠在 inert 书架之上，必须操作可见的报错区。
  const viewer = within(document.querySelector<HTMLElement>(".viewer")!);
  expect(viewer.getByText("退出登录")).toBeTruthy();
  fireEvent.click(viewer.getByRole("button", { name: /切换资料库，当前为/ }));
  fireEvent.click(screen.getByText("文集"));
  await screen.findByText(/仍在恢复未保存的更改/);
  const original = fetch;
  vi.stubGlobal("fetch", (path: string, init: RequestInit) =>
    path.endsWith("/libraries/select")
      ? Promise.reject(Error("拒绝切换"))
      : original(path, init),
  );
  fault.detailFailed = false;
  fireEvent.click(screen.getByText("放弃"));
  await screen.findByText(/未能切换资料库/);
  await readerPage(2);
  expect(manifests).toHaveLength(2);
  expect(manifests[1]).toContain("preview=1");
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 700));
    fireEvent(window, new Event("pagehide"));
  });
  expect(progress).toHaveLength(1);
});
