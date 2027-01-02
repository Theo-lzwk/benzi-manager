import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import {
  commands,
  EVENTS,
  type RemotePairingDto,
  type RemotePermissionsDto,
} from "../ipc";
import { emitMockEvent } from "../ipc/mockEvents";
import { WindowClose } from "./WindowClose";
import { createLibraryMock } from "../mocks/libraryMock";
import { changeRemoteAccess } from "./RemoteAccessChange";
import { RemoteQuickPopover } from "./RemoteQuickPopover";
import { RemoteSettingsGroup } from "./RemoteSettingsGroup";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

function deferred<T = void>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((ok, fail) => {
    resolve = ok;
    reject = fail;
  });
  return { promise, resolve, reject };
}

async function service(guestEnabled = false) {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const initial = await commands.remoteStatus();
  const permissions = await commands.remotePermissionsGet();
  let port = 20772;
  let revision = "1";
  const advance = () => {
    revision = "2";
  };
  const snapshot = () => ({ ...permissions, revision });
  const status = () => ({
    ...initial,
    enabled: true,
    running: true,
    hasPassword: true,
    port,
    guestEnabled,
    addresses: [
      {
        kind: "loopback" as const,
        label: "合成",
        url: "synthetic-" + port,
        recommended: true,
      },
    ],
  });
  const readStatus = vi
    .spyOn(commands, "remoteStatus")
    .mockImplementation(async () => status());
  const read = vi
    .spyOn(commands, "remotePermissionsGet")
    .mockImplementation(async () => snapshot());
  vi.spyOn(commands, "remoteSessionsList").mockResolvedValue([
    {
      id: 7,
      role: "reader",
      online: true,
      permanent: false,
      deviceId: null,
      deviceName: "模拟设备",
      userAgent: "",
      lastSeenAt: 1,
      createdAt: 1,
      expiresAt: 4102444800000,
    },
  ]);
  const issued: string[] = [];
  const pair = vi
    .spyOn(commands, "remotePairingCreate")
    .mockImplementation(async ({ baseUrl }) => {
      if (baseUrl !== status().addresses[0].url) throw new Error("地址已失效");
      issued.push(revision);
      return {
        ttlSecs: 300,
        expiresAt: Date.now() + 300000,
        qr: { size: Number(revision), modules: "1" },
        pairUrl: "invalid-" + revision,
      };
    });
  const copy = vi
    .spyOn(navigator.clipboard, "writeText")
    .mockResolvedValue(undefined);
  // 只冻结轮询。回执后无需推进时钟即可看到新码。
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  const gate = deferred();
  const apply = vi.fn(async () => {
    await gate.promise;
    advance();
    return { status: status(), generatedPin: null };
  });
  vi.spyOn(commands, "remoteSessionsRevoke").mockImplementation(async () => {
    await apply();
    return 1;
  });
  vi.spyOn(commands, "remotePinRegenerate").mockImplementation(apply);
  vi.spyOn(commands, "remoteSettingsSet").mockImplementation(async (args) => {
    await apply();
    port = args.port;
    guestEnabled = args.guestEnabled ?? guestEnabled;
    return { status: status(), generatedPin: null };
  });
  vi.spyOn(commands, "remotePermissionsSet").mockImplementation(async () => {
    await apply();
    return snapshot();
  });
  return {
    gate,
    apply,
    read,
    readStatus,
    snapshot,
    advance,
    issued,
    copy,
    pair,
    status,
  };
}

function toggleQuick() {
  fireEvent.click(screen.getByTitle("跨端访问"));
}

function unavailable() {
  expect(screen.queryByRole("img")).toBeNull();
  expect(screen.queryByText("复制配对链接")).toBeNull();
}

async function selectGuest(entry: "快捷窗" | "完整设置") {
  const mock = await service(true);
  if (entry === "快捷窗") {
    render(<RemoteQuickPopover openSettings={vi.fn()} />);
    toggleQuick();
  } else render(<RemoteSettingsGroup />);
  await screen.findByRole("img");
  expect(screen.getByLabelText<HTMLSelectElement>("配对角色").value).toBe(
    "admin",
  );
  fireEvent.change(screen.getByLabelText("配对角色"), {
    target: { value: "reader" },
  });
  await screen.findByRole("img");
  const roles = () => mock.pair.mock.calls.map(([args]) => args.role);
  expect(roles()).toEqual(["admin", "reader"]);
  return { ...mock, roles };
}

