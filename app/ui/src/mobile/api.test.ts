import { afterEach, expect, it, vi } from "vitest";
import {
  createApi,
  type LibraryOption,
  type MobileReadingOperation,
  type MobileReadingSnapshot,
} from "./api";

const library: LibraryOption = {
  libraryUid: "a",
  dataGeneration: "9007199254740993",
  name: "甲",
  icon: "book",
  role: "admin",
  unavailable: false,
  workCount: "1",
};
const context = {
  libraryUid: library.libraryUid,
  dataGeneration: library.dataGeneration,
  selectionEpoch: "9007199254740995",
};
const capabilities = ["multiLibrary", "readingTags"];
const automatic = { kind: "automatic" } as const;
function sample(reader = false): MobileReadingSnapshot {
  return {
    ...context,
    workId: 7,
    revision: "a".repeat(32),
    formal: [],
    suggestions: [{ id: 3, name: "速写", namespace: "content" }],
    candidates: [
      {
        id: "b".repeat(32),
        name: "旅行",
        namespace: "content",
        targetId: 2,
        pendingIds: reader ? [] : [4],
        rawTags: reader ? [] : ["travel"],
        actions: reader ? [] : ["add", "ignore"],
        state: "manual",
        singleOnly: false,
        reason: "",
      },
    ],
    remaining: 1,
    counts: { content: 1 },
    mode: reader ? null : "learning",
    canAutomatic: false,
    status: "ready",
    issues: [],
  };
}
const response = (value: unknown, status = 200) =>
  new Response(JSON.stringify(value), { status });
afterEach(() => {
  vi.unstubAllGlobals();
});
async function connect(
  caps = capabilities,
  role = "admin",
  activeRole = "admin",
) {
  const server = { serverId: "test", sessionId: 1, role, capabilities: caps };
  const fetcher = vi.fn<typeof fetch>().mockResolvedValueOnce(response(server));
  vi.stubGlobal("fetch", fetcher);
  const stale = vi.fn(),
    reset = vi.fn();
  const auth = createApi(reset, undefined, stale);
  const me = await auth.me();
  const list = { ...context, libraries: [{ ...library, role: activeRole }] };
  let selection;
  if (caps.includes("multiLibrary")) {
    fetcher.mockResolvedValueOnce(response(list));
    selection = await auth.libraries();
  }
  const api = auth.bind(me, selection);
  fetcher.mockClear();
  return { api, auth, fetcher, me, selection, stale, reset };
}

it.each([[], ["multiLibrary"], ["readingTags"]].map((caps) => ({ caps })))(
  "旧能力 $caps 隐藏阅读入口，旧建议照常提交",
  async ({ caps }) => {
    const { api, auth, me, selection, fetcher } = await connect(caps);
    expect(api.supportsReadingTags()).toBe(false);
    await expect(api.getReadingTags(7)).rejects.toMatchObject({
      code: "unsupported",
    });
    await expect(
      api.submitReadingTags(sample(), "op", automatic),
    ).rejects.toMatchObject({ code: "unsupported" });
    expect(() => auth.bind({ ...me, capabilities }, selection)).toThrow();
    expect(fetcher).not.toHaveBeenCalled();
    fetcher.mockResolvedValueOnce(new Response(null, { status: 204 }));
    await api.acceptTag(7, 3);
    expect(fetcher.mock.calls[0][0]).toBe("/api/v1/works/7/tags/3/accept");
  },
);

it.each([
  ["reader", "admin"],
  ["admin", "reader"],
])("会话 %s 库授权 %s 只读，不发自动操作", async (role, active) => {
  const { api, fetcher } = await connect(capabilities, role, active);
  expect(api.supportsReadingTags()).toBe(true);
  fetcher.mockResolvedValueOnce(response(sample(true)));
  const snapshot = await api.getReadingTags(7);
  expect(snapshot).toEqual(sample(true));
  await expect(
    api.submitReadingTags(snapshot, "op", automatic),
  ).rejects.toMatchObject({ status: 403 });
  expect(fetcher).toHaveBeenCalledTimes(1);
  expect(fetcher).toHaveBeenCalledWith(
    "/api/v1/works/7/reading-tags",
    expect.objectContaining({
      method: "GET",
      credentials: "same-origin",
      cache: "no-store",
      headers: {
        "X-Library-Uid": "a",
        "X-Data-Generation": context.dataGeneration,
        "X-Selection-Epoch": context.selectionEpoch,
      },
    }),
  );
});

