import { StrictMode } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { commands, type ReadingSnapshot } from "../../ipc";
import * as desktop from "../../ipc/desktop";
import { sampleLibrary } from "../../mocks/desktop";
import { createLibraryMock } from "../../mocks/libraryMock";
import { FeedbackContext } from "../../state/feedback";
import { ReadingTagsPanel } from "./ReadingTagsPanel";
import { useReadingTags } from "./useReadingTags";

let life: AbortController;
const notify = vi.fn();
const feedback = {
  notify,
  dismissNotice: vi.fn(),
  report: vi.fn(),
  mountToasts: () => () => undefined,
};
beforeEach(async () => {
  notify.mockClear();
  feedback.dismissNotice.mockClear();
  life = new AbortController();
  vi.spyOn(desktop, "boundLibrary").mockReturnValue({ ...sampleLibrary });
  mockIPC(createLibraryMock(6, life.signal), { shouldMockEvents: true });
  const local = await commands.localImportStatus();
  await commands.localImportSave({
    libraryUid: local.libraryUid,
    enabled: true,
    onScan: false,
    rules: { ...local.rules, content: "auto" },
    confirmAuto: true,
  });
});
afterEach(() => {
  cleanup();
  life.abort();
  clearMocks();
  localStorage.clear();
  vi.restoreAllMocks();
});

function Example(props: Parameters<typeof ReadingExample>[0]) {
  return (
    <FeedbackContext.Provider value={feedback}>
      <ReadingExample {...props} />
    </FeedbackContext.Provider>
  );
}
function ReadingExample({
  workId = 2,
  revision = 0,
  visible = true,
}: {
  workId?: number;
  revision?: number;
  visible?: boolean;
}) {
  const reading = useReadingTags(workId, visible, revision);
  return visible ? (
    <>
      <output>
        {reading.snapshot?.suggestions.map((item) => item.name).join(",")}
      </output>
      <div>{reading.snapshot?.formal.map((item) => item.name).join(",")}</div>
      <ReadingTagsPanel reading={reading} />
    </>
  ) : null;
}
const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const menuItem = (name: string) => screen.getByRole("menuitem", { name });
const count = (n: number) =>
  screen.findByRole("button", { name: "作品自带标签（" + n + "）" });

it("手动模式同义词只选一次，菜单按键与外点不误写，屏蔽须确认", async () => {
  const snapshot = await commands.readingTagsGet({ workId: 2 });
  vi.spyOn(commands, "readingTagsGet").mockResolvedValueOnce({
    ...snapshot,
    mode: "manual",
    canAutomatic: true,
    candidates: snapshot.candidates.map((item, i) =>
      i
        ? item
        : { ...item, rawTags: ["topic:trip", "topic:travel", "topic:trip"] },
    ),
  });
  const submit = vi.spyOn(commands, "readingTagsSubmit");
  render(<Example />);
  fireEvent.click(await count(4));
  const trip = button("添加 旅行");
  fireEvent.keyDown(trip, { key: "ContextMenu" });
  expect(document.activeElement).toBe(menuItem("添加到本作"));
  expect(menuItem("忽略").querySelector("svg")?.dataset.icon).toBe("eyeOff");
  expect(menuItem("屏蔽").querySelector("svg")?.dataset.icon).toBe("block");
  expect(menuItem("设为常用").querySelector("svg")?.dataset.icon).toBe("star");
  expect(screen.getAllByRole("menuitem", { name: /识别为…/u })).toHaveLength(2);
  fireEvent.keyDown(menuItem("添加到本作"), { key: "End" });
  expect(document.activeElement).toBe(menuItem("将「topic:travel」识别为…"));
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(document.activeElement).toBe(trip);
  fireEvent.contextMenu(trip, { clientX: 72, clientY: 85 });
  const menu = screen.getByRole("menu", { name: "标签操作" });
  expect(menu.style.left).toBe("72px");
  expect(menu.style.top).toBe("85px");
  const other = button("添加 摄影");
  fireEvent.pointerDown(other);
  fireEvent.pointerUp(other);
  fireEvent.click(other);
  expect(menu.isConnected).toBe(false);
  click("更多操作 · 旅行");
  fireEvent.click(menuItem("屏蔽"));
  click("取消");
  expect(submit).not.toHaveBeenCalled();
  fireEvent.click(trip);
  await count(3);
  expect(submit).toHaveBeenCalledOnce();
  expect(submit.mock.calls[0][0].action).toEqual({
    kind: "select",
    action: "add",
    ids: ["sample-旅行"],
  });
});

