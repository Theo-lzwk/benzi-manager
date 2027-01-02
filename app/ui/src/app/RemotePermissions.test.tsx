import { afterEach, expect, test, vi } from "vitest";
import {
  act,
  cleanup,
  render,
  screen,
  fireEvent,
  waitFor,
  within,
} from "@testing-library/react";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { createLibraryMock } from "../mocks/libraryMock";
import { RemoteQuickPopover } from "./RemoteQuickPopover";
import { RemoteSettingsGroup } from "./RemoteSettingsGroup";
import {
  commands,
  type RemotePairingDto,
  type RemotePermissionsDto,
} from "../ipc";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
});

async function openQuick() {
  render(<RemoteQuickPopover openSettings={vi.fn()} />);
  fireEvent.click(screen.getByTitle("跨端访问"));
  return within(await screen.findByRole("dialog", { name: "跨端访问" }));
}

test("停服时可先设默认权限，取消不写，保存同步两个入口", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const save = vi.spyOn(commands, "remotePermissionsSet");
  render(<RemoteSettingsGroup />);
  const quick = await openQuick();
  await quick.findByText(/未分享任何资料库/);
  fireEvent.click(quick.getByText("设置默认授权"));
  const checkbox = screen.getByLabelText<HTMLInputElement>("示例资料库");
  expect(checkbox.checked).toBe(false);
  fireEvent.pointerDown(checkbox);
  fireEvent.click(checkbox);
  expect(
    screen.getByLabelText<HTMLSelectElement>("示例资料库 权限").value,
  ).toBe("reader");
  fireEvent.keyDown(checkbox, { key: "Escape" });
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(quick.getByText("设置默认授权"));
  fireEvent.click(screen.getByLabelText("示例资料库"));
  fireEvent.change(screen.getByLabelText("示例资料库 权限"), {
    target: { value: "admin" },
  });
  fireEvent.click(screen.getByText("保存授权"));
  await waitFor(() =>
    expect(screen.getAllByText(/示例资料库（管理员）/)).toHaveLength(2),
  );
  expect(save).toHaveBeenCalledWith({
    sessionId: null,
    revision: "1",
    grants: [{ libraryUid: "mock", dataGeneration: "1", role: "admin" }],
  });
  expect((await commands.remoteStatus()).running).toBe(false);
});

test("快捷菜单管理同名设备，访客只读，可选择新库和清空授权", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const device = {
    id: 7,
    role: "reader" as const,
    online: false,
    permanent: false,
    deviceId: null,
    deviceName: "手机",
    userAgent: "",
    lastSeenAt: 1,
    createdAt: 1,
    expiresAt: 4102444800000,
  };
  vi.spyOn(commands, "remoteSessionsList").mockResolvedValue([
    { ...device, id: 6, role: "admin" },
    device,
  ]);
  const a = { libraryUid: "a", dataGeneration: "1" };
  const b = { libraryUid: "b", dataGeneration: "2" };
  let state: RemotePermissionsDto = {
    revision: "1",
    libraries: [
      { ...a, name: "甲" },
      { ...b, name: "乙" },
    ],
    defaults: [],
    sessions: [
      { sessionId: 6, grants: [] },
      { sessionId: 7, grants: [{ ...a, role: "admin" }] },
    ],
  };
  vi.spyOn(commands, "remotePermissionsGet").mockImplementation(
    async () => state,
  );
  const save = vi
    .spyOn(commands, "remotePermissionsSet")
    .mockImplementation(async (args) => {
      state = {
        ...state,
        revision: String(Number(state.revision) + 1),
        sessions: [state.sessions[0]!, { sessionId: 7, grants: args.grants }],
      };
      return state;
    });
  const revoke = vi.spyOn(commands, "remoteSessionsRevoke");
  const quick = await openQuick();
  fireEvent.click(await quick.findByRole("switch", { name: "启用跨端访问" }));
  const old = await quick.findByRole("img");
  fireEvent.click(await quick.findByRole("button", { name: "设备连接管理" }));
  await screen.findByText("甲（只读）");
  const edit = screen.getAllByLabelText("设置授权 手机")[1]!;
  fireEvent.pointerDown(edit);
  fireEvent.click(edit);
  expect(screen.getByText(/设备仍保持登录/)).toBeTruthy();
  expect(screen.getByLabelText<HTMLSelectElement>("甲 权限").disabled).toBe(
    true,
  );
  fireEvent.click(screen.getByLabelText("乙"));
  fireEvent.click(screen.getByText("保存授权"));
  await screen.findByText("甲（只读）、乙（只读）");
  expect(old.isConnected).toBe(false);
  await quick.findByRole("img");
  expect(save).toHaveBeenCalledWith({
    sessionId: 7,
    revision: "1",
    grants: [
      { ...a, role: "reader" },
      { ...b, role: "reader" },
    ],
  });
  fireEvent.click(edit);
  fireEvent.click(screen.getByText("清空授权"));
  fireEvent.click(screen.getByText("保存授权"));
  await waitFor(() =>
    expect(save).toHaveBeenLastCalledWith({
      sessionId: 7,
      revision: "2",
      grants: [],
    }),
  );
  await waitFor(() =>
    expect(screen.queryByText("甲（只读）、乙（只读）")).toBeNull(),
  );
  expect(revoke).not.toHaveBeenCalled();
});

