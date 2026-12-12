import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { commands, type JobPhase, type JobsSummary } from "../ipc";
import { StatusBar } from "./StatusBar";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("恢复阶段排队或运行时显示正在恢复索引，扫描阶段不显示", async () => {
  let running = 0;
  let phase: JobPhase = "restore_index";
  let active = true;
  mockIPC((command) => {
    if (command !== "jobs_summary") throw new Error(command);
    return {
      queued: [0, active ? 1 - running : 0, 0, 0],
      running,
      failed: 0,
      paused: false,
      applyingFolderRules: false,
      phases: active
        ? [{ phase, queued: 1 - running, running, done: 0, failed: 0 }]
        : [],
    } satisfies JobsSummary;
  });

  const { rerender } = render(
    <StatusBar scans={[]} jobs={await commands.jobsSummary()} />,
  );
  expect(screen.getByRole("status").textContent).toBe("正在恢复索引");

  running = 1;
  rerender(<StatusBar scans={[]} jobs={await commands.jobsSummary()} />);
  expect(screen.getByRole("status").textContent).toBe("正在恢复索引");

  phase = "scan";
  rerender(<StatusBar scans={[]} jobs={await commands.jobsSummary()} />);
  expect(screen.queryByText("正在恢复索引")).toBeNull();
  expect(screen.getByRole("progressbar", { name: /扫描/ })).toBeTruthy();

  running = 0;
  active = false;
  rerender(<StatusBar scans={[]} jobs={await commands.jobsSummary()} />);
  expect(screen.queryByText("正在恢复索引")).toBeNull();
  expect(screen.getByText("后台空闲")).toBeTruthy();
});
