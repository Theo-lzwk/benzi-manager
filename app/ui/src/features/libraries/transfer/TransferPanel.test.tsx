import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  render,
  screen,
  fireEvent,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { sampleDesktop, sampleLibrary } from "../../../mocks/desktop";
import * as desktop from "../../../ipc/desktop";
import { TransferPanel, TransferStatus } from "../TransferPanel";
import { trackWrite } from "../../../state/pendingWrites";
import { useNoteDeparture } from "../../../state/departure";
import type { DesktopLibraries, PartitionRequest } from "../../../ipc";

afterEach(() => {
  cleanup();
  clearMocks();
  localStorage.clear();
  vi.restoreAllMocks();
});
const uid = sampleLibrary.libraryUid;
const counts = {
  works: "12",
  editions: "21",
  roots: ["合成甲"],
  missing: null,
  unreadable: null,
  progress: null,
  readingSessions: null,
  editionFavorites: null,
  pageMarks: null,
};
function mock({
  empty = false,
  failPrefs = false,
  legacy = false,
  stale = false,
  duplicate = false,
  roots = [7, 9],
  unavailable = "",
  onCancel = vi.fn(),
  onManageRoots = vi.fn(),
} = {}) {
  let count = 0;
  if (empty)
    vi.spyOn(desktop, "desktop").mockReturnValue({
      ...sampleDesktop,
      legacy: false,
      context: null,
    });
  const invoke = vi.fn((cmd: string, payload?: unknown) => {
    switch (cmd) {
      case "libraries_list":
        return {
          revision: stale ? String(++count) : "1",
          context: empty ? null : sampleLibrary,
          libraries: empty
            ? []
            : duplicate
              ? catalog.libraries
              : [{ ...sampleLibrary, appearance: { displayName: "甲库" } }],
        };
      case "roots_list":
        return roots.map((id) => ({
          id,
          online: !(id === 9 && unavailable === "离线"),
          scanning: id === 9 && unavailable === "正在扫描",
          displayName: "目录" + id,
          path: "Z:/" + id,
          editionCount: 14,
        }));
      case "partition_preview": {
        const { mode, name } = (payload as { args: PartitionRequest }).args;
        return {
          token: "chosen",
          mode,
          name,
          originalUid: legacy ? null : uid,
          targetUid: mode === "copy" ? null : uid,
          originalVersion: 22,
          requiredBytes: "6291456",
          retained: mode === "copy" ? null : counts,
          moved: mode === "restore" ? null : counts,
          impacts: [{ label: "受影响的批次", side: null, count: "17" }],
          conflicts:
            mode === "split"
              ? [
                  {
                    key: "a",
                    subject: "作品甲",
                    count: "1",
                    label: "笔记",
                    allowed: ["retained", "moved", "both"],
                  },
                  {
                    key: "b",
                    subject: "重复组甲",
                    count: "2",
                    label: "忽略",
                    allowed: ["acknowledgeLoss"],
                  },
                ]
              : [],
        };
      }
      case "backup_preferences":
        if (failPrefs) throw new Error("同步失败");
        return null;
      case "partition_confirm":
        return { ticket: "approved" };
      case "partition_restart":
        throw {
          code: "busy",
          detail: "任务繁忙",
          message: "无法继续",
          retryable: true,
        };
      default:
        throw new Error(cmd);
    }
  });
  mockIPC(invoke);
  render(
    <TransferPanel
      onCancel={onCancel}
      onManageRoots={onManageRoots}
      currentName={empty ? null : duplicate ? "第 1 项 · 本子 · 甲库" : "甲库"}
    />,
  );
  return invoke;
}
function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}
function change(name: string, value: string) {
  fireEvent.change(screen.getByRole("textbox", { name }), {
    target: { value },
  });
}
function blocked() {
  return (
    screen.getByRole("button", { name: "确认并重启" }) as HTMLButtonElement
  ).disabled;
}

