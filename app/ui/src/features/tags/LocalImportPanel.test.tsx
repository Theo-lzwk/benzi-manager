import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { LocalImportSample, LocalImportStatus } from "../../ipc";
import { FeedbackContext } from "../../state/feedback";
import { LocalImportPanel } from "./LocalImportPanel";
import { invalidatePreview, samePreview } from "./PreviewSession";

const sample: LocalImportSample = {
  token: "sample-v1",
  total: 40,
  counts: {
    checked: 1,
    valid: 1,
    existing: 0,
    blocked: 0,
    pending: 1,
    added: 0,
    conflicts: 0,
    failed: 0,
    skipped: 1,
  },
  works: [
    {
      workId: 1,
      title: "合成作品",
      editions: [
        { editionId: 7, source: "comic_info", status: "ok", reason: "" },
      ],
      tags: [
        {
          rawTag: "artist:alpha",
          name: "甲",
          namespace: "author",
          action: "pending",
          reason: "",
        },
        {
          rawTag: "invalid:unknown",
          name: "unknown",
          namespace: "",
          action: "skipped",
          reason: "unknown_namespace",
        },
      ],
    },
  ],
};
function mount({
  preview = sample,
  libraryUid = "one",
  revision = 7,
  switchSample = false,
  blockedWords = [] as string[],
  blockedName = "",
  stale = false,
  batch = "",
  records = false,
  onScan = false,
  selected = [] as number[],
  hold = undefined as Promise<void> | undefined,
  holdRecalculation = undefined as Promise<void> | undefined,
  cancellation = undefined as Promise<void> | undefined,
  progressId = "",
} = {}) {
  let state: LocalImportStatus = {
    libraryUid,
    revision,
    enabled: true,
    autoConfirmed: false,
    onScan,
    rules: {
      archives: false,
      author: "pending",
      circle: "pending",
      ip: "pending",
      character: "pending",
      language: "pending",
      content: "pending",
      attribute: "pending",
    },
    batches: batch
      ? [
          {
            id: 3,
            createdAt: 1000,
            scope: "sample",
            counts: sample.counts,
            state: batch,
            total: 1,
          },
        ]
      : [],
  };
  const report = vi.fn();
  const notify = vi.fn();
  const invoke = vi.fn((name: string, payload?: unknown) => {
    const args = (payload as { args: Record<string, unknown> } | undefined)
      ?.args;
    switch (name) {
      case "local_import_status":
        return state;
      case "roots_list":
        return [
          { id: 4, displayName: "合成目录", online: true, enabled: true },
        ];
      case "local_import_folders":
        return ["目录", "目录/子层"];
      case "local_import_progress":
        return { checkId: progressId, checked: 13, total: 40 };
      case "local_import_cancel_check":
        return cancellation ?? null;
      case "local_import_discover":
      case "local_import_recalculate": {
        const result = {
          sample:
            name === "local_import_recalculate"
              ? {
                  ...preview,
                  token: "recalculated",
                  works: switchSample
                    ? preview.works.map((w) => ({ ...w, workId: 91 }))
                    : preview.works,
                }
              : preview,
          validWorks: preview.works.length ? 36 : 0,
          skipped: 0,
          missing: preview.works.length ? 3 : 39,
          abnormal: 1,
          issues: [
            {
              ...sample.works[0],
              editions: [
                {
                  editionId: 7,
                  source: "",
                  status: "failed",
                  reason: "encoding",
                },
              ],
            },
          ],
        };
        const wait =
          name === "local_import_discover" ? hold : holdRecalculation;
        return wait ? wait.then(() => result) : result;
      }
      case "local_mapping_list":
        return blockedWords.map((rawTag) => ({
          rawTag,
          action: "block",
          name: blockedName || null,
          namespace: blockedName ? "author" : null,
        }));
      case "tags_list":
      case "local_mapping_save":
        return [];
      case "local_import_save":
        state = { ...state, ...args, autoConfirmed: true };
        return state;
      case "local_import_execute":
        if (stale)
          throw {
            code: "conflict",
            retryable: false,
            message: "冲突",
            detail: null,
          };
        return { batchId: 3 };
      case "local_import_undo":
        return { removable: 1, protected: 2 };
      case "local_import_control":
        return null;
      default:
        throw Error("unexpected " + name);
    }
  });
  mockIPC(invoke);
  const panel = (rawRevision: number) => (
    <FeedbackContext.Provider value={{ report, notify, mountToasts: vi.fn() }}>
      <LocalImportPanel
        rawRevision={rawRevision}
        selected={selected}
        records={records}
        revision={0}
        changed={() => {}}
      />
    </FeedbackContext.Provider>
  );
  const view = render(panel(0));
  return {
    verify: () => view.rerender(panel(1)),
    report,
    notify,
    changeRules: () => {
      state = { ...state, revision: revision + 1 };
    },
    addScanBatch: () => {
      state = {
        ...state,
        batches: [
          {
            id: 5,
            createdAt: 2000,
            scope: "scan",
            counts: sample.counts,
            state: "queued",
            total: 1,
          },
        ],
      };
    },
    calls: (command: string) =>
      invoke.mock.calls
        .filter(([name]) => name === command)
        .map(([, payload]) => payload),
  };
}

