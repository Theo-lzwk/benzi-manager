import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { emitMockEvent as emit } from "../ipc/mockEvents";
import { commands, EVENTS, type UpdateCheckResult } from "../ipc";
import { freezeDesktop } from "../ipc/desktop";
import { UpdateSection, UpdateView, useUpdates } from "./UpdateSection";

const latest: UpdateCheckResult = {
  currentVersion: "1.0.0",
  version: null,
  date: null,
  body: null,
  installMode: "portable",
  status: "up_to_date",
};
const available: UpdateCheckResult = {
  ...latest,
  status: "available",
  version: "1.1.0",
  date: "2026-01-01",
  body: "改进阅读体验",
};
beforeEach(() => {
  mockIPC(() => null, { shouldMockEvents: true });
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.useRealTimers();
});
function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}
test("检查失败后重试显示最新版本", async () => {
  vi.spyOn(commands, "appUpdateCheck")
    .mockRejectedValueOnce(new Error("离线"))
    .mockResolvedValue(latest);
  render(<UpdateSection />);
  const row = screen.getByText("未检查").closest(".update-row")!;
  expect(row.contains(screen.getByRole("button", { name: "检查更新" }))).toBe(
    true,
  );
  click("检查更新");
  expect(row.contains(screen.getByText("正在检查…"))).toBe(true);
  expect(screen.getByRole("button", { name: "检查更新" })).toHaveProperty(
    "disabled",
    true,
  );
  expect(row.contains(await screen.findByRole("alert"))).toBe(true);
  click("重试");
  await screen.findByText("正式版暂无更新");
});
test("版本卡片的两个操作同排，重新检查可返回最新状态", async () => {
  vi.spyOn(commands, "appUpdateCheck")
    .mockResolvedValueOnce(available)
    .mockResolvedValueOnce(latest);
  render(<UpdateSection />);
  click("检查更新");
  const install = await screen.findByRole("button", { name: "下载并安装" });
  expect(
    install
      .closest(".update-card .update-row")
      ?.contains(screen.getByRole("button", { name: "重新检查" })),
  ).toBe(true);
  click("重新检查");
  await screen.findByText("正式版暂无更新");
});
test("便携版显示新版本、安装失败重试及进度", async () => {
  vi.spyOn(commands, "appUpdateCheck").mockResolvedValue(available);
  vi.spyOn(commands, "appUpdateInstall")
    .mockRejectedValueOnce(new Error("失败"))
    .mockImplementation(() => new Promise(() => {}));
  render(<UpdateSection />);
  click("检查更新");
  await screen.findByText("发现新版本 v1.1.0");
  screen.getByText("改进阅读体验");
  screen.getByText("当前为便携版，点击更新将启动正式安装程序");
  click("下载并安装");
  await screen.findByRole("alert");
  click("重试");
  await act(() =>
    emit(EVENTS.updateProgress, {
      downloaded: 1024,
      total: 2048,
      phase: "downloading",
    }),
  );
  expect(screen.getByRole<HTMLProgressElement>("progressbar").value).toBe(50);
  expect(
    screen
      .getByRole("progressbar")
      .closest(".update-progress")
      ?.contains(screen.getByText(/50% 1.0 KB .* 2.0 KB/)),
  ).toBe(true);
  await act(() =>
    emit(EVENTS.updateProgress, {
      downloaded: 2048,
      total: 2048,
      phase: "installing",
    }),
  );
  screen.getByText(/正在校验签名并安装/);
});
test("安装失败后可以重新检查更新", async () => {
  vi.spyOn(commands, "appUpdateCheck")
    .mockResolvedValueOnce(available)
    .mockResolvedValue(latest);
  vi.spyOn(commands, "appUpdateInstall").mockRejectedValue(new Error("失败"));
  render(<UpdateSection />);
  click("检查更新");
  await screen.findByText("发现新版本 v1.1.0");
  click("下载并安装");
  await screen.findByRole("alert");
  click("检查更新");
  await screen.findByText("正式版暂无更新");
  expect(screen.queryByRole("alert")).toBeNull();
});

test("同一轮事件中的重复检查只发送一次请求", async () => {
  const check = vi.spyOn(commands, "appUpdateCheck").mockResolvedValue(latest);
  const { result } = renderHook(() => useUpdates());
  await act(async () => {
    await Promise.all([result.current.check(), result.current.check()]);
  });
  expect(check).toHaveBeenCalledTimes(1);
  expect(result.current.result).toEqual(latest);
});

function Session({ ready }: { ready: boolean }) {
  const updates = useUpdates(ready);
  return <UpdateView {...updates} />;
}
test("就绪三秒后仅静默检查一次", async () => {
  vi.useFakeTimers();
  const check = vi
    .spyOn(commands, "appUpdateCheckAutomatic")
    .mockRejectedValue(new Error("离线"));
  const view = render(<Session ready />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(2999);
  });
  expect(check).not.toHaveBeenCalled();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1);
  });
  view.rerender(<Session ready={false} />);
  view.rerender(<Session ready />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(3000);
  });
  expect(check).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("关闭自动检查时不请求，开启后直接显示已发现的版本", async () => {
  vi.useFakeTimers();
  const check = vi
    .spyOn(commands, "appUpdateCheckAutomatic")
    .mockResolvedValue(available);
  const view = render(<Session ready={false} />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(4000);
  });
  expect(check).not.toHaveBeenCalled();
  view.rerender(<Session ready />);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(3000);
  });
  screen.getByText("发现新版本 v1.1.0");
  expect(check).toHaveBeenCalledTimes(1);
});

test.each([false, true])(
  "静默检查到期遇到切换准备，解冻时禁用=%s",
  async (disabled) => {
    vi.useFakeTimers();
    const check = vi
      .spyOn(commands, "appUpdateCheckAutomatic")
      .mockResolvedValue(latest);
    const view = render(<Session ready />);
    const resume = freezeDesktop();
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(4000);
      });
      expect(check).not.toHaveBeenCalled();
      if (disabled) view.rerender(<Session ready={false} />);
    } finally {
      await act(async () => resume());
    }
    expect(check).toHaveBeenCalledTimes(disabled ? 0 : 1);
  },
);
