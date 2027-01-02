import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { sampleDesktop, sampleLibrary } from "../../mocks/desktop";
import type { DesktopLibraries, LibraryTarget, SwitchTicket } from "../../ipc";
import * as windowState from "../../ipc/desktop";
import {
  departing,
  useReaderDeparture,
  switchWithDeparture,
} from "../../state/departure";
import { trackWrite } from "../../state/pendingWrites";
import { FeedbackContext } from "../../state/feedback";
import { LibraryProvider, LibraryMenu, LibraryChoices } from "./LibraryMenu";

function gate() {
  let release!: () => void;
  const promise = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  clearMocks();
  document.body.style.visibility = "";
  document.body.inert = false;
  delete document.documentElement.dataset.opening;
  sessionStorage.clear();
});

const ids = {
  甲: sampleLibrary.libraryUid,
  乙: "b".repeat(32),
  丙: "c".repeat(32),
};

function ReaderMenu({ flush }: { flush: () => Promise<void> }) {
  useReaderDeparture(flush, () => {});
  return <LibraryMenu compact />;
}

async function mount(
  mode: "桌面" | "阅读" | "启动",
  commit?: () => Promise<void>,
) {
  const context = mode === "启动" ? null : sampleLibrary;
  if (!context)
    vi.spyOn(windowState, "desktop").mockReturnValue({
      ...sampleDesktop,
      legacy: false,
      context: null,
    });
  const catalog: DesktopLibraries = {
    context,
    libraries: Object.entries(ids).map(([displayName, libraryUid], order) => ({
      libraryUid,
      appearance: { displayName, icon: "book", preset: "manga", theme: null },
      order,
      offline: false,
      unavailable: null,
      workCount: "1",
      dataGeneration: "1",
    })),
    revision: "1",
    startup: "choose",
    lastUid: null,
  };
  const report = vi.fn();
  const flush = vi.fn(async () => {});
  const reload = vi
    .spyOn(window.location, "reload")
    .mockImplementation(() => {});
  // 一个测试内保留原文档，以便核对提交后回调及清理。
  const retire = vi
    .spyOn(windowState, "retireDesktop")
    .mockImplementation(() => {});
  const calls: string[] = [];
  const invoke = vi.fn(async (name: string, payload?: unknown) => {
    if (name === "libraries_list") return catalog;
    if (name === "partition_status") return null;
    if (name === "library_prepare") {
      const { libraryUid } = (payload as { args: LibraryTarget }).args;
      calls.push("prepare " + libraryUid);
      return { ticket: "7" };
    }
    if (name === "library_commit" || name === "library_cancel") {
      const { ticket } = (payload as { args: SwitchTicket }).args;
      calls.push(name + " " + ticket);
      if (name === "library_commit") await commit?.();
      return null;
    }
    throw Error(name);
  });
  mockIPC(invoke);
  render(
    <FeedbackContext.Provider
      value={{ notify: vi.fn(), report, mountToasts: () => () => {} }}
    >
      <LibraryProvider>
        {mode === "启动" ? (
          <LibraryChoices />
        ) : mode === "阅读" ? (
          <ReaderMenu flush={flush} />
        ) : (
          <LibraryMenu />
        )}
      </LibraryProvider>
    </FeedbackContext.Provider>,
  );
  await screen.findByText("甲");
  function choose(name: keyof typeof ids, keyboard = false) {
    if (mode === "启动") {
      fireEvent.click(screen.getByRole("button", { name }));
      return;
    }
    const trigger = screen.getByRole("button", { name: "切换资料库" });
    if (keyboard) fireEvent.keyDown(trigger, { key: "ArrowDown" });
    else fireEvent.click(trigger);
    const item = screen.getByRole("menuitemradio", { name });
    if (keyboard) {
      expect(document.activeElement).toBe(item);
      fireEvent.keyDown(item, { key: "Enter" });
    } else fireEvent.click(item);
    expect(screen.queryByRole("menu")).toBeNull();
  }
  return { choose, calls, reload, retire, report, flush };
}

async function settled() {
  await waitFor(() => expect(departing()).toBe(false));
}