afterEach(() => {
  cleanup();
  clearMocks();
  invalidatePreview();
  localStorage.clear();
});
async function click(name: string | RegExp) {
  const button = await screen.findByRole("button", { name });
  await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
  fireEvent.click(button);
}

function deferred() {
  let finish!: () => void;
  let fail!: () => void;
  const hold = new Promise<void>((resolve, reject) => {
    finish = resolve;
    fail = () => reject(Error("synthetic"));
  });
  return { hold, finish, fail };
}

test("检查连点和反复切页不重复提交，离页完成后继续原书架范围", async () => {
  const task = deferred();
  const first = mount({ selected: [2, 3], hold: task.hold });
  const start = await screen.findByRole("button", { name: "检查并预览" });
  fireEvent.click(start);
  fireEvent.click(start);
  await waitFor(() =>
    expect(first.calls("local_import_discover")).toHaveLength(1),
  );
  const [{ args }] = first.calls("local_import_discover") as {
    args: { checkId: string };
  }[];
  cleanup();
  mount({ records: true, progressId: args.checkId });
  await screen.findByText(/13 \/ 40 部/);
  cleanup();
  const middle = mount({ progressId: args.checkId });
  await screen.findByText(/13 \/ 40 部/);
  expect(screen.getByLabelText("检查范围")).toHaveProperty(
    "value",
    "selection",
  );
  const locked = screen.getByRole("button", { name: "检查并预览" });
  expect(locked).toHaveProperty("disabled", true);
  fireEvent.click(locked);
  expect(middle.calls("local_import_discover")).toHaveLength(0);
  cleanup();
  await act(async () => task.finish());
  const last = mount();
  await click("继续预览");
  await screen.findByText(/抽样预览 ·/);
  expect(last.calls("local_import_recalculate")).toEqual([
    {
      args: {
        selection: expect.objectContaining({ workIds: [2, 3] }),
        token: sample.token,
      },
    },
  ]);
  expect(last.calls("local_import_discover")).toHaveLength(0);
  expect(last.calls("local_import_execute")).toHaveLength(0);
});

test("重新检查切页取消只作用于本次，迟到成功不留预览，允许再次检查", async () => {
  mount();
  await click("检查并预览");
  await click("关闭预览");
  cleanup();
  const task = deferred();
  const first = mount({ hold: task.hold });
  await click("重新检查");
  await waitFor(() =>
    expect(first.calls("local_import_discover")).toHaveLength(1),
  );
  const [{ args }] = first.calls("local_import_discover") as {
    args: { checkId: string };
  }[];
  cleanup();
  const second = mount();
  await click("取消检查");
  expect(second.calls("local_import_cancel_check")).toEqual([
    { args: { libraryUid: "one", checkId: args.checkId } },
  ]);
  expect(screen.getByRole("button", { name: "正在取消…" })).toHaveProperty(
    "disabled",
    true,
  );
  await act(async () => task.finish());
  await screen.findByText(/已取消检查/);
  expect(screen.queryByText("继续预览")).toBeNull();
  await click("检查并预览");
  await screen.findByText(/抽样预览 ·/);
  expect(second.calls("local_import_discover")).toHaveLength(1);
  expect(second.calls("local_import_execute")).toHaveLength(0);
});

