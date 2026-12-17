import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { commands, type JobPhase, type JobsSummary } from "../ipc";
import { StatusBar } from "./StatusBar";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("广告检查不影响空闲状态、其他进度和恢复按钮", () => {
  const invoke = vi.fn(() => null);
  mockIPC(invoke);
  const jobs: JobsSummary = {
    queued: [0, 0, 0, 3],
    running: 1,
    failed: 0,
    paused: false,
    applyingFolderRules: false,
    phases: [{ phase: "ad_check", queued: 3, running: 1, done: 6, failed: 0 }],
  };
  const { rerender } = render(<StatusBar scans={[]} />);
  const region = screen.getByRole("region", { name: "后台状态" });
  expect(region.dataset.state).toBe("unknown");
  expect(region.querySelector(".idle-dot")).toBeNull();
  rerender(<StatusBar scans={[]} jobs={jobs} />);
  expect(region.dataset.state).toBe("idle");
  expect(region.querySelector(".idle-dot")).toBeNull();
  rerender(<StatusBar scans={[]} jobs={jobs} roots={[]} />);
  expect(region.querySelector(".idle-dot")).toBeTruthy();
  expect(region.textContent).toBe("");
  expect(region.querySelector(".status-dots")).toBeNull();
  expect(screen.queryByRole("progressbar")).toBeNull();
  expect(screen.queryByRole("button")).toBeNull();
  rerender(
    <StatusBar
      scans={[]}
      jobs={{
        ...jobs,
        running: 2,
        phases: [
          ...jobs.phases,
          { phase: "cover", queued: 0, running: 1, done: 2, failed: 0 },
        ],
      }}
    />,
  );
  expect(screen.getAllByRole("progressbar")).toHaveLength(1);
  expect(screen.getByText("封面 2 / 3")).toBeTruthy();
  expect(region.querySelectorAll(".status-dots circle")).toHaveLength(8);
  expect(screen.queryByText(/后台任务|检查广告页/)).toBeNull();
  rerender(<StatusBar scans={[]} jobs={{ ...jobs, paused: true }} />);
  fireEvent.click(screen.getByRole("button", { name: "继续后台任务" }));
  expect(invoke).toHaveBeenCalledWith("jobs_set_paused", {
    args: { paused: false },
  });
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
  const region = screen.getByRole("region", { name: "后台状态" });
  expect(region.dataset.state).toBe("idle");
  expect(region.textContent).toBe("");
  expect(region.querySelector(".status-dots")).toBeNull();
});
