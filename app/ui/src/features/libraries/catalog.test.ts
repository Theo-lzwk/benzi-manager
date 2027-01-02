import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import { sampleLibrary, sampleDesktop } from "../../mocks/desktop";
import { type LibraryDetachPreview } from "../../ipc";
import * as windowState from "../../ipc/desktop";
import { detach, takeDetachNotice, verifyCatalog, summary } from "./catalog";

const preview: LibraryDetachPreview = {
  token: "42",
  libraryUid: sampleLibrary.libraryUid,
  revision: "3",
  displayName: "合成书架",
  current: true,
  lastLibrary: true,
  activeJobs: "0",
  remoteSessions: "1",
};
afterEach(() => {
  vi.restoreAllMocks();
  clearMocks();
  sessionStorage.clear();
  document.body.inert = false;
  document.body.style.visibility = "";
});

test.each([true, false])(
  "最后一库解除，宿主已停服时重载并交接结果，解除完成 %s",
  async (success) => {
    const retire = vi
      .spyOn(windowState, "retireDesktop")
      .mockImplementation(() => {});
    const reload = vi
      .spyOn(window.location, "reload")
      .mockImplementation(() => {});
    const invoke = vi.fn((name: string) => {
      if (name === "library_detach") {
        expect(windowState.isFrozen()).toBe(true);
        if (!success)
          throw {
            code: "busy",
            message: "已停用目标资料库",
            detail: null,
            retryable: true,
          };
        return null;
      }
      if (name === "window_bootstrap")
        return { ...sampleDesktop, context: null, legacy: false };
      throw Error(name);
    });
    mockIPC(invoke);
    await detach(preview, true);
    expect(invoke.mock.calls.map(([name]) => name)).toEqual([
      "library_detach",
      "window_bootstrap",
    ]);
    expect(retire).toHaveBeenCalledOnce();
    expect(reload).toHaveBeenCalledOnce();
    expect(document.body.inert).toBe(true);
    expect(takeDetachNotice()).toContain(
      success ? "数据和根目录归属已保留" : "重新预览移除影响",
    );
    expect(takeDetachNotice()).toBeNull();
  },
);

test("当前库解除失败且窗口仍绑定原库，保持原界面可用", async () => {
  const reload = vi
    .spyOn(window.location, "reload")
    .mockImplementation(() => {});
  mockIPC((name) => {
    if (name === "window_bootstrap") return sampleDesktop;
    throw {
      code: "conflict",
      message: "影响已变化",
      detail: null,
      retryable: false,
    };
  });
  await expect(detach(preview, true)).rejects.toMatchObject({
    code: "conflict",
  });
  expect(reload).not.toHaveBeenCalled();
  expect(windowState.isFrozen()).toBe(false);
  expect(takeDetachNotice()).toBeNull();
});

test("过期选择或重复身份不可管理，离线索引和未知数量有区别", () => {
  const entry = {
    ...sampleLibrary,
    appearance: {
      displayName: "合成书架",
      icon: "book",
      theme: null,
      preset: "doujin" as const,
    },
    order: 0,
    workCount: null,
    offline: false,
    unavailable: null,
  };
  const list = {
    revision: "3",
    startup: "choose" as const,
    lastUid: null,
    libraries: [entry],
    context: sampleLibrary,
  };
  expect(() =>
    verifyCatalog({
      ...list,
      context: { ...sampleLibrary, selectionEpoch: "2" },
    }),
  ).toThrow();
  expect(() => verifyCatalog({ ...list, libraries: [entry, entry] })).toThrow();
  expect(summary(entry)).toBe("数量未知");
  expect(summary({ ...entry, workCount: "0" })).toBe("空库");
  expect(summary({ ...entry, workCount: "8", offline: true })).toBe(
    "离线 · 索引 8 部",
  );
});