test("离页失败保留检查范围并可重试", async () => {
  const task = deferred();
  const first = mount({ hold: task.hold, selected: [3] });
  await click("检查并预览");
  await waitFor(() =>
    expect(first.calls("local_import_discover")).toHaveLength(1),
  );
  cleanup();
  await act(async () => task.fail());
  const next = mount();
  await screen.findByText(/检查失败/);
  await click("重试检查");
  await screen.findByText(/抽样预览 ·/);
  expect(next.calls("local_import_discover")).toEqual([
    { args: expect.objectContaining({ workIds: [3] }) },
  ]);
});

test("切换资料库后旧任务迟到不能替换当前库结果", async () => {
  const task = deferred();
  const first = mount({ hold: task.hold });
  await click("检查并预览");
  await waitFor(() =>
    expect(first.calls("local_import_discover")).toHaveLength(1),
  );
  cleanup();
  const second = mount({
    libraryUid: "two",
    preview: { ...sample, token: "second" },
  });
  await click("检查并预览");
  await click("关闭预览");
  await act(async () => task.finish());
  await click("继续预览");
  await screen.findByText(/抽样预览 ·/);
  expect(second.calls("local_import_recalculate")).toEqual([
    { args: expect.objectContaining({ token: "second" }) },
  ]);
});

test.each(["finish", "fail"] as const)(
  "离页后的旧重算 %s 不覆盖或清除新预览",
  async (settle) => {
    const task = deferred();
    const first = mount({ holdRecalculation: task.hold });
    await click("检查并预览");
    await click("关闭预览");
    await click("继续预览");
    await waitFor(() =>
      expect(first.calls("local_import_recalculate")).toHaveLength(1),
    );
    cleanup();
    const next = mount({ preview: { ...sample, token: "fresh" } });
    await click("重新检查");
    await click("关闭预览");
    await act(async () => task[settle]());
    await click("继续预览");
    await screen.findByText(/抽样预览 ·/);
    expect(next.calls("local_import_recalculate")).toEqual([
      { args: expect.objectContaining({ token: "fresh" }) },
    ]);
  },
);

test("检查期间规则改变后丢弃结果，名称和原词始终可核对", async () => {
  const task = deferred();
  const first = mount({ hold: task.hold });
  await click("检查并预览");
  await waitFor(() =>
    expect(first.calls("local_import_discover")).toHaveLength(1),
  );
  first.changeRules();
  await act(async () => task.finish());
  await screen.findByText(/范围、规则或批次已变化/);
  expect(screen.queryByText("继续预览")).toBeNull();
  await click("重试检查");
  const row = (await screen.findByText("甲")).closest(".import-grid");
  expect(row?.querySelector("strong")?.textContent).toBe("甲");
  expect(row?.querySelector("small")?.textContent).toBe("artist:alpha");
});

test("按目录抽样保持只读，首次自动采纳必须明确确认", async () => {
  const { calls } = mount();
  fireEvent.change(await screen.findByLabelText("检查范围"), {
    target: { value: "root" },
  });
  await screen.findByText("合成目录");
  fireEvent.change(screen.getByLabelText("选择根目录"), {
    target: { value: "4" },
  });
  await click("检查并预览");
  await screen.findByText(/抽样预览 ·/);
  expect(calls("local_import_discover")).toEqual([
    {
      args: {
        libraryUid: "one",
        checkId: expect.any(String),
        rootId: 4,
        directory: null,
        recursive: true,
        workIds: [],
        excludedRawTags: [],
      },
    },
  ]);
  expect(calls("local_import_save")).toEqual([]);
  expect(calls("local_import_execute")).toEqual([]);
  await click("关闭预览");
  await click("自动打 Tag 规则");
  await click("推荐");
  await click("保存规则");
  await click("取消");
  expect(calls("local_import_save")).toEqual([]);
  await click("保存规则");
  await click("确认保存");
  await waitFor(() =>
    expect(calls("local_import_save")).toEqual([
      {
        args: expect.objectContaining({
          confirmAuto: true,
          rules: expect.objectContaining({
            author: "auto",
            content: "pending",
          }),
        }),
      },
    ]),
  );
});

test("无有效作品保留异常明细且不允许扩大范围", async () => {
  const { calls } = mount({ preview: { ...sample, works: [] } });
  await click("检查并预览");
  await click("异常明细");
  await screen.findByText(/不支持的编码/);
  expect(
    screen.queryByRole("button", { name: /仅导入样本|扩大到所选范围/ }),
  ).toBeNull();
  expect(calls("local_import_execute")).toEqual([]);
});