test("按完整根拆分，逐项决定并单独确认失效；重启被拒时退回可重试状态", async () => {
  const invoke = mock();
  await screen.findByRole("textbox", { name: "新资料库名称" });
  change("新资料库名称", "乙库");
  fireEvent.click(await screen.findByLabelText(/目录9/));
  click("预览");
  await screen.findByText("作品甲");
  expect(document.activeElement?.textContent).toContain(
    "从「甲库」拆出「乙库」",
  );
  expect(invoke).toHaveBeenCalledWith("partition_preview", {
    args: { mode: "split", name: "乙库", path: null, roots: ["9"] },
  });
  const summary = screen.getByText(/受影响的数据/);
  expect(summary.closest("details")?.open).toBe(false);
  expect(screen.getByText(/尚有 2 项待决定/)).toBeTruthy();
  fireEvent.click(summary);
  expect(screen.getByText(/受影响的批次.*17/)).toBeTruthy();
  expect(screen.getByText("重复组甲")).toBeTruthy();
  expect(blocked()).toBe(true);
  fireEvent.click(screen.getByLabelText("两库都保留"));
  expect(blocked()).toBe(true);
  fireEvent.click(screen.getByLabelText("我接受此项失效"));
  expect(blocked()).toBe(false);
  click("确认并重启");
  await screen.findByText(/任务繁忙/);
  expect(invoke).toHaveBeenCalledWith("partition_confirm", {
    args: {
      token: "chosen",
      confirmed: true,
      targetUid: uid,
      claimLegacy: false,
      decisions: [
        { key: "a", choice: "both" },
        { key: "b", choice: "acknowledgeLoss" },
      ],
    },
  });
  expect(screen.queryByText("确认并重启")).toBeNull();
  expect(desktop.isFrozen()).toBe(false);
  expect(document.body.inert).toBeFalsy();
});

test.each([{ roots: [7] }, { roots: [] }])(
  "无法拆分时说明当前库和已登记目录，管理与取消不执行预览 %j",
  async ({ roots }) => {
    const onCancel = vi.fn();
    const onManageRoots = vi.fn();
    const invoke = mock({ roots, onCancel, onManageRoots });
    await screen.findByText(/无法拆分/);
    expect(screen.getByText("当前资料库 · 甲库")).toBeTruthy();
    expect(screen.getByText(/请先切换到有多个根目录的资料库/)).toBeTruthy();
    if (roots.length) {
      expect(screen.getByText(/目录7 · 14 个版本/)).toBeTruthy();
      expect(screen.getByText("Z:/7")).toBeTruthy();
    }
    expect(screen.queryByLabelText("新资料库名称")).toBeNull();
    expect(screen.queryByRole("button", { name: "预览" })).toBeNull();
    click("管理根目录");
    click("取消");
    expect(onManageRoots).toHaveBeenCalledOnce();
    expect(onCancel).toHaveBeenCalledOnce();
    expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual(["roots_list"]);
  },
);

test.each(["离线", "正在扫描"])(
  "目录%s时不允许拆分，刷新后重新选择，撤回预览保留草稿",
  async (unavailable) => {
    const onCancel = vi.fn();
    const invoke = mock({ unavailable, onCancel });
    const first = await screen.findByLabelText<HTMLInputElement>(/目录7/);
    expect(first.disabled).toBe(true);
    expect(screen.getByText(new RegExp("目录9.*" + unavailable))).toBeTruthy();
    change("新资料库名称", "新馆");
    click("预览");
    expect(invoke).toHaveBeenCalledTimes(1);
    invoke.mockImplementationOnce(() =>
      [7, 9].map((id) => ({
        id,
        online: true,
        scanning: false,
        displayName: "目录" + id,
        path: "Z:/" + id,
        editionCount: 14,
      })),
    );
    click("刷新目录");
    fireEvent.click(await screen.findByLabelText(/目录9/));
    expect(screen.getByLabelText<HTMLInputElement>(/目录7/).disabled).toBe(
      true,
    );
    expect(screen.getByText(/新库接收 1 个根目录，原库保留 1 个/)).toBeTruthy();
    click("预览");
    await screen.findByText(/从「甲库」拆出「新馆」/);
    click("取消预览");
    expect(
      (await screen.findByLabelText<HTMLInputElement>("新资料库名称")).value,
    ).toBe("新馆");
    expect(screen.getByLabelText<HTMLInputElement>(/目录9/).checked).toBe(true);
    expect(onCancel).not.toHaveBeenCalled();
    expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
      "roots_list",
      "roots_list",
      "libraries_list",
      "partition_preview",
      "roots_list",
    ]);
  },
);

