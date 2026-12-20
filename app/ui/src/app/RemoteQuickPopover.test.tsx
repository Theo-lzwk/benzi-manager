import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import { createLibraryMock } from "../mocks/libraryMock";
import {
  commands,
  type RemotePairingDto,
  type RemoteServerStatus,
} from "../ipc";
import { RemoteQuickPopover } from "./RemoteQuickPopover";
import { RemoteSettingsGroup } from "./RemoteSettingsGroup";
afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  Reflect.deleteProperty(navigator, "clipboard");
});
test("快捷启停、复制链接、重新打开复用配对码及跳转设置", async () => {
  const openSettings = vi.fn(),
    writeText = vi.fn();
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const pair = vi.spyOn(commands, "remotePairingCreate");
  render(<RemoteQuickPopover openSettings={openSettings} />);
  const trigger = screen.getByTitle("跨端访问");
  fireEvent.click(trigger);
  fireEvent.click(await screen.findByRole("switch", { name: "启用跨端访问" }));
  await screen.findByRole("img");
  expect(trigger.dataset.state).toBe("running");
  expect(pair.mock.calls.at(-1)?.[0].forceRefresh).toBe(false);
  fireEvent.click(screen.getByText("复制配对链接"));
  await waitFor(() =>
    expect(writeText).toHaveBeenCalledWith(
      expect.stringContaining("/mobile/?pair="),
    ),
  );
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(trigger);
  await screen.findByRole("img");
  expect(pair.mock.calls.at(-1)?.[0].forceRefresh).toBe(false);
  fireEvent.click(screen.getByRole("switch"));
  await screen.findByText("已停止");
  expect(trigger.dataset.state).toBe("off");
  fireEvent.pointerDown(document.body);
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(trigger);
  fireEvent.click(screen.getByText("打开完整设置"));
  expect(openSettings).toHaveBeenCalledOnce();
});

test("从设置页打开快捷浮层时等待旧配对请求完成", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  let finish!: (value: RemotePairingDto) => void;
  const pair = vi.spyOn(commands, "remotePairingCreate").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  render(
    <>
      <RemoteQuickPopover openSettings={vi.fn()} />
      <RemoteSettingsGroup />
    </>,
  );
  fireEvent.click(await screen.findByRole("switch", { name: "启用跨端访问" }));
  await waitFor(() => expect(pair).toHaveBeenCalledTimes(1));
  try {
    fireEvent.click(screen.getByTitle("跨端访问"));
    const dialog = within(await screen.findByRole("dialog"));
    await dialog.findByRole("switch");
    expect(pair).toHaveBeenCalledTimes(1);
  } finally {
    await act(async () => {
      finish({
        pairUrl: "http://127.0.0.1:18420/mobile/?pair=old",
        ttlSecs: 300,
        expiresAt: Date.now() + 300000,
        qr: { size: 1, modules: "1" },
      });
    });
  }
  await within(screen.getByRole("dialog")).findByRole("img");
  expect(pair).toHaveBeenCalledTimes(2);
});

test("完整设置启服时使快捷入口尚未返回的旧状态失效", async () => {
  mockIPC(createLibraryMock(1), { shouldMockEvents: true });
  const stopped = await commands.remoteStatus();
  let finish!: (value: RemoteServerStatus) => void;
  vi.spyOn(commands, "remoteStatus").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  render(
    <>
      <RemoteQuickPopover openSettings={vi.fn()} />
      <RemoteSettingsGroup />
    </>,
  );
  const trigger = screen.getByTitle("跨端访问");
  try {
    fireEvent.click(
      await screen.findByRole("switch", { name: "启用跨端访问" }),
    );
    await waitFor(() => expect(trigger.dataset.state).toBe("running"));
  } finally {
    await act(async () => finish(stopped));
  }
  expect(trigger.dataset.state).toBe("running");
});

test("读取失败显示琥珀色状态且没有圆点", async () => {
  vi.spyOn(commands, "remoteStatus").mockRejectedValue(new Error("读取失败"));
  render(<RemoteQuickPopover openSettings={vi.fn()} />);
  const trigger = screen.getByTitle("跨端访问");
  await waitFor(() => expect(trigger.dataset.state).toBe("error"));
  expect(trigger.querySelector(".remote-dot")).toBeNull();
});