test("子目录先明确选定，仅本层检查，取消勾选仅本次排除，按新凭据扩大范围", async () => {
  const { calls } = mount();
  fireEvent.change(await screen.findByLabelText("检查范围"), {
    target: { value: "folder" },
  });
  await screen.findByText("合成目录");
  fireEvent.change(screen.getByLabelText("选择根目录"), {
    target: { value: "4" },
  });
  await screen.findByText("目录/子层");
  expect(screen.getByRole("button", { name: "检查并预览" })).toHaveProperty(
    "disabled",
    true,
  );
  fireEvent.change(screen.getByLabelText("选择相对子目录"), {
    target: { value: "目录/子层" },
  });
  await click("检查并预览");
  fireEvent.click(await screen.findByLabelText("本次包含 artist:alpha"));
  const selection = {
    libraryUid: "one",
    rootId: 4,
    directory: "目录/子层",
    recursive: false,
    workIds: [],
    excludedRawTags: ["artist:alpha"],
  };
  await waitFor(() =>
    expect(calls("local_import_recalculate")).toEqual([
      { args: { selection, token: "sample-v1" } },
    ]),
  );
  expect(calls("local_mapping_save")).toEqual([]);
  await click(/扩大到所选范围/);
  await click("确认扩大范围");
  await waitFor(() =>
    expect(calls("local_import_execute")).toEqual([
      { args: { selection, token: "recalculated", full: true } },
    ]),
  );
});

test("书架选择保留样本，普通词可手工命名，重算保持搜索，批量屏蔽限筛选结果", async () => {
  const { calls } = mount({ selected: [6, 9] });
  await click("检查并预览");
  const search = await screen.findByLabelText("筛选原词");
  expect(calls("local_import_discover")).toEqual([
    { args: expect.objectContaining({ workIds: [6, 9], rootId: null }) },
  ]);
  fireEvent.change(search, { target: { value: "unknown" } });
  await click("修改次级 Tag invalid:unknown");
  fireEvent.change(screen.getByLabelText("请选择分类"), {
    target: { value: "content" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "新词" },
  });
  await click("保存次级 Tag");
  await click("确认保存次级 Tag");
  await screen.findByText("已记住规则，并按原样本重新计算。");
  expect(calls("local_mapping_save")).toEqual([
    {
      args: {
        libraryUid: "one",
        revision: 7,
        cancelBatchIds: [],
        changes: [
          {
            rawTag: "invalid:unknown",
            name: "新词",
            namespace: "content",
            action: "map",
          },
        ],
      },
    },
  ]);
  expect(search).toHaveProperty("value", "unknown");
  await click("批量屏蔽");
  expect(calls("local_mapping_save")).toHaveLength(1);
  await click("确认屏蔽");
  await waitFor(() =>
    expect(calls("local_mapping_save").at(-1)).toEqual({
      args: {
        libraryUid: "one",
        revision: 7,
        cancelBatchIds: [],
        changes: [
          {
            rawTag: "invalid:unknown",
            name: null,
            namespace: null,
            action: "block",
          },
        ],
      },
    }),
  );
  expect(calls("local_import_discover")).toHaveLength(1);
});

test("旧预览被后端拒绝后清空，不静默扩大或重复执行", async () => {
  const { calls, report } = mount({ stale: true });
  await click("检查并预览");
  await click(/仅导入样本/);
  await click("确认导入");
  await waitFor(() =>
    expect(report).toHaveBeenCalledWith(
      expect.objectContaining({ message: expect.stringContaining("重新预览") }),
    ),
  );
  expect(calls("local_import_execute")).toEqual([
    { args: expect.objectContaining({ full: false }) },
  ]);
  expect(screen.queryByText(/抽样预览 ·/)).toBeNull();
});

