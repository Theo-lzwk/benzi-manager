import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { commands } from "../ipc";
import { StatusBar } from "./StatusBar";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("任务摘要上报恢复阶段时，只在实际运行期间显示正在恢复索引", async () => {
  let running = 0;
  let phase = "restore_index";
  mockIPC((command) => {
    if (command !== "jobs_summary") throw new Error(command);
    return {
      queued: [0, 1 - running, 0, 0],
      running,
      failed: 0,
      paused: false,
      applyingFolderRules: false,
      // 模拟后端通过 IPC 上报恢复阶段，当前生成的类型还没有此阶段。
      phases: phase
        ? [{ phase, queued: 1 - running, running, done: 0, failed: 0 }]
        : [],
    };
  });

  const { rerender } = render(
    <StatusBar scans={[]} jobs={await commands.jobsSummary()} />,
  );
  expect(screen.queryByText("正在恢复索引")).toBeNull();
  expect(screen.getByRole("status").textContent).toBe("后台任务 1 项");

  running = 1;
  rerender(<StatusBar scans={[]} jobs={await commands.jobsSummary()} />);
  expect(screen.getByRole("status").textContent).toBe("正在恢复索引");

  phase = "";
  rerender(<StatusBar scans={[]} jobs={await commands.jobsSummary()} />);
  expect(screen.queryByText("正在恢复索引")).toBeNull();
  expect(screen.getByRole("status").textContent).toBe("后台任务 1 项");
});