test.each([
  ["快捷窗", "Escape"],
  ["快捷窗", "mouse"],
  ["默认授权", "touch"],
  ["设备授权", "mouse"],
  ["设备授权", "touch"],
  ["设备授权", "Escape"],
  ["设备授权", "遮罩"],
] as const)(
  "%s · 退出询问由 %s 取消时只关闭顶层，保留下层选择",
  async (layer, method) => {
    const { read, snapshot, roles, apply } = await selectGuest("快捷窗");
    const close = vi.spyOn(commands, "appWindowClose");
    render(<WindowClose viewer={{ current: null }} />);
    const quick = screen.getByRole("dialog", { name: "跨端访问" });
    const code = within(quick).getByRole("img");
    if (layer === "设备授权") {
      read.mockResolvedValue({
        ...snapshot(),
        sessions: [{ sessionId: 7, grants: [] }],
      });
      await act(async () => {
        fireEvent.click(
          within(quick).getByRole("button", { name: "设备连接管理" }),
        );
      });
      fireEvent.click(screen.getByLabelText("设置授权 模拟设备"));
    } else if (layer === "默认授权") {
      fireEvent.click(within(quick).getByText("设置默认授权"));
    }
    const draft =
      layer === "快捷窗"
        ? null
        : screen.getByLabelText<HTMLInputElement>("示例资料库");
    if (draft) fireEvent.click(draft);
    await act(() => emitMockEvent(EVENTS.appCloseRequested, null));
    const prompt = screen.getByRole("dialog", { name: "关闭窗口时" });
    const cancel = within(prompt).getByText("取消");
    await act(async () => {
      if (method === "Escape") {
        // 测试环境不会自动触发原生对话框的 cancel，只有 Esc 未被拦截才模拟它。
        if (fireEvent.keyDown(cancel, { key: "Escape" }))
          fireEvent(prompt, new Event("cancel", { cancelable: true }));
      } else {
        const target = method === "遮罩" ? prompt : cancel;
        fireEvent.pointerDown(target, {
          pointerType: method === "touch" ? "touch" : "mouse",
          button: 0,
        });
        fireEvent.click(target);
      }
    });
    expect(close.mock.calls).toEqual([[{ action: "cancel" }]]);
    expect(prompt.isConnected).toBe(false);
    expect(quick.isConnected).toBe(true);
    expect(within(quick).getByRole("img")).toBe(code);
    expect(roles()).toEqual(["admin", "reader"]);
    if (draft) {
      expect(draft.isConnected && draft.checked).toBe(true);
      fireEvent.keyDown(draft, { key: "Escape" });
      expect(draft.isConnected).toBe(false);
    }
    if (layer === "设备授权") {
      const devices = screen.getByRole("dialog", { name: "设备连接管理" });
      const button = within(devices).getByText("关闭");
      fireEvent.pointerDown(button);
      fireEvent.click(button);
      expect(devices.isConnected).toBe(false);
    }
    expect(apply).not.toHaveBeenCalled();
    expect(quick.isConnected).toBe(true);
    fireEvent.keyDown(quick, { key: "Escape" });
    expect(quick.isConnected).toBe(false);
    expect(document.activeElement).toBe(screen.getByTitle("跨端访问"));
    toggleQuick();
    await screen.findByRole("img");
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(roles()).toEqual(["admin", "reader", "admin"]);
  },
);

test.each([
  ["快捷窗", "状态"],
  ["完整设置", "状态"],
  ["快捷窗", "授权"],
  ["完整设置", "授权"],
] as const)(
  "%s · 保存默认授权后%s重读失败，重试仍发只读访客码",
  async (entry, failure) => {
    const { readStatus, read, gate, snapshot, roles, copy } =
      await selectGuest(entry);
    fireEvent.click(screen.getByText("设置默认授权"));
    fireEvent.click(screen.getByLabelText("示例资料库"));
    fireEvent.change(screen.getByLabelText("示例资料库 权限"), {
      target: { value: "admin" },
    });
    fireEvent.click(screen.getByText("保存授权"));
    const statusFailed = failure === "状态";
    (statusFailed ? readStatus : read).mockRejectedValueOnce(
      new Error("暂不可用"),
    );
    await act(async () => gate.resolve());
    unavailable();
    const current = deferred<RemotePermissionsDto>();
    read.mockReturnValueOnce(current.promise);
    await act(async () => {
      fireEvent.click(
        screen.getByText(statusFailed ? "重新读取跨端设置" : "刷新授权"),
      );
    });
    unavailable();
    expect(roles()).toEqual(["admin", "reader"]);
    await act(async () => current.resolve(snapshot()));
    await screen.findByRole("img");
    expect(roles()).toEqual(["admin", "reader", "reader"]);
    expect(screen.getByLabelText<HTMLSelectElement>("配对角色").value).toBe(
      "reader",
    );
    fireEvent.click(screen.getByText("复制配对链接"));
    expect(copy.mock.calls).toEqual([["invalid-2"]]);
  },
);