test("取消预览后目录变化必须刷新并重选，不能使用旧编号", async () => {
  const roots = [7, 9];
  const invoke = mock({ roots });
  await screen.findByLabelText("新资料库名称");
  change("新资料库名称", "新馆");
  fireEvent.click(screen.getByLabelText(/目录9/));
  click("预览");
  await screen.findByText("作品甲");
  roots[1] = 10;
  click("取消预览");
  await screen.findByText(/所选目录已变化/);
  expect(screen.getByLabelText<HTMLInputElement>(/目录10/).disabled).toBe(true);
  click("预览");
  click("刷新目录");
  const current = await screen.findByLabelText<HTMLInputElement>(/目录10/);
  expect(current.disabled || current.checked).toBe(false);
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "partition_preview"),
  ).toHaveLength(1);
  expect(invoke.mock.calls.some(([cmd]) => cmd === "partition_confirm")).toBe(
    false,
  );
});

test("切换恢复目标时不套用其他模式的名称、目录或备份路径", async () => {
  const invoke = mock();
  await screen.findByLabelText("新资料库名称");
  change("新资料库名称", "新库");
  fireEvent.click(screen.getByLabelText(/目录9/));
  click("恢复到本库");
  change("备份文件路径", "Z:/source.bzbak");
  click("另存为新库");
  expect(screen.getByLabelText<HTMLInputElement>("备份文件路径").value).toBe(
    "",
  );
  expect(screen.getByLabelText<HTMLInputElement>("新资料库名称").value).toBe(
    "",
  );
  click("按目录拆分");
  for (const name of ["按目录拆分", "恢复到本库", "另存为新库"])
    expect(
      screen.getByRole("button", { name }).querySelector("svg"),
    ).toBeTruthy();
  expect(
    (await screen.findByLabelText<HTMLInputElement>(/目录9/)).checked,
  ).toBe(false);
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "roots_list",
    "roots_list",
  ]);
});

test("无已选库也可另存，无身份包必须明确认领；取消不写入", async () => {
  const invoke = mock({ empty: true, legacy: true });
  expect(screen.queryByText("恢复到本库")).toBeNull();
  change("新资料库名称", "新库甲");
  change("备份文件路径", "Z:/source.bzbak");
  click("预览");
  await screen.findByText(/确认将无身份旧备份/);
  expect(blocked()).toBe(true);
  expect(screen.queryByText(/进度 0/)).toBeNull();
  click("取消预览");
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "libraries_list",
    "partition_preview",
  ]);
  click("预览");
  fireEvent.click(
    await screen.findByLabelText(/确认将无身份旧备份归入新库「新库甲」/),
  );
  click("确认并重启");
  await screen.findByText(/任务繁忙/);
  expect(invoke).toHaveBeenCalledWith("partition_confirm", {
    args: {
      token: "chosen",
      confirmed: true,
      targetUid: null,
      claimLegacy: true,
      decisions: [],
    },
  });
  expect(invoke.mock.calls.some(([cmd]) => cmd.startsWith("backup_"))).toBe(
    false,
  );
});

test.each([
  { stale: true, failPrefs: false },
  { stale: false, failPrefs: true },
])("登记过期或偏好同步失败不能确认，须重新预览 %j", async (options) => {
  const invoke = mock({ ...options, legacy: true });
  click("恢复到本库");
  change("备份文件路径", "Z:/source.bzbak");
  click("预览");
  fireEvent.click(
    await screen.findByLabelText(/确认将无身份旧备份归入本库「甲库」/),
  );
  click("确认并重启");
  await screen.findByRole("alert");
  expect(invoke.mock.calls.some(([cmd]) => cmd === "backup_preferences")).toBe(
    options.failPrefs,
  );
  expect(invoke.mock.calls.some(([cmd]) => cmd === "partition_confirm")).toBe(
    false,
  );
  expect(screen.queryByText("确认并重启")).toBeNull();
});

test("等待在途写入，连续确认只重启一次，不把已安排当作完成", async () => {
  const invoke = mock();
  click("恢复到本库");
  change("备份文件路径", "Z:/source.bzbak");
  click("预览");
  await screen.findByText("确认并重启");
  let finish!: () => void;
  trackWrite(
    new Promise<void>((resolve) => {
      finish = resolve;
    }),
  );
  click("确认并重启");
  click("确认并重启");
  expect(invoke.mock.calls.some(([cmd]) => cmd === "partition_confirm")).toBe(
    false,
  );
  invoke.mockImplementation((cmd) => {
    if (cmd === "libraries_list")
      return {
        revision: "1",
        context: sampleLibrary,
        libraries: [{ ...sampleLibrary, appearance: { displayName: "甲库" } }],
      };
    if (cmd === "partition_confirm") return { ticket: "approved" };
    return null;
  });
  const freeze = desktop.freezeDesktop;
  let resume: (() => void) | undefined;
  vi.spyOn(desktop, "freezeDesktop").mockImplementation(() => {
    resume = freeze();
    return resume;
  });
  try {
    finish();
    await screen.findByText(/已安排重启/);
    expect(
      invoke.mock.calls.filter(([cmd]) => cmd === "partition_restart"),
    ).toHaveLength(1);
    expect(screen.queryByText(/已完成/)).toBeNull();
  } finally {
    resume?.();
  }
});