it("原词核对延迟、读取失败、重试和编辑共用一个弹窗，取消还原焦点", async () => {
  const submit = vi.spyOn(commands, "readingTagsSubmit");
  const save = vi.spyOn(commands, "localMappingSave");
  let reject!: (reason: unknown) => void;
  vi.spyOn(commands, "localVocabulary").mockImplementationOnce(
    () =>
      new Promise((_, fail) => {
        reject = fail;
      }),
  );
  render(<Example />);
  fireEvent.click(await count(4));
  click("更多操作 · 旅行");
  const mapping = menuItem("识别为…");
  expect(mapping.querySelector("svg")?.dataset.icon).toBe("arrow");
  expect(
    document.getElementById(mapping.getAttribute("aria-describedby")!)
      ?.textContent,
  ).toBe("本库");
  fireEvent.click(mapping);
  const modal = screen.getByRole("dialog", { name: "修改次级 Tag" });
  expect(screen.queryByRole("menu")).toBeNull();
  await screen.findByText("正在核对本库次级 Tag…");
  await waitFor(() => expect(reject).toBeTypeOf("function"));
  await act(async () => reject(timeout));
  click("重试读取次级 Tag 表");
  const category = await screen.findByLabelText("请选择分类");
  expect(screen.getByRole("dialog")).toBe(modal);
  expect(modal.contains(category)).toBe(true);
  expect(document.activeElement).toBe(category);
  click("取消");
  expect(document.activeElement).toBe(button("更多操作 · 旅行"));
  expect(save).not.toHaveBeenCalled();
  expect(submit).not.toHaveBeenCalled();
});

it("对照保存失败保留目标，重试后刷新先于回执清零不卸载确认窗或触发采纳", async () => {
  const snapshot = await commands.readingTagsGet({ workId: 2 });
  const submit = vi.spyOn(commands, "readingTagsSubmit");
  const read = vi.spyOn(commands, "readingTagsGet");
  let done!: () => void;
  const save = vi
    .spyOn(commands, "localMappingSave")
    .mockRejectedValueOnce(timeout)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          done = () => resolve([]);
        }),
    );
  const view = render(<Example />);
  fireEvent.click(await count(4));
  click("更多操作 · 旅行");
  fireEvent.click(menuItem("识别为…"));
  const modal = screen.getByRole("dialog", { name: "修改次级 Tag" });
  fireEvent.change(await screen.findByLabelText("请选择分类"), {
    target: { value: "content" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "合成行程" },
  });
  click("保存次级 Tag");
  await act(async () => click("确认保存次级 Tag"));
  expect(save).toHaveBeenCalledOnce();
  expect(await screen.findByDisplayValue("合成行程")).toBeTruthy();
  expect(screen.getByRole("dialog")).toBe(modal);
  expect(notify).not.toHaveBeenCalled();
  click("保存次级 Tag");
  click("确认保存次级 Tag");
  expect(save).toHaveBeenCalledTimes(2);
  read.mockResolvedValue({
    ...snapshot,
    revision: "remapped",
    remaining: 0,
    counts: {},
    candidates: [],
  });
  await act(async () => view.rerender(<Example revision={1} />));
  expect(screen.queryByRole("region", { name: "作品自带标签" })).toBeNull();
  expect(button("确认保存次级 Tag").hasAttribute("disabled")).toBe(true);
  expect(modal.isConnected).toBe(true);
  await act(async () => done());
  expect(modal.isConnected).toBe(false);
  expect(submit).not.toHaveBeenCalled();
  expect(notify.mock.calls).toEqual([["已更新本库次级 Tag，未添加到作品"]]);
});

it("切换选择后同号作品不展示旧选择的成功通知，重读不会重发提示", async () => {
  let release!: () => void;
  const hold = new Promise<void>((resolve) => {
    release = resolve;
  });
  const real = commands.readingTagsSubmit;
  vi.spyOn(commands, "readingTagsSubmit").mockImplementationOnce(
    async (args) => {
      const result = await real(args);
      await hold;
      return result;
    },
  );
  const view = render(<Example />);
  fireEvent.click(await count(4));
  click("添加 旅行");
  vi.mocked(desktop.boundLibrary).mockReturnValue({
    ...sampleLibrary,
    selectionEpoch: "2",
  });
  await act(async () => view.rerender(<Example />));
  await act(async () => release());
  expect(notify).not.toHaveBeenCalled();
  const header = await count(3);
  if (header.getAttribute("aria-expanded") === "false") fireEvent.click(header);
  click("添加 摄影");
  await count(2);
  await act(async () => view.rerender(<Example revision={4} />));
  expect(notify.mock.calls).toEqual([["已添加到本作"]]);
});