test.each(["快捷窗", "完整设置"] as const)(
  "%s · 访客暂不可用时暂停，恢复后按原角色取码，改用管理员须明确选择",
  async (entry) => {
    const { readStatus, status, roles, copy, gate } = await selectGuest(entry);
    async function refresh(guestEnabled?: boolean) {
      readStatus.mockResolvedValueOnce({ ...status(), guestEnabled });
      await act(async () => changeRemoteAccess(async () => {}));
    }
    fireEvent.click(screen.getByText("设置默认授权"));
    fireEvent.click(screen.getByLabelText("示例资料库"));
    readStatus.mockResolvedValueOnce({ ...status(), guestEnabled: false });
    fireEvent.click(screen.getByText("保存授权"));
    await act(async () => gate.resolve());
    expect(screen.getByText("授权已保存，旧配对码已失效。")).toBeTruthy();
    expect(roles()).toEqual(["admin", "reader"]);
    unavailable();
    expect(screen.getByText("扫码配对已暂停")).toBeTruthy();
    expect(screen.getByLabelText<HTMLSelectElement>("配对角色").value).toBe(
      "reader",
    );
    await refresh(true);
    expect(roles()).toEqual(["admin", "reader", "reader"]);
    expect(screen.getByRole("img")).toBeTruthy();
    await refresh(undefined);
    unavailable();
    expect(roles()).toEqual(["admin", "reader", "reader"]);
    expect(copy).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("配对角色"), {
      target: { value: "admin" },
    });
    await screen.findByRole("img");
    expect(roles()).toEqual(["admin", "reader", "reader", "admin"]);
  },
);

test.each(["快捷窗", "完整设置"] as const)(
  "%s · 在途访客码迟到，不能覆盖重读失败后的选择或供复制",
  async (entry) => {
    const { readStatus, pair, roles, copy } = await selectGuest(entry);
    const old = deferred<RemotePairingDto>();
    pair.mockReturnValueOnce(old.promise);
    try {
      await act(async () => {
        fireEvent.click(screen.getByText("刷新二维码"));
      });
      expect(roles()).toEqual(["admin", "reader", "reader"]);
      readStatus.mockRejectedValueOnce(new Error("暂不可用"));
      await act(async () => changeRemoteAccess(async () => {}));
      unavailable();
      await act(async () => {
        fireEvent.click(screen.getByText("重新读取跨端设置"));
      });
      expect(screen.getByLabelText<HTMLSelectElement>("配对角色").value).toBe(
        "reader",
      );
      expect(screen.getByText<HTMLButtonElement>("复制配对链接").disabled).toBe(
        true,
      );
    } finally {
      await act(async () =>
        old.resolve({
          ttlSecs: 300,
          expiresAt: Date.now() + 300000,
          qr: { size: 1, modules: "1" },
          pairUrl: "stale",
        }),
      );
    }
    expect(roles()).toEqual(["admin", "reader", "reader", "reader"]);
    fireEvent.click(screen.getByText("复制配对链接"));
    expect(copy.mock.calls).toEqual([["invalid-1"]]);
  },
);

test("设置页的只读选择不受快捷窗开关影响，重新打开快捷窗仍按首次默认配对", async () => {
  const { roles } = await selectGuest("完整设置");
  render(<RemoteQuickPopover openSettings={vi.fn()} />);
  toggleQuick();
  await within(screen.getByRole("dialog")).findByRole("img");
  fireEvent.change(screen.getByLabelText("配对角色"), {
    target: { value: "reader" },
  });
  await screen.findByRole("img");
  toggleQuick();
  await screen.findByRole("img");
  expect(screen.getByLabelText<HTMLSelectElement>("配对角色").value).toBe(
    "reader",
  );
  toggleQuick();
  await within(screen.getByRole("dialog")).findByRole("img");
  expect(screen.getByLabelText<HTMLSelectElement>("配对角色").value).toBe(
    "admin",
  );
  expect(roles()).toEqual([
    "admin",
    "reader",
    "admin",
    "reader",
    "reader",
    "admin",
  ]);
});