it("同作笔记、选择、重读依次执行，提交只发入队时的操作，无自动重试", async () => {
  const { api, fetcher } = await connect();
  fetcher.mockResolvedValueOnce(response(sample()));
  const snapshot = await api.getReadingTags(7);
  let finish!: (r: Response) => void;
  const updated = {
    ...sample(),
    revision: "c".repeat(32),
    remaining: 0,
    candidates: [],
    counts: {},
  };
  fetcher
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    )
    .mockResolvedValueOnce(
      response({ snapshot: updated, applied: "committed", prompts: [2] }),
    )
    .mockResolvedValueOnce(response(updated));
  const note = api.setWorkNotes(7, "标记");
  const ids = [snapshot.candidates[0].id];
  const submit = api.submitReadingTags(snapshot, "op", {
    kind: "select",
    action: "add",
    ids,
  });
  ids.push("later");
  const reload = api.getReadingTags(7);
  expect(fetcher).toHaveBeenCalledTimes(2);
  finish(response({ notes: "标记", notesUpdatedAt: 2 }));
  await note;
  expect((await submit).snapshot).toEqual(updated);
  expect(await reload).toEqual(updated);
  expect(fetcher.mock.calls.map(([path]) => path)).toEqual([
    "/api/v1/works/7/reading-tags",
    "/api/v1/works/7/notes",
    "/api/v1/works/7/reading-tags/actions",
    "/api/v1/works/7/reading-tags",
  ]);
  const init = fetcher.mock.calls[2][1]!;
  expect(init.method).toEqual("POST");
  expect(JSON.parse(String(init.body))).toEqual({
    operationId: "op",
    revision: snapshot.revision,
    action: { kind: "select", action: "add", ids: [snapshot.candidates[0].id] },
  });
});

it("显式自动操作与答复保留原操作号，重复请求按服务端结果处理", async () => {
  const { api, fetcher } = await connect();
  const source = { ...sample(), canAutomatic: true };
  fetcher.mockResolvedValueOnce(response(source));
  const snapshot = await api.getReadingTags(7);
  expect(fetcher).toHaveBeenCalledTimes(1);
  for (const applied of ["committed", "replay"]) {
    fetcher.mockResolvedValueOnce(
      response({ snapshot: sample(), applied, prompts: [] }),
    );
    expect(
      (await api.submitReadingTags(snapshot, "auto-1", automatic)).applied,
    ).toBe(applied);
  }
  expect(fetcher.mock.calls[1][1]?.body).toEqual(
    fetcher.mock.calls[2][1]?.body,
  );
  const action = {
    kind: "respond",
    original: "previous",
    tag: 2,
    answer: "later",
  } as const;
  fetcher.mockResolvedValueOnce(
    response({ snapshot: sample(), applied: "committed", prompts: [] }),
  );
  await api.submitReadingTags(snapshot, "answer-1", action);
  expect(JSON.parse(String(fetcher.mock.calls[3][1]?.body)).action).toEqual(
    action,
  );
});