it("单项、屏蔽与批量原子操作按同一回执递减 4→3→1→0，保留未重叠旧建议", async () => {
  const write = vi.spyOn(commands, "readingTagsSubmit");
  render(<Example />);
  const header = await count(4);
  expect(header.getAttribute("aria-expanded")).toBe("false");
  expect(screen.getByText("示例语言")).toBeTruthy();
  fireEvent.click(header);
  const trip = button("添加 旅行");
  fireEvent.mouseOver(trip);
  expect(trip.parentElement?.title).toContain("旅行");
  fireEvent.keyDown(trip, { shiftKey: true, key: "F10" });
  expect(write).not.toHaveBeenCalled();
  expect(menuItem("设为常用").textContent).toContain("同时添加到本作");
  fireEvent.click(menuItem("设为常用"));
  await count(3);
  expect(screen.getByText(/旅行/u)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "添加 旅行" })).toBeNull();
  click("批量选择");
  click("选择 露营");
  click("选择 示例主题");
  click("本作忽略（2）");
  expect(write).toHaveBeenCalledTimes(1);
  click("确认忽略");
  await count(1);
  expect(write.mock.calls[1][0].action).toMatchObject({
    kind: "select",
    action: "ignore",
    ids: ["sample-露营", "sample-示例主题"],
  });
  fireEvent.contextMenu(button("添加 摄影"));
  fireEvent.click(menuItem("屏蔽"));
  expect(write).toHaveBeenCalledTimes(2);
  click("确认屏蔽");
  await waitFor(() =>
    expect(screen.queryByRole("region", { name: "作品自带标签" })).toBeNull(),
  );
  expect(screen.queryByText(/摄影/u)).toBeNull();
  expect(notify.mock.calls).toEqual([
    ["已添加到本作并设为本库常用"],
    ["本作已忽略，可手动添加恢复"],
    ["已在本库屏蔽，可在 Tag 管理中解除"],
  ]);
  expect((await commands.readingTagsManagement()).blocks).toHaveLength(1);
  expect(
    (await commands.readingTagsGet({ workId: 1 })).candidates.map(
      (i) => i.name,
    ),
  ).toContain("露营");
});