test("重试仅针对失败项，撤销先查保护项再单独确认", async () => {
  const { calls, notify } = mount({ batch: "partial", records: true });
  await click("重试失败项");
  await waitFor(() =>
    expect(calls("local_import_control")).toEqual([
      { args: { libraryUid: "one", batchId: 3, action: "retry" } },
    ]),
  );
  await click("预览撤销");
  await screen.findByText(/可撤回 1 项，保留 2 项/);
  expect(calls("local_import_undo")).toEqual([
    { args: { libraryUid: "one", batchId: 3, confirm: false } },
  ]);
  await click("确认撤销");
  await screen.findByText("已撤回 1 项，保留 2 项");
  expect(notify).not.toHaveBeenCalled();
  await waitFor(() =>
    expect(calls("local_import_undo").at(-1)).toEqual({
      args: { libraryUid: "one", batchId: 3, confirm: true },
    }),
  );
});

test.each(["监控新增", "部分失败"])(
  "%s批次在保存规则前确认，取消时不提交",
  async (kind) => {
    const { calls, addScanBatch } = mount({
      onScan: kind === "监控新增",
      batch: kind === "部分失败" ? "partial" : "",
    });
    await click("自动打 Tag 规则");
    const mode = await screen.findByLabelText("作者导入方式");
    if (kind === "监控新增") addScanBatch();
    fireEvent.change(mode, { target: { value: "skip" } });
    await click("保存规则");
    const dialog = within(
      await screen.findByRole("dialog", { name: "修改本地元数据设置" }),
    );
    expect(
      dialog.getByText(
        /取消尚未完成的批次.*后台扫描.*部分失败的批次将无法重试/,
      ),
    ).toBeTruthy();
    await click("取消");
    expect(calls("local_import_save")).toEqual([]);
    await click("保存规则");
    await click("确认保存");
    await screen.findByText("已保存本地元数据设置");
    expect(calls("local_import_save")).toHaveLength(1);
  },
);

test("预览内修改规则时复用样本，改压缩包检查范围时需重新发现", async () => {
  const { calls } = mount();
  await click("检查并预览");
  const search = await screen.findByLabelText("筛选原词");
  fireEvent.change(search, { target: { value: "alpha" } });
  await click("分类规则");
  await click("推荐");
  await click("保存规则");
  await click("确认保存");
  await screen.findByText("已记住规则，并按原样本重新计算。");
  expect(calls("local_import_recalculate")).toHaveLength(1);
  expect(screen.getByLabelText("筛选原词")).toHaveProperty("value", "alpha");
  await click("分类规则");
  fireEvent.click(screen.getByRole("switch", { name: "检查 ZIP / CBZ" }));
  await click("保存规则");
  await screen.findByText("已保存本地元数据设置");
  expect(screen.queryByLabelText("筛选原词")).toBeNull();
  expect(calls("local_import_recalculate")).toHaveLength(1);
  expect(calls("local_import_discover")).toHaveLength(1);
});

test("仅真实原词屏蔽可恢复，忽略模糊关键词与单作品否决分别提示", async () => {
  const base = sample.works[0];
  const blocked = { ...base.tags[0], action: "blocked", reason: "blocked" };
  const { calls } = mount({
    blockedWords: ["artist:Beta"],
    preview: {
      ...sample,
      works: [
        {
          ...base,
          tags: [
            blocked,
            { ...blocked, rawTag: "artist:beta" },
            { ...blocked, rawTag: "artist:gamma", reason: "rejected" },
          ],
        },
      ],
    },
  });
  await click("检查并预览");
  await screen.findByText(
    /请到「词库与规则 → Tag管理 → 更多规则 → 模糊关键词」处理/,
  );
  expect(screen.queryByLabelText("取消屏蔽 artist:alpha")).toBeNull();
  expect(screen.queryByLabelText("取消屏蔽 artist:gamma")).toBeNull();
  expect(screen.getByText(/曾被拒绝或手动移除/)).toBeTruthy();
  expect(screen.getByLabelText("修改次级 Tag artist:alpha")).toBeTruthy();
  expect(calls("local_mapping_save")).toEqual([]);
  await click("取消屏蔽 artist:beta");
  await click("确认取消屏蔽");
  await waitFor(() =>
    expect(calls("local_mapping_save")).toEqual([
      {
        args: {
          libraryUid: "one",
          revision: 7,
          cancelBatchIds: [],
          changes: [
            {
              rawTag: "artist:beta",
              name: null,
              namespace: null,
              action: "clear",
            },
          ],
        },
      },
    ]),
  );
});
test.each([true, false])(
  "同词保留历史对照并优先展示自动采纳目标，禁止批量改分类，旧作在前 · %s",
  async (first) => {
    const base = sample.works[0];
    const prior = {
      ...base,
      tags: [
        {
          ...base.tags[0],
          name: "旧名称",
          action: "existing",
          reason: "previous_mapping",
        },
      ],
    };
    const fresh = {
      ...base,
      workId: 2,
      tags: [
        {
          ...base.tags[0],
          namespace: "content",
          name: "新名称",
          action: "auto",
        },
      ],
    };
    const { calls } = mount({
      preview: { ...sample, works: first ? [prior, fresh] : [fresh, prior] },
    });
    await click("检查并预览");
    const row = (await screen.findByText("新名称")).closest(".import-grid")!;
    expect(row.querySelector("strong")?.textContent).toBe("新名称");
    expect(row.textContent).toContain("内容");
    expect(row.textContent).toContain("自动采纳");
    expect(row.textContent).toContain("沿用 · 作者 · 旧名称（已有）");
    const batch = screen.getByLabelText("批量改分类");
    expect(batch).toHaveProperty("disabled", true);
    fireEvent.change(batch, { target: { value: "ip" } });
    expect(screen.queryByText("确认修改分类")).toBeNull();
    fireEvent.change(screen.getByLabelText("筛选原词"), {
      target: { value: "旧名称" },
    });
    await click("修改次级 Tag artist:alpha");
    expect(screen.getByLabelText("Tag 名称")).toHaveProperty("value", "新名称");
    expect(calls("local_mapping_save")).toEqual([]);
  },
);