test.each([
  ["快捷→设置", "移除 模拟设备"],
  ["设置→快捷", "全部移除"],
  ["设置→快捷", "随机刷新 6 位 PIN"],
  ["设置→快捷", "保存跨端设置"],
  ["设置→快捷", "只读访客访问"],
] as const)(
  "%s · %s 待生效时不发码，回执后核实状态和授权再发码",
  async (path, change) => {
    const { gate, apply, issued, read, readStatus, copy } = await service();
    render(<RemoteSettingsGroup />);
    render(<RemoteQuickPopover openSettings={vi.fn()} />);
    await screen.findByRole("img");
    if (path === "快捷→设置") {
      toggleQuick();
      await within(screen.getByRole("dialog")).findByRole("img");
    }
    const old = screen.getByRole("img");
    const count = issued.length;
    try {
      if (change === "全部移除" || change === "移除 模拟设备") {
        const entry =
          path === "快捷→设置" ? within(screen.getByRole("dialog")) : screen;
        fireEvent.click(entry.getByRole("button", { name: "设备连接管理" }));
        fireEvent.click(await screen.findByRole("button", { name: change }));
        fireEvent.click(screen.getByText("关闭"));
      } else if (change === "只读访客访问") {
        fireEvent.click(screen.getByRole("switch", { name: change }));
      } else {
        if (change === "保存跨端设置")
          fireEvent.change(screen.getByLabelText("监听端口"), {
            target: { value: "20773" },
          });
        fireEvent.click(screen.getByText(change));
      }
      expect(apply).toHaveBeenCalledOnce();
      unavailable();
      await act(async () => {
        if (path === "快捷→设置")
          fireEvent.keyDown(document, { key: "Escape" });
        else toggleQuick();
      });
      unavailable();
      expect(issued).toHaveLength(count);
      read.mockClear();
      readStatus.mockClear();
      await act(async () => gate.resolve());
      expect(readStatus).toHaveBeenCalled();
      expect(read).toHaveBeenCalled();
      expect(issued.slice(count)).toEqual(["2"]);
      expect(old.isConnected).toBe(false);
      expect(screen.getByRole("img")).toBeTruthy();
      if (change === "只读访客访问")
        expect(screen.getByLabelText("配对角色")).toBeTruthy();
      fireEvent.click(screen.getByText("复制配对链接"));
      expect(copy.mock.calls).toEqual([["invalid-2"]]);
    } finally {
      await act(async () => gate.resolve());
    }
  },
);

test("授权保存中卸载快捷窗，拒绝后重新核权失败可重试，较早的授权读回不覆盖新码", async () => {
  const { gate, read, readStatus, snapshot, advance, issued } = await service();
  render(<RemoteSettingsGroup />);
  const quick = render(<RemoteQuickPopover openSettings={vi.fn()} />);
  await screen.findByRole("img");
  const stale = deferred<RemotePermissionsDto>();
  const old = snapshot();
  read.mockReturnValueOnce(stale.promise);
  fireEvent.click(screen.getByText("刷新设备"));
  toggleQuick();
  const dialog = within(screen.getByRole("dialog"));
  await dialog.findByRole("img");
  fireEvent.click(dialog.getByText("设置默认授权"));
  fireEvent.click(screen.getByLabelText("示例资料库"));
  fireEvent.click(screen.getByText("保存授权"));
  quick.unmount();
  readStatus.mockClear();
  read.mockRejectedValueOnce(new Error("授权暂不可用"));
  try {
    unavailable();
    // 另一操作先改了授权，提交被拒绝，旧修订同样不可再用。
    advance();
    await act(async () => gate.reject(new Error("保存冲突")));
    expect(readStatus).toHaveBeenCalled();
    unavailable();
    fireEvent.click(screen.getByText("刷新授权"));
    const fresh = await screen.findByRole("img");
    await act(async () => stale.resolve(old));
    expect(screen.getByRole("img")).toBe(fresh);
    expect(issued).toEqual(["1", "1", "2"]);
  } finally {
    await act(async () => {
      gate.resolve();
      stale.resolve(old);
    });
  }
});

test("设置页卸载后快捷窗重读状态失败，重试仍须等新授权读回", async () => {
  const { gate, read, readStatus, snapshot, issued } = await service();
  const settings = render(<RemoteSettingsGroup />);
  render(<RemoteQuickPopover openSettings={vi.fn()} />);
  await screen.findByRole("img");
  fireEvent.click(screen.getByText("随机刷新 6 位 PIN"));
  settings.unmount();
  toggleQuick();
  readStatus.mockRejectedValueOnce(new Error("状态暂不可用"));
  await act(async () => gate.resolve());
  unavailable();
  const current = deferred<RemotePermissionsDto>();
  read.mockReturnValueOnce(current.promise);
  await act(async () => {
    fireEvent.click(screen.getByText("重新读取跨端设置"));
  });
  unavailable();
  await act(async () => current.resolve(snapshot()));
  expect(issued).toEqual(["1", "2"]);
  expect(screen.getByRole("img")).toBeTruthy();
});

test("重叠写入等待最后一项，期间新挂载的入口也不提前读状态或发码", async () => {
  const { readStatus, issued } = await service();
  const first = deferred();
  const last = deferred();
  const writes = Promise.all([
    changeRemoteAccess(() => first.promise),
    changeRemoteAccess(() => last.promise),
  ]);
  render(<RemoteSettingsGroup />);
  try {
    await act(async () => first.resolve());
    expect(readStatus).not.toHaveBeenCalled();
    unavailable();
  } finally {
    await act(async () => {
      last.resolve();
      await writes;
    });
  }
  expect(issued).toEqual(["1"]);
  expect(screen.getByRole("img")).toBeTruthy();
});