test.each(["桌面", "阅读"] as const)(
  "%s菜单等待真实前端写入期间，键盘重选甲撤回乙，空闲重选也不保存",
  async (mode) => {
    const { choose, calls, reload, report, flush } = await mount(mode);
    choose("甲");
    await settled();
    expect(flush).toHaveBeenCalledTimes(0);
    expect(calls).toEqual([]);
    const writing = gate();
    trackWrite(writing.promise);
    choose("乙");
    await Promise.resolve();
    expect(departing()).toBe(true);
    expect(calls).toEqual([]);
    choose("甲", true);
    writing.release();
    await settled();
    expect(calls).toEqual([]);
    expect(flush).toHaveBeenCalledTimes(0);
    expect(report).toHaveBeenCalledTimes(0);
    expect(reload).toHaveBeenCalledTimes(0);
    expect(document.body.inert).toBe(false);
  },
);

test.each(["桌面", "阅读", "启动"] as const)(
  "%s中乙后选丙，等待在途写入，最终只提交丙",
  async (mode) => {
    const { choose, calls, reload, retire, flush } = await mount(mode);
    const writing = gate();
    trackWrite(writing.promise);
    choose("乙");
    await Promise.resolve();
    expect(departing()).toBe(true);
    choose("丙");
    expect(calls).toEqual([]);
    writing.release();
    await settled();
    expect(calls).toEqual(["prepare " + ids.丙, "library_commit 7"]);
    expect(flush).toHaveBeenCalledTimes(mode === "阅读" ? 1 : 0);
    expect(retire).toHaveBeenCalledOnce();
    expect(reload).toHaveBeenCalledOnce();
  },
);

test("提交尚未返回时不能作废已提交请求，失败后撤销准备并保留甲", async () => {
  const pending = gate();
  const error = {
    code: "conflict",
    message: "选择发生变化",
    detail: null,
    retryable: false,
  };
  const { choose, calls, reload, report } = await mount("桌面", async () => {
    await pending.promise;
    throw error;
  });
  choose("乙");
  await waitFor(() =>
    expect(calls).toEqual(["prepare " + ids.乙, "library_commit 7"]),
  );
  expect(document.body.inert).toBe(true);
  expect(document.documentElement.hasAttribute("data-opening")).toBe(true);
  await expect(switchWithDeparture(ids.甲)).rejects.toMatchObject({
    code: "busy",
  });
  pending.release();
  await settled();
  expect(calls).toEqual([
    "prepare " + ids.乙,
    "library_commit 7",
    "library_cancel 7",
  ]);
  expect(report).toHaveBeenCalledWith(error);
  expect(reload).toHaveBeenCalledTimes(0);
  expect(document.body.inert).toBe(false);
  expect(document.body.style.visibility).toBe("");
  expect(document.documentElement.hasAttribute("data-opening")).toBe(false);
  expect(document.activeElement).toBe(
    screen.getByRole("button", { name: "切换资料库" }),
  );
  fireEvent.click(screen.getByRole("button", { name: "切换资料库" }));
  expect(
    screen
      .getByRole("menuitemradio", { name: "甲" })
      .getAttribute("aria-checked"),
  ).toBe("true");
});

test("管理弹窗提交失败后仍显示原列表并恢复焦点", async () => {
  const pending = gate();
  const { calls, reload } = await mount("桌面", async () => {
    await pending.promise;
    throw new Error("提交失败");
  });
  fireEvent.click(screen.getByRole("button", { name: "切换资料库" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "管理资料库" }));
  const open = screen.getAllByRole("button", { name: "打开" })[0]!;
  open.focus();
  fireEvent.click(open);
  await waitFor(() => expect(calls).toContain("library_commit 7"));
  const dialog = screen.getByRole("dialog");
  expect(dialog.inert).toBe(true);
  open.blur();
  pending.release();
  await settled();
  expect(reload).not.toHaveBeenCalled();
  expect(dialog.inert).toBe(false);
  expect(screen.getByRole("dialog")).toBe(dialog);
  expect(document.activeElement).toBe(open);
});