test("重启结果按操作去重，下一次失败仍提供入口和保留包说明", async () => {
  let phase = "completed";
  const invoke = vi.fn(() => ({
    operationId: phase,
    phase,
    message:
      phase === "failed" ? "已保留原登记，请重新选择备份" : "新登记已核验",
  }));
  mockIPC(invoke);
  const manage = vi.fn();
  const view = <TransferStatus onManage={manage} />;
  render(view);
  await screen.findByText("新登记已核验");
  click("知道了");
  cleanup();
  render(view);
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
  expect(screen.queryByText("新登记已核验")).toBeNull();
  cleanup();
  phase = "failed";
  render(view);
  await screen.findByText(/已保留原登记/);
  click("管理资料库");
  expect(manage).toHaveBeenCalledOnce();
});

const added = "b".repeat(32);
const catalog: DesktopLibraries = {
  revision: "1",
  context: sampleLibrary,
  lastUid: uid,
  startup: "last",
  libraries: [uid, added].map((libraryUid, order) => ({
    libraryUid,
    order,
    dataGeneration: "1",
    appearance: {
      displayName: "甲库",
      preset: "doujin",
      icon: "book",
      theme: null,
    },
    workCount: "34",
    offline: false,
    unavailable: null,
  })),
};

test("认领旧包时区分同名库，展示原库目录和当前数量", async () => {
  mock({ duplicate: true, legacy: true });
  click("恢复到本库");
  change("备份文件路径", "Z:/source.bzbak");
  click("预览");
  await screen.findByLabelText(
    /确认将无身份旧备份归入本库「第 1 项 · 本子 · 甲库」/,
  );
  expect(screen.getByText(/34 部作品.*2 个根目录/)).toBeTruthy();
  expect(screen.getByText(/Z:\/7.*14 个版本/)).toBeTruthy();
  expect(screen.getByText(/12 部作品.*21 个版本/)).toBeTruthy();
  expect(document.body.textContent?.includes(uid)).toBe(false);
});

test("笔记确认取消时不取预览，预览后的新草稿阻止重启并作废凭据", async () => {
  let pending = true;
  const confirm = vi.fn(async () => false);
  function Draft() {
    useNoteDeparture({
      pending: () => pending,
      confirm,
      save: async () => {},
      discard: () => {},
      report: () => {},
    });
    return null;
  }
  render(<Draft />);
  const invoke = mock();
  click("恢复到本库");
  change("备份文件路径", "Z:/source.bzbak");
  click("预览");
  await waitFor(() => expect(confirm).toHaveBeenCalledOnce());
  await waitFor(() => expect(screen.queryByText(/正在核验目录/)).toBeNull());
  expect(invoke.mock.calls.some(([cmd]) => cmd === "partition_preview")).toBe(
    false,
  );
  pending = false;
  click("预览");
  await screen.findByText("确认并重启");
  pending = true;
  click("确认并重启");
  await screen.findByText(/阅读进度或笔记已变化/);
  expect(screen.queryByText("确认并重启")).toBeNull();
  expect(invoke.mock.calls.some(([cmd]) => cmd === "partition_confirm")).toBe(
    false,
  );
});

test.each([
  [uid, added, "已从「第 1 项 · 本子 · 甲库」拆出「第 2 项 · 本子 · 甲库」。"],
  [uid, null, "已将备份恢复到「第 1 项 · 本子 · 甲库」。"],
  [null, added, "已从备份新建「第 2 项 · 本子 · 甲库」。"],
  [uid, "c".repeat(32), "原始回执"],
] as const)(
  "按实际回执核验完成操作 %s %s",
  async (sourceUid, newUid, message) => {
    mockIPC(() => ({
      operationId: "op",
      phase: "completed",
      sourceUid,
      newUid,
      message: "原始回执",
    }));
    render(<TransferStatus list={catalog} onManage={() => {}} />);
    await screen.findByText(message);
  },
);