test.each([{ selected: [] }, { selected: [1, 2] }])(
  "书架入口 $selected 关闭后跨页恢复原样本、目录、排除、筛选和滚动位置，重新检查清空排除",
  async ({ selected }) => {
    const first = mount({ selected });
    fireEvent.change(await screen.findByLabelText("检查范围"), {
      target: { value: "folder" },
    });
    await screen.findByText("合成目录");
    fireEvent.change(screen.getByLabelText("选择根目录"), {
      target: { value: "4" },
    });
    await screen.findByText("目录/子层");
    fireEvent.change(screen.getByLabelText("选择相对子目录"), {
      target: { value: "目录" },
    });
    await click("检查并预览");
    fireEvent.click(await screen.findByLabelText("本次包含 artist:alpha"));
    await screen.findByText("本次排除");
    fireEvent.change(screen.getByLabelText("筛选原词"), {
      target: { value: "甲" },
    });
    fireEvent.change(screen.getByLabelText("筛选处理方式"), {
      target: { value: "excluded" },
    });
    fireEvent.change(screen.getByLabelText("全部分类"), {
      target: { value: "author" },
    });
    const body = () =>
      screen.getByLabelText("筛选原词").closest(".import-body")!;
    body().scrollTop = 84;
    await click("关闭预览");
    expect(first.calls("local_import_discover")).toHaveLength(1);
    expect(first.calls("local_import_execute")).toHaveLength(0);
    cleanup();
    const second = mount({ selected });
    await click("继续预览");
    expect(await screen.findByLabelText("筛选原词")).toHaveProperty(
      "value",
      "甲",
    );
    expect(screen.getByLabelText("筛选处理方式")).toHaveProperty(
      "value",
      "excluded",
    );
    expect(screen.getByLabelText("全部分类")).toHaveProperty("value", "author");
    expect(body().scrollTop).toBe(84);
    expect(screen.getByLabelText("本次包含 artist:alpha")).toHaveProperty(
      "checked",
      false,
    );
    expect(second.calls("local_import_discover")).toHaveLength(0);
    expect(second.calls("local_import_recalculate")).toEqual([
      {
        args: {
          selection: expect.objectContaining({
            directory: "目录",
            rootId: 4,
            excludedRawTags: ["artist:alpha"],
          }),
          token: "recalculated",
        },
      },
    ]);
    await click("关闭预览");
    await click("重新检查");
    expect(await screen.findByLabelText("筛选原词")).toHaveProperty(
      "value",
      "",
    );
    expect(second.calls("local_import_discover")).toEqual([
      {
        args: expect.objectContaining({
          directory: "目录",
          rootId: 4,
          excludedRawTags: [],
        }),
      },
    ]);
    expect(second.calls("local_import_execute")).toHaveLength(0);
  },
);