it("拒绝传入额外证据、管理动作、重复项、伪造快照和非安全整数", async () => {
  const { api, fetcher } = await connect();
  fetcher.mockResolvedValueOnce(response(sample()));
  const snapshot = await api.getReadingTags(7);
  for (const action of [
    { kind: "automatic", role: "admin" },
    { kind: "configure" },
    { kind: "select", action: "clarify", ids: ["x"] },
    { kind: "select", action: "add", ids: ["x"], targetId: 4 },
    { kind: "select", action: "add", ids: ["x"] },
    { kind: "select", action: "block", ids: [snapshot.candidates[0].id] },
    { kind: "select", action: "add", ids: ["x", "x"] },
    {
      kind: "respond",
      original: "a",
      tag: Number.MAX_SAFE_INTEGER + 1,
      answer: "favorite",
    },
  ])
    await expect(
      api.submitReadingTags(snapshot, "op", action as MobileReadingOperation),
    ).rejects.toMatchObject({ status: 400 });
  await expect(
    api.getReadingTags(Number.MAX_SAFE_INTEGER + 1),
  ).rejects.toMatchObject({ status: 400 });
  await expect(
    api.submitReadingTags({ ...snapshot }, "op", automatic),
  ).rejects.toMatchObject({ status: 409 });
  expect(fetcher).toHaveBeenCalledTimes(1);
});

it("同号异库响应、晚到写入、旧队列和新绑定复用旧快照全部拒绝", async () => {
  const { api, auth, me, selection, fetcher } = await connect();
  fetcher
    .mockResolvedValueOnce(response({ ...sample(), libraryUid: "b" }))
    .mockResolvedValueOnce(response(sample()));
  await expect(api.getReadingTags(7)).rejects.toMatchObject({
    code: "stale_context",
  });
  const snapshot = await api.getReadingTags(7);
  let finish!: (r: Response) => void;
  fetcher.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const first = api.submitReadingTags(snapshot, "op", automatic);
  const second = api.submitReadingTags(snapshot, "later", automatic);
  const next = auth.bind(me, selection);
  finish(response({ snapshot: sample(), applied: "committed", prompts: [] }));
  for (const operation of [
    first,
    second,
    next.submitReadingTags(snapshot, "new", automatic),
  ])
    await expect(operation).rejects.toMatchObject({ code: "stale_context" });
  expect(fetcher).toHaveBeenCalledTimes(3);
});

it("权限核验撤回能力后作废整个队列，旧会话不能重开入口", async () => {
  const { api, auth, me, selection, fetcher } = await connect();
  fetcher.mockResolvedValueOnce(response(sample()));
  const snapshot = await api.getReadingTags(7);
  let finish!: (r: Response) => void;
  fetcher.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const first = api.ignoreTag(7, 3);
  const queued = api.submitReadingTags(snapshot, "waiting", automatic);
  fetcher.mockResolvedValueOnce(
    response({ ...me, capabilities: ["multiLibrary"] }),
  );
  await auth.me();
  expect(api.supportsReadingTags()).toBe(false);
  expect(() => auth.bind(me, selection)).toThrow();
  finish(new Response(null, { status: 204 }));
  await expect(first).rejects.toMatchObject({ code: "stale_context" });
  await expect(queued).rejects.toMatchObject({ code: "stale_context" });
  expect(fetcher).toHaveBeenCalledTimes(3);
});

it.each([
  [401, "unauthorized"],
  [403, "forbidden"],
  [409, "stale_context"],
  [409, "conflict"],
] as const)(
  "服务端 %s %s 保留错误，只在上下文失效时清理绑定",
  async (status, code) => {
    const { api, fetcher, stale, reset } = await connect();
    fetcher
      .mockResolvedValueOnce(response(sample()))
      .mockResolvedValueOnce(
        response({ error: { code, message: "失败" } }, status),
      );
    const snapshot = await api.getReadingTags(7);
    await expect(
      api.submitReadingTags(snapshot, "op", automatic),
    ).rejects.toMatchObject({ status, code });
    expect(api.supportsReadingTags()).toBe(code === "conflict");
    expect(reset).toHaveBeenCalledTimes(status === 401 ? 1 : 0);
    expect(stale).toHaveBeenCalledTimes(
      status === 403 || code === "stale_context" ? 1 : 0,
    );
    expect(fetcher).toHaveBeenCalledTimes(2);
  },
);