it("旧库无授权，显式授权后才在新作品自动提交一次，刷新和背景不提交", async () => {
  const view = render(
    <StrictMode>
      <Example />
    </StrictMode>,
  );
  fireEvent.click(await count(4));
  click("更多操作 · 旅行");
  fireEvent.click(menuItem("设为常用"));
  await count(3);
  const prefs = await commands.readingTagsManagement();
  expect(prefs.authorized).toEqual([]);
  const write = vi.spyOn(commands, "readingTagsSubmit");
  const read = vi.spyOn(commands, "readingTagsGet");
  view.rerender(
    <StrictMode>
      <Example workId={1} visible={false} />
    </StrictMode>,
  );
  await commands.readingTagsConfigure({
    operationId: "enable",
    revision: prefs.revision,
    command: { kind: "configure", mode: "curated", authorized: ["content"] },
  });
  expect(read).not.toHaveBeenCalled();
  view.rerender(
    <StrictMode>
      <Example workId={1} />
    </StrictMode>,
  );
  const header = await count(3);
  expect(header.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(header);
  expect(screen.getByText(/常用优先/u)).toBeTruthy();
  expect(read).toHaveBeenCalledTimes(1);
  expect(write).toHaveBeenCalledTimes(1);
  expect(write.mock.calls[0][0].action.kind).toBe("automatic");
  view.rerender(
    <StrictMode>
      <Example workId={1} revision={2} />
    </StrictMode>,
  );
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  expect(write).toHaveBeenCalledTimes(1);
});

it("操作失去回执后以原号重试，不重复写入或学习；过期只允许重读", async () => {
  const real = commands.readingTagsSubmit;
  const write = vi
    .spyOn(commands, "readingTagsSubmit")
    .mockImplementationOnce(async (args) => {
      await real(args);
      throw new Error();
    });
  render(<Example />);
  fireEvent.click(await count(4));
  click("添加 旅行");
  fireEvent.click(await screen.findByRole("button", { name: "重试保存" }));
  await count(3);
  expect(write.mock.calls[0]).toEqual(write.mock.calls[1]);
  expect(notify.mock.calls).toEqual([["操作已处理，未重复写入"]]);
  expect((await commands.readingTagsManagement()).targets[0].works).toBe(1);
  write.mockRejectedValueOnce({
    code: "conflict",
    message: "过期",
    retryable: false,
    detail: null,
  });
  click("添加 摄影");
  await screen.findByText(/请重新读取后再选择/u);
  expect(button("添加 摄影").hasAttribute("disabled")).toBe(true);
  expect(screen.queryByText("重试保存")).toBeNull();
  click("重新读取");
  await waitFor(() =>
    expect(button("添加 摄影").hasAttribute("disabled")).toBe(false),
  );
  expect(write).toHaveBeenCalledTimes(3);
});

it("切库取消后继续原回执，保存中事件不会导致二次写入", async () => {
  let release!: () => void;
  const hold = new Promise<void>((resolve) => {
    release = resolve;
  });
  const real = commands.readingTagsSubmit;
  const write = vi
    .spyOn(commands, "readingTagsSubmit")
    .mockImplementationOnce(async (args) => {
      const outcome = await real(args);
      await hold;
      return outcome;
    });
  const view = render(<Example />);
  fireEvent.click(await count(4));
  click("添加 旅行");
  await act(async () => view.rerender(<Example revision={1} />));
  const thaw = desktop.freezeDesktop();
  try {
    await act(async () => release());
    expect(screen.getByText("正在保存标签…")).toBeTruthy();
  } finally {
    await act(async () => thaw());
  }
  await count(3);
  expect(button("添加 摄影").hasAttribute("disabled")).toBe(false);
  expect(write).toHaveBeenCalledTimes(1);
});

it.each([
  ["稍后", "later"],
  ["不再提示", "never"],
  ["设为本库常用", "favorite"],
])("学习提示%s绑定原请求且只在主动选择后出现", async (label, answer) => {
  const write = vi.spyOn(commands, "readingTagsSubmit");
  for (const workId of [1, 2]) {
    const snap = await commands.readingTagsGet({ workId });
    await commands.readingTagsSubmit({
      workId,
      revision: snap.revision,
      operationId: "trip-" + workId,
      action: { kind: "select", action: "add", ids: ["sample-旅行"] },
    });
  }
  render(<Example workId={3} />);
  fireEvent.click(await count(4));
  click("添加 旅行");
  fireEvent.click(await screen.findByRole("button", { name: label }));
  await waitFor(() => expect(screen.queryByText(/多部作品都选了/u)).toBeNull());
  expect(write.mock.calls[3][0].action).toMatchObject({
    kind: "respond",
    original: write.mock.calls[2][0].operationId,
    answer,
  });
  expect((await commands.readingTagsManagement()).targets[0]).toMatchObject({
    favorite: answer === "favorite",
    silenced: answer === "never",
  });
});

it("按库隔离展开偏好，迟到结果不显示上一作品或替用户提交", async () => {
  const read = vi.spyOn(commands, "readingTagsGet");
  const write = vi.spyOn(commands, "readingTagsSubmit");
  const view = render(<Example />);
  fireEvent.click(await count(4));
  const first = await commands.readingTagsGet({ workId: 1 });
  let release!: (snapshot: ReadingSnapshot) => void;
  read.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  );
  await act(async () => view.rerender(<Example workId={1} />));
  expect(screen.queryByRole("button", { name: "添加 旅行" })).toBeNull();
  const other = { ...sampleLibrary, libraryUid: "b".repeat(32) };
  vi.spyOn(desktop, "boundLibrary").mockReturnValue(other);
  view.rerender(<Example />);
  expect((await count(4)).getAttribute("aria-expanded")).toBe("false");
  await act(async () => release({ ...first, canAutomatic: true }));
  expect(write).not.toHaveBeenCalled();
  expect(screen.getByText("示例语言")).toBeTruthy();
});