test.each(["库", "书架已选", "范围", "规则", "批次", "样本"])(
  "%s变更后旧预览不可继续",
  async (kind) => {
    const first = mount({ selected: [1], switchSample: kind === "样本" });
    await click("检查并预览");
    await click("关闭预览");
    if (kind === "库" || kind === "书架已选") {
      cleanup();
      mount(kind === "库" ? { libraryUid: "two" } : { selected: [2] });
    } else if (kind === "范围") {
      fireEvent.change(screen.getByLabelText("检查范围"), {
        target: { value: "all" },
      });
    } else {
      if (kind === "规则") first.changeRules();
      if (kind === "批次") first.addScanBatch();
      await click("继续预览");
      await screen.findByText(/已变化，请重新预览/);
    }
    await screen.findByRole("button", { name: "检查并预览" });
    expect(screen.queryByRole("button", { name: "继续预览" })).toBeNull();
    expect(screen.queryByLabelText("筛选原词")).toBeNull();
    expect(first.calls("local_import_execute")).toHaveLength(0);
  },
);

test("提交前批次刚变化时终止，不复用已确认凭据", async () => {
  const { addScanBatch, calls } = mount();
  await click("检查并预览");
  await click(/扩大到所选范围/);
  addScanBatch();
  await click("确认扩大范围");
  await screen.findByText(/已变化，请重新预览/);
  expect(calls("local_import_execute")).toHaveLength(0);
  expect(screen.queryByRole("button", { name: "继续预览" })).toBeNull();
});

