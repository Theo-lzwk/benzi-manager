import { afterEach, expect, test, vi } from "vitest";
import {
  act,
  cleanup,
  render,
  screen,
  fireEvent,
  waitFor,
} from "@testing-library/react";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { createLibraryMock } from "../mocks/libraryMock";
import { RemoteSettingsGroup, RemotePanel } from "./RemoteSettingsGroup";
import { accessGeneration } from "./RemoteAccessChange";
import {
  commands,
  type RemotePairingDto,
  type RemotePermissionsDto,
  type RemoteServerStatus,
} from "../ipc";
afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

test("服务已启动仍等待首次授权，授权更新自动换码，过期立即停用复制", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const status = await commands.remoteStatus();
  const permissions = await commands.remotePermissionsGet();
  let ready!: (value: RemotePermissionsDto) => void;
  const read = vi
    .spyOn(commands, "remotePermissionsGet")
    .mockReturnValueOnce(
      new Promise((resolve) => {
        ready = resolve;
      }),
    )
    .mockResolvedValue({ ...permissions, revision: "next" });
  const pair = vi.spyOn(commands, "remotePairingCreate");
  render(
    <RemotePanel
      generation={accessGeneration()}
      status={{
        ...status,
        running: true,
        enabled: true,
        addresses: [
          {
            kind: "lan",
            url: "http://localhost",
            label: "本地",
            recommended: true,
          },
        ],
      }}
    />,
  );
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  expect(pair).not.toHaveBeenCalled();
  expect(screen.queryByRole("img")).toBeNull();
  await act(async () => ready(permissions));
  const original = await screen.findByRole("img");
  vi.useFakeTimers();
  pair.mockResolvedValueOnce({
    pairUrl: "invalid",
    expiresAt: Date.now() + 250,
    ttlSecs: 1,
    qr: { size: 1, modules: "1" },
  });
  await act(async () => {
    fireEvent.click(screen.getByText("刷新设备"));
  });
  expect(original.isConnected).toBe(false);
  expect(screen.getByRole("img")).toBeTruthy();
  expect(pair).toHaveBeenCalledTimes(2);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(250);
  });
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.getByText("配对码已过期")).toBeTruthy();
  expect(screen.getByText<HTMLButtonElement>("复制配对链接").disabled).toBe(
    true,
  );
});
test("快捷浮层与设置页共享地址偏好，地址变动优先保留类型", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const status = await commands.remoteStatus();
  function panel(quick: boolean, url: string) {
    return (
      <RemotePanel
        quick={quick}
        generation={accessGeneration()}
        status={{
          ...status,
          running: true,
          enabled: true,
          addresses: [
            {
              kind: "lan",
              url: "http://localhost",
              label: "本地",
              recommended: true,
            },
            { kind: "external", url, label: "外部", recommended: false },
          ],
        }}
      />
    );
  }
  try {
    const view = render(panel(true, "https://example.invalid"));
    fireEvent.change(await screen.findByLabelText("配对地址"), {
      target: { value: "https://example.invalid" },
    });
    view.unmount();
    render(panel(false, "https://new.invalid"));
    expect(
      ((await screen.findByLabelText("配对地址")) as HTMLSelectElement).value,
    ).toBe("https://new.invalid");
  } finally {
    localStorage.removeItem("remote.pairKind");
    localStorage.removeItem("remote.pairAddress");
  }
});
async function mount() {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  render(<RemoteSettingsGroup />);
  return screen.findByRole("switch", { name: "启用跨端访问" });
}
test("教程含三种部署方式，支持 Esc 和遮罩", async () => {
  await mount();
  const button = screen.getByLabelText("跨端访问与远程部署教程");
  fireEvent.click(button);
  const dialog = screen.getByRole("dialog");
  for (const word of ["专用网络", "Tailscale", "Nginx", "NAS", "Docker"])
    expect(dialog.textContent).toContain(word);
  fireEvent.keyDown(dialog, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(button);
  fireEvent.click(screen.getByRole("dialog"));
  expect(screen.queryByRole("dialog")).toBeNull();
});
test("首次启用显示 PIN，保存外部地址与密码，刷新配对并停服", async () => {
  const save = vi.spyOn(commands, "remoteSettingsSet");
  const pair = vi.spyOn(commands, "remotePairingCreate");
  const toggle = await mount();
  fireEvent.click(toggle);
  await screen.findByText("123456");
  fireEvent.click(screen.getByText("我已记住"));
  expect(screen.queryByText("123456")).toBeNull();
  expect((await screen.findByRole("img")).tagName).toBe("svg");
  fireEvent.change(screen.getByLabelText("外部访问地址（Base URL）"), {
    target: { value: "https://example.invalid" },
  });
  fireEvent.change(screen.getByLabelText("新密码"), {
    target: { value: "abcdef" },
  });
  fireEvent.click(screen.getByText("保存跨端设置"));
  await screen.findByText(/外部地址 ·/);
  expect(save.mock.calls.at(-1)?.[0]).toMatchObject({
    newPassword: "abcdef",
    revokeSessionsOnPasswordChange: true,
  });
  fireEvent.change(screen.getByLabelText("配对地址"), {
    target: { value: "https://example.invalid" },
  });
  await waitFor(() =>
    expect(pair).toHaveBeenLastCalledWith({
      baseUrl: "https://example.invalid",
      forceRefresh: false,
      role: "admin",
    }),
  );
  const calls = pair.mock.calls.length;
  fireEvent.click(screen.getByText("刷新二维码"));
  await waitFor(() => expect(pair.mock.calls.length).toBeGreaterThan(calls));
  expect(pair.mock.calls.at(-1)?.[0].forceRefresh).toBe(true);
  const regenerate = vi.spyOn(commands, "remotePinRegenerate");
  fireEvent.click(screen.getByText("随机刷新 6 位 PIN"));
  await screen.findByText("654321");
  expect(regenerate).toHaveBeenCalledWith({ revokeSessions: true });
  fireEvent.click(toggle);
  await screen.findByText("已停止");
  expect(screen.queryByText("654321")).toBeNull();
  expect(screen.queryByRole("img")).toBeNull();
});
test("刷新时等待在途配对请求，避免旧码覆盖新码", async () => {
  let finish!: (pair: RemotePairingDto) => void;
  const pair = vi.spyOn(commands, "remotePairingCreate").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  fireEvent.click(await mount());
  await waitFor(() => expect(pair).toHaveBeenCalledTimes(1));
  fireEvent.click(screen.getByText("刷新二维码"));
  expect(pair).toHaveBeenCalledTimes(1);
  await act(async () => {
    finish({
      pairUrl: "http://127.0.0.1:18420/mobile/?pair=old",
      ttlSecs: 300,
      expiresAt: Date.now() + 300000,
      qr: { size: 1, modules: "1" },
    });
  });
  await waitFor(() => expect(pair).toHaveBeenCalledTimes(2));
  expect((await screen.findByRole("img")).tagName).toBe("svg");
});

test("后端就绪后自动刷新运行状态", async () => {
  const pending: RemoteServerStatus = {
    enabled: true,
    running: false,
    bindMode: "loopback",
    port: 18420,
    externalUrl: null,
    trustProxy: false,
    serverName: "测试",
    hasPassword: true,
    activeSessions: 0,
    addresses: [],
    lastError: null,
  };
  const status = vi
    .spyOn(commands, "remoteStatus")
    .mockResolvedValueOnce(pending)
    .mockResolvedValue({ ...pending, running: true });
  await mount();
  expect(screen.getByText("已停止")).toBeTruthy();
  await screen.findByText("运行中", {}, { timeout: 3000 });
  expect(status).toHaveBeenCalledTimes(2);
});

test("单台与全部注销", async () => {
  vi.spyOn(commands, "remoteSessionsList").mockResolvedValue([
    {
      id: 3,
      role: "admin",
      online: true,
      permanent: true,
      deviceId: "dev-1",
      deviceName: "手机",
      userAgent: "",
      lastSeenAt: Date.now(),
      createdAt: 1,
      expiresAt: 4102444800000,
    },
  ]);
  const revoke = vi.spyOn(commands, "remoteSessionsRevoke");
  await mount();
  fireEvent.click(await screen.findByRole("button", { name: "设备连接管理" }));
  await screen.findByRole("dialog", { name: "设备连接管理" });
  await screen.findByText("管理员 · 永久");
  await screen.findByText("在线");
  fireEvent.click(await screen.findByLabelText("移除 手机"));
  await waitFor(() =>
    expect(screen.getByText<HTMLButtonElement>("全部移除").disabled).toBe(
      false,
    ),
  );
  fireEvent.click(screen.getByText("全部移除"));
  expect(revoke.mock.calls).toEqual([
    [{ sessionId: 3 }],
    [{ sessionId: null }],
  ]);
});

test("旧 PIN 无法反查时引导重设", async () => {
  await mount();
  vi.spyOn(commands, "remotePinReveal").mockResolvedValue({ pin: null });
  fireEvent.click(screen.getByTitle("查看当前 PIN"));
  await screen.findByText(/旧版本设置的密码无法反查，请点「随机刷新」/);
});

test("停服可刷新、隐藏和重新查看管理员 PIN", async () => {
  await mount();
  const reveal = vi
    .spyOn(commands, "remotePinReveal")
    .mockResolvedValue({ pin: "654321" });
  vi.spyOn(commands, "remotePinRegenerate").mockImplementation(async () => ({
    status: await commands.remoteStatus(),
    generatedPin: "654321",
  }));
  fireEvent.click(screen.getByText("随机刷新 6 位 PIN"));
  await screen.findByText("654321");
  fireEvent.click(screen.getByTitle("隐藏当前 PIN"));
  expect(screen.queryByText("654321")).toBeNull();
  fireEvent.click(screen.getByTitle("查看当前 PIN"));
  await screen.findByText("654321");
  expect(reveal).toHaveBeenCalledWith({ role: "admin" });
});

test("访客开关与访客配对、刷新相互独立", async () => {
  const toggle = await mount();
  fireEvent.click(toggle);
  await screen.findByRole("img");
  const pair = vi.spyOn(commands, "remotePairingCreate");
  const status = { ...(await commands.remoteStatus()), guestEnabled: true };
  vi.spyOn(commands, "remoteStatus").mockResolvedValue(status);
  vi.spyOn(commands, "remoteSettingsSet").mockResolvedValue({
    status,
    generatedPin: null,
  });
  fireEvent.click(screen.getByRole("switch", { name: "只读访客访问" }));
  await screen.findByLabelText("配对角色");
  await screen.findByRole("img");
  fireEvent.change(screen.getByLabelText("配对角色"), {
    target: { value: "reader" },
  });
  expect((screen.getByLabelText("配对角色") as HTMLSelectElement).value).toBe(
    "reader",
  );
  await waitFor(() => expect(pair.mock.calls.at(-1)?.[0].role).toBe("reader"));
  const refresh = vi
    .spyOn(commands, "remotePinRegenerate")
    .mockResolvedValue({ status, generatedPin: "987654" });
  fireEvent.click(screen.getByText("刷新访客 PIN"));
  await screen.findByText("987654");
  expect(refresh).toHaveBeenCalledWith({
    role: "reader",
    revokeSessions: true,
  });
});