it("未分类原词可逐个核对且不能直接添加；超限只能单选", async () => {
  const original = await commands.readingTagsGet({ workId: 2 });
  vi.spyOn(commands, "readingTagsGet").mockResolvedValue({
    ...original,
    remaining: 2,
    counts: { "": 1, content: 1 },
    candidates: [
      {
        ...original.candidates[0],
        namespace: null,
        name: "陌生词",
        state: "clarify",
        rawTags: ["unknown:one", "unknown:two"],
        actions: ["clarify", "ignore", "block"],
      },
      { ...original.candidates[1], singleOnly: true },
    ],
  });
  const write = vi.spyOn(commands, "readingTagsSubmit");
  render(<Example />);
  fireEvent.click(await count(2));
  click("批量选择");
  expect(button("选择 摄影").hasAttribute("disabled")).toBe(true);
  click("选择 陌生词");
  expect(button("添加到本作（1）").hasAttribute("disabled")).toBe(true);
  click("取消选择");
  click("明确目标 陌生词");
  expect(menuItem("将「unknown:one」识别为…")).toBeTruthy();
  expect(menuItem("将「unknown:two」识别为…")).toBeTruthy();
  expect(screen.queryByText("添加到本作")).toBeNull();
  const save = vi.spyOn(commands, "localMappingSave");
  fireEvent.click(menuItem("将「unknown:two」识别为…"));
  fireEvent.change(await screen.findByLabelText("请选择分类"), {
    target: { value: "content" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "归类示例" },
  });
  click("保存次级 Tag");
  expect(save).not.toHaveBeenCalled();
  click("确认保存次级 Tag");
  await waitFor(() => expect(save).toHaveBeenCalledOnce());
  expect(save.mock.calls[0][0].changes).toEqual([
    {
      rawTag: "unknown:two",
      name: "归类示例",
      namespace: "content",
      action: "map",
    },
  ]);
  expect(write).not.toHaveBeenCalled();
});

it.each(["disabled", "empty"] as const)(
  "无可处理项 %s 隐藏栏目且不写入",
  async (status) => {
    const snap = await commands.readingTagsGet({ workId: 2 });
    vi.spyOn(commands, "readingTagsGet").mockResolvedValue({
      ...snap,
      status,
      remaining: 0,
      counts: {},
      candidates: [],
      canAutomatic: false,
    });
    const write = vi.spyOn(commands, "readingTagsSubmit");
    render(<Example />);
    await screen.findByText("示例语言");
    expect(screen.queryByRole("region", { name: "作品自带标签" })).toBeNull();
    expect(write).not.toHaveBeenCalled();
  },
);

it("部分不可用保留正式和重读入口，权限变化清掉候选和提示", async () => {
  const snap = await commands.readingTagsGet({ workId: 2 });
  const read = vi.spyOn(commands, "readingTagsGet").mockResolvedValueOnce({
    ...snap,
    status: "unavailable",
    issues: ["size_limit"],
  });
  const write = vi.spyOn(commands, "readingTagsSubmit").mockRejectedValueOnce({
    code: "permission_denied",
    message: "权限已变化",
    detail: null,
    retryable: false,
  });
  render(<Example />);
  await screen.findByText(/超出大小/u);
  click("重新读取");
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  fireEvent.click(await count(4));
  click("添加 旅行");
  await screen.findByText("权限已变化");
  expect(screen.queryByRole("region", { name: "作品自带标签" })).toBeNull();
  expect(screen.queryByText("重试保存")).toBeNull();
  expect(write).toHaveBeenCalledTimes(1);
});

it("同批两项达标仅提示第一项，答复修订改变不再提示或代答第二项", async () => {
  const snap = await commands.readingTagsGet({ workId: 2 });
  const formal = [11, 12].map((id) => ({
    id,
    namespace: "content" as const,
    source: "manual",
    name: "示例" + id,
    confirmed: true,
  }));
  const snapshot = {
    ...snap,
    formal,
    candidates: [],
    remaining: 0,
    counts: {},
    revision: "after",
  };
  const write = vi
    .spyOn(commands, "readingTagsSubmit")
    .mockResolvedValueOnce({
      applied: "committed",
      snapshot,
      prompts: [11, 12],
    })
    .mockResolvedValue({
      applied: "committed",
      snapshot: { ...snapshot, revision: "answered" },
      prompts: [],
    });
  render(<Example />);
  fireEvent.click(await count(4));
  click("批量选择");
  click("选择 旅行");
  click("选择 摄影");
  click("添加到本作（2）");
  click("确认添加");
  const answers = await screen.findAllByRole("button", { name: "稍后" });
  expect(answers).toHaveLength(1);
  expect(screen.queryByText(/示例12.*常用/u)).toBeNull();
  fireEvent.click(answers[0]);
  await waitFor(() => expect(screen.queryByText(/示例11.*常用/u)).toBeNull());
  expect(screen.queryByText(/示例12.*常用/u)).toBeNull();
  expect(write).toHaveBeenCalledTimes(2);
  expect(write.mock.calls[1][0].action).toEqual({
    kind: "respond",
    original: write.mock.calls[0][0].operationId,
    tag: 11,
    answer: "later",
  });
});