test("记住屏蔽只作用于当前库单词，不跳过批量、跨库及有任务时的取消确认", async () => {
  const { calls } = mount();
  await click("检查并预览");
  await click("屏蔽 artist:alpha");
  await screen.findByText(/词库与规则 → 屏蔽管理/);
  fireEvent.click(screen.getByLabelText(/不再提醒/));
  await click("确认屏蔽");
  await screen.findByText(/已记住规则/);
  await click("屏蔽 invalid:unknown");
  await waitFor(() => expect(calls("local_mapping_save")).toHaveLength(2));
  await click("批量屏蔽");
  expect(screen.getByText("确认屏蔽")).toBeTruthy();
  expect(screen.queryByLabelText(/不再提醒/)).toBeNull();
  await click("取消");
  cleanup();
  const batch = mount({ batch: "partial" });
  await click("检查并预览");
  await click("屏蔽 artist:alpha");
  await screen.findByText(/同时取消 1 个未完成的批次.*#3/);
  expect(screen.queryByLabelText(/不再提醒/)).toBeNull();
  await click("取消");
  expect(batch.calls("local_mapping_save")).toHaveLength(0);
  await click("屏蔽 artist:alpha");
  await click("确认屏蔽");
  await waitFor(() =>
    expect(batch.calls("local_mapping_save")).toEqual([
      { args: expect.objectContaining({ revision: 7, cancelBatchIds: [3] }) },
    ]),
  );
  cleanup();
  const other = mount({ libraryUid: "two" });
  await click("检查并预览");
  await click("屏蔽 artist:alpha");
  expect(screen.getByLabelText(/不再提醒/)).toBeTruthy();
  expect(other.calls("local_mapping_save")).toHaveLength(0);
});

test("屏蔽和排除重叠时保留自定义译名，只能恢复后再编辑", async () => {
  const work = sample.works[0];
  const rawTag = "artist:alpha";
  const { calls } = mount({
    blockedWords: [rawTag],
    blockedName: "甲的新译名",
    preview: {
      ...sample,
      works: [
        {
          ...work,
          tags: [
            {
              ...work.tags[0],
              name: "alpha",
              action: "excluded",
              reason: "excluded",
            },
          ],
        },
      ],
    },
  });
  await click("检查并预览");
  const row = (await screen.findByText("甲的新译名")).closest(".import-grid")!;
  expect(row.getAttribute("data-blocked")).toBe("true");
  expect(
    screen.getByLabelText("取消屏蔽 artist:alpha").querySelector("svg"),
  ).toBeTruthy();
  expect(screen.queryByLabelText("修改次级 Tag artist:alpha")).toBeNull();
  expect(screen.getByLabelText("批量改分类")).toHaveProperty("disabled", true);
  expect(screen.getByRole("button", { name: "批量屏蔽" })).toHaveProperty(
    "disabled",
    true,
  );
  fireEvent.click(screen.getByLabelText("本次包含 artist:alpha"));
  await screen.findByText("已屏蔽 · 本次排除");
  expect(screen.getByText("甲的新译名")).toBeTruthy();
  expect(calls("local_mapping_save")).toHaveLength(0);
});

test("书架入口选全库后仅原选择集合可以跨页继续预览", async () => {
  mount({ selected: [1, 2] });
  fireEvent.change(await screen.findByLabelText("检查范围"), {
    target: { value: "all" },
  });
  await click("检查并预览");
  await click("关闭预览");
  cleanup();
  mount({ selected: [2, 1] });
  await screen.findByRole("button", { name: "继续预览" });
  expect(screen.getByLabelText("检查范围")).toHaveProperty("value", "all");
  cleanup();
  mount({ selected: [1, 3] });
  await screen.findByRole("button", { name: "检查并预览" });
  expect(screen.queryByRole("button", { name: "继续预览" })).toBeNull();
});

test("原词改动只识别当时的同库检查及其派生预览，新检查与其他库独立", async () => {
  const task = deferred();
  const entry = mount({ hold: task.hold });
  await click("检查并预览");
  await waitFor(() =>
    expect(entry.calls("local_import_discover")).toHaveLength(1),
  );
  const matches = samePreview("one");
  expect(samePreview("two")()).toBe(false);
  expect(matches()).toBe(true);
  await act(async () => task.finish());
  await click("关闭预览");
  expect(matches()).toBe(true);
  await click("继续预览");
  await click("关闭预览");
  expect(matches()).toBe(true);
  await click("重新检查");
  await click("关闭预览");
  expect(matches()).toBe(false);
  expect(entry.calls("local_import_recalculate")).toHaveLength(1);
  expect(entry.calls("local_import_cancel_check")).toHaveLength(0);
});

test.each(["paused", "partial"])(
  "原词回执后从任务记录核实 %s 批次，保留进行中的撤销确认",
  async (batch) => {
    const entry = mount({ records: true, batch });
    await screen.findByText(batch === "partial" ? /· 部分失败/ : /· 已暂停/);
    if (batch === "partial") {
      await click("预览撤销");
      await screen.findByText(/可撤回 1 项/);
    }
    entry.addScanBatch();
    entry.verify();
    if (batch === "partial") {
      expect(screen.getByRole("button", { name: "确认撤销" })).toBeTruthy();
      await click("取消");
      expect(entry.calls("local_import_undo")).toEqual([
        { args: { libraryUid: "one", batchId: 3, confirm: false } },
      ]);
    }
    await screen.findByRole("progressbar", { name: "批次 5 进度" });
    expect(entry.calls("local_import_status")).toHaveLength(2);
    expect(entry.calls("local_import_control")).toHaveLength(0);
    expect(entry.calls("local_import_execute")).toHaveLength(0);
  },
);

test.each(["规则先变", "主动取消在先", "仅主动取消"] as const)(
  "%s，取消失败不能为失效结果恢复预览资格",
  async (order) => {
    const task = deferred(),
      cancel = deferred();
    const entry = mount({ hold: task.hold, cancellation: cancel.hold });
    await click("检查并预览");
    await waitFor(() =>
      expect(entry.calls("local_import_discover")).toHaveLength(1),
    );
    if (order !== "规则先变") await click("取消检查");
    if (order !== "仅主动取消") act(() => invalidatePreview());
    await act(async () => cancel.fail());
    expect(screen.getByText(/取消失败/)).toBeTruthy();
    expect(entry.calls("local_import_cancel_check")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "取消检查" })).toHaveProperty(
      "disabled",
      false,
    );
    await act(async () => task.finish());
    if (order !== "仅主动取消") {
      await screen.findByText(/原检查结果已失效/);
      expect(screen.queryByText(/已取消检查|继续预览|抽样预览 ·/)).toBeNull();
      await click("检查并预览");
    }
    await screen.findByText(/抽样预览 ·/);
    expect(entry.calls("local_import_discover")).toHaveLength(
      order === "仅主动取消" ? 1 : 2,
    );
    expect(entry.calls("local_import_recalculate")).toHaveLength(0);
    expect(entry.calls("local_import_execute")).toHaveLength(0);
  },
);