test("刷新后旧草稿不能覆盖新修订，清空库时不提交", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const save = vi.spyOn(commands, "remotePermissionsSet");
  const read = vi.spyOn(commands, "remotePermissionsGet");
  render(<RemoteSettingsGroup />);
  await screen.findByText(/未分享任何资料库/);
  fireEvent.click(screen.getByText("设置默认授权"));
  fireEvent.click(screen.getByLabelText("示例资料库"));
  read.mockResolvedValue({
    revision: "2",
    libraries: [],
    defaults: [],
    sessions: [],
  });
  fireEvent.click(screen.getByText("刷新设备"));
  await screen.findByText(/授权或设备状态已变化/);
  expect(screen.getByText<HTMLButtonElement>("保存授权").disabled).toBe(true);
  fireEvent.click(screen.getByText("取消"));
  fireEvent.click(screen.getByText("设置默认授权"));
  await screen.findByText(/暂无可分享/);
  expect(screen.getByText<HTMLButtonElement>("保存授权").disabled).toBe(true);
  expect(save).not.toHaveBeenCalled();
});

test("运行时改权重新取码，冲突不报告成功", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const pair = vi.spyOn(commands, "remotePairingCreate");
  const quick = await openQuick();
  fireEvent.click(await quick.findByRole("switch"));
  await quick.findByRole("img");
  const calls = pair.mock.calls.length;
  fireEvent.click(quick.getByText("设置默认授权"));
  expect(screen.getByText(/仅用于新登录和扫码配对/)).toBeTruthy();
  fireEvent.click(screen.getByLabelText("示例资料库"));
  fireEvent.click(screen.getByText("保存授权"));
  await quick.findByText(/重新扫码/);
  await waitFor(() => expect(pair.mock.calls.length).toBeGreaterThan(calls));
  vi.spyOn(commands, "remotePermissionsSet").mockRejectedValue(
    new Error("conflict"),
  );
  fireEvent.click(quick.getByText("设置默认授权"));
  fireEvent.click(screen.getByText("清空授权"));
  fireEvent.click(screen.getByText("保存授权"));
  await screen.findByText(/无法确认保存结果/);
  expect(screen.getByText<HTMLButtonElement>("保存授权").disabled).toBe(true);
});

test("设置与快捷窗只展示一份有效码，改权后取码失败不显示旧码或允许复制，关闭后重新核权", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const pair = vi.spyOn(commands, "remotePairingCreate");
  const read = vi.spyOn(commands, "remotePermissionsGet");
  render(<RemoteSettingsGroup />);
  fireEvent.click(await screen.findByRole("switch", { name: "启用跨端访问" }));
  await screen.findByRole("img");
  const quick = await openQuick();
  const previous = await quick.findByRole("img");
  expect(screen.getAllByRole("img")).toHaveLength(1);
  const issued = pair.mock.calls.length;
  fireEvent.click(quick.getByText("设置默认授权"));
  fireEvent.click(screen.getByText("取消"));
  expect(quick.getByRole("img")).toBe(previous);
  expect(pair).toHaveBeenCalledTimes(issued);
  fireEvent.click(quick.getByText("设置默认授权"));
  fireEvent.click(screen.getByLabelText("示例资料库"));
  pair.mockRejectedValueOnce(new Error("暂不可用"));
  fireEvent.click(screen.getByText("保存授权"));
  expect(quick.queryByRole("img")).toBeNull();
  await quick.findByText(/未能生成配对码/);
  expect(previous.isConnected).toBe(false);
  expect(screen.queryByRole("img")).toBeNull();
  expect(quick.getByText<HTMLButtonElement>("复制配对链接").disabled).toBe(
    true,
  );
  fireEvent.click(quick.getByText("刷新二维码"));
  await quick.findByRole("img");
  expect(pair.mock.calls.at(-1)?.[0].forceRefresh).toBe(true);
  read.mockRejectedValueOnce(new Error("读取失败"));
  fireEvent.keyDown(document, { key: "Escape" });
  await screen.findByText("刷新授权");
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.queryByText("复制配对链接")).toBeNull();
  fireEvent.click(screen.getByText("刷新授权"));
  await screen.findByRole("img");
  expect(screen.getByText(/示例资料库（只读）/)).toBeTruthy();
});

test("授权变更期间迟到的旧码不能覆盖新修订，刷新失败撤下配对入口", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const pair = vi.spyOn(commands, "remotePairingCreate");
  const read = vi.spyOn(commands, "remotePermissionsGet");
  render(<RemoteSettingsGroup />);
  fireEvent.click(await screen.findByRole("switch", { name: "启用跨端访问" }));
  const previous = await screen.findByRole("img");
  const baseline = pair.mock.calls.length;
  let resolve!: (value: RemotePairingDto) => void;
  pair.mockReturnValueOnce(
    new Promise((done) => {
      resolve = done;
    }),
  );
  fireEvent.click(screen.getByText("刷新二维码"));
  await waitFor(() => expect(pair).toHaveBeenCalledTimes(baseline + 1));
  expect(previous.isConnected).toBe(false);
  try {
    fireEvent.click(screen.getByText("设置默认授权"));
    fireEvent.click(screen.getByLabelText("示例资料库"));
    fireEvent.click(screen.getByText("保存授权"));
    await screen.findByText(/重新扫码/);
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.getByText<HTMLButtonElement>("复制配对链接").disabled).toBe(
      true,
    );
  } finally {
    await act(async () =>
      resolve({
        expiresAt: Date.now() + 300000,
        qr: { size: 1, modules: "1" },
        pairUrl: "invalid",
        ttlSecs: 300,
      }),
    );
  }
  const fresh = await screen.findByRole("img");
  expect(fresh.getAttribute("viewBox")).toBe(previous.getAttribute("viewBox"));
  expect(pair).toHaveBeenCalledTimes(baseline + 2);
  read.mockRejectedValueOnce(new Error("读取失败"));
  fireEvent.click(screen.getByText("刷新设备"));
  await screen.findByText("刷新授权");
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.queryByText("复制配对链接")).toBeNull();
});