const timeout = {
  code: "timeout",
  message: "写入超时",
  detail: null,
  retryable: true,
};
async function closeDuringWrite() {
  let reject!: (error: unknown) => void;
  const write = vi.spyOn(commands, "readingTagsSubmit").mockImplementationOnce(
    () =>
      new Promise((_, fail) => {
        reject = fail;
      }),
  );
  const view = render(<Example />);
  fireEvent.click(await count(4));
  click("添加 旅行");
  view.unmount();
  expect(write).toHaveBeenCalledOnce();
  return { write, reject };
}

it("关后失败不串到其他作品；原作品失败重开读到新修订，不代采纳或重试", async () => {
  const { reject, write } = await closeDuringWrite();
  const view = render(<Example workId={1} />);
  await count(4);
  await act(async () => reject(timeout));
  expect(screen.queryByText("重试保存")).toBeNull();
  const old = await commands.readingTagsGet({ workId: 2 });
  vi.spyOn(commands, "readingTagsGet").mockResolvedValue({
    ...old,
    revision: "new",
    canAutomatic: true,
  });
  view.rerender(<Example />);
  await screen.findByText(/请重新读取后再选择/u);
  expect(screen.queryByText("重试保存")).toBeNull();
  click("重新读取");
  await waitFor(() =>
    expect(button("添加 旅行").hasAttribute("disabled")).toBe(false),
  );
  expect(write).toHaveBeenCalledOnce();
});

it("其他作品打开后，重开同作按原号重试；重读暂时失败不丢原号", async () => {
  const { reject, write } = await closeDuringWrite();
  await act(async () => reject(timeout));
  const view = render(<Example workId={1} />);
  await count(4);
  expect(screen.queryByText("重试保存")).toBeNull();
  vi.spyOn(commands, "readingTagsGet").mockRejectedValueOnce(timeout);
  view.rerender(<Example />);
  await screen.findByText("写入超时");
  expect(screen.queryByText("重试保存")).toBeNull();
  click("重新读取");
  fireEvent.click(await screen.findByRole("button", { name: "重试保存" }));
  await count(3);
  expect(write.mock.calls[1]).toEqual(write.mock.calls[0]);
  expect(notify.mock.calls[0][1]).toBe(write.mock.calls[0][0]);
  expect(feedback.dismissNotice.mock.calls).toHaveLength(1);
  expect(feedback.dismissNotice.mock.calls[0][0]).toBe(write.mock.calls[0][0]);
});

it("选择变更后同号作品不接收旧库迟到的失败，切回也没有可重试请求", async () => {
  const { reject, write } = await closeDuringWrite();
  vi.mocked(desktop.boundLibrary).mockReturnValue({
    ...sampleLibrary,
    libraryUid: "b".repeat(32),
  });
  const view = render(<Example />);
  await count(4);
  await act(async () => reject(timeout));
  expect(screen.queryByText("重试保存")).toBeNull();
  expect(notify).not.toHaveBeenCalled();
  expect(feedback.dismissNotice).not.toHaveBeenCalled();
  vi.mocked(desktop.boundLibrary).mockReturnValue({
    ...sampleLibrary,
    selectionEpoch: "3",
  });
  view.rerender(<Example />);
  await count(4);
  expect(screen.queryByText("重试保存")).toBeNull();
  expect(write).toHaveBeenCalledOnce();
});

it("关后发生撤权，重开必须重新读取和选择", async () => {
  const { write, reject } = await closeDuringWrite();
  await act(async () =>
    reject({
      code: "permission_denied",
      message: "撤权",
      detail: null,
      retryable: false,
    }),
  );
  render(<Example />);
  await screen.findByText(/请重新读取后再选择/u);
  expect(screen.queryByText("重试保存")).toBeNull();
  expect(write).toHaveBeenCalledOnce();
});
