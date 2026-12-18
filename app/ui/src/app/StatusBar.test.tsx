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
  type JobPhase,
  type JobsSummary,
  type RootDto,
  type ScanProgress,
} from "../ipc";
import { StatusBar } from "./StatusBar";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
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
  expect(screen.getAllByRole("button")).toHaveLength(1);
  fireEvent.click(screen.getByRole("button"));
  expect(screen.getByText("无排队任务")).toBeTruthy();
  expect(region.textContent).not.toMatch(/后台任务|检查广告页/);
  fireEvent.click(screen.getByRole("button", { expanded: true }));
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

const idle: JobsSummary = {
  queued: [0, 0, 0, 0],
  running: 0,
  failed: 0,
  paused: false,
  applyingFolderRules: false,
  phases: [],
};

const probe: ScanProgress = {
  jobId: 1,
  rootId: 1,
  mode: "incremental",
  phase: "listing",
  dirsDone: 0,
  dirsTotal: null,
  editionsFound: 0,
};

test("短暂增量探测保持绿灯，连续更新满两秒才显示扫描动画", () => {
  vi.useFakeTimers();
  const view = (scans: ScanProgress[]) => (
    <StatusBar jobs={idle} roots={[]} scans={scans} />
  );
  const { container, rerender } = render(view([probe]));
  function expectIdle() {
    expect(container.querySelector(".idle-dot")).toBeTruthy();
    expect(container.querySelector(".status-dots")).toBeNull();
    expect(screen.queryByRole("progressbar")).toBeNull();
  }
  expectIdle();
  act(() => vi.advanceTimersByTime(1999));
  expectIdle();
  rerender(view([]));
  act(() => vi.advanceTimersByTime(2000));
  expectIdle();
  rerender(view([probe]));
  act(() => vi.advanceTimersByTime(1000));
  rerender(view([{ ...probe }]));
  act(() => vi.advanceTimersByTime(999));
  expectIdle();
  act(() => vi.advanceTimersByTime(1));
  expect(container.querySelector(".status-dots")).toBeTruthy();
  expect(screen.getByText("扫描：已发现 0 本")).toBeTruthy();
  rerender(view([]));
  expectIdle();
  rerender(view([probe]));
  expectIdle();
});

test("交叠的增量探测各自计时，前一个任务结束后不把计时留给后一个", () => {
  vi.useFakeTimers();
  const view = (scans: ScanProgress[]) => (
    <StatusBar jobs={idle} roots={[]} scans={scans} />
  );
  const nextProbe = { ...probe, jobId: 2, rootId: 2 };
  const { container, rerender, unmount } = render(view([probe]));
  act(() => vi.advanceTimersByTime(1000));
  rerender(view([probe, nextProbe]));
  act(() => vi.advanceTimersByTime(1000));
  expect(container.querySelector(".status-dots")).toBeTruthy();
  rerender(view([nextProbe]));
  expect(container.querySelector(".idle-dot")).toBeTruthy();
  act(() => vi.advanceTimersByTime(999));
  expect(container.querySelector(".idle-dot")).toBeTruthy();
  act(() => vi.advanceTimersByTime(1));
  expect(container.querySelector(".status-dots")).toBeTruthy();
  rerender(view([{ ...nextProbe, jobId: 3 }]));
  expect(container.querySelector(".idle-dot")).toBeTruthy();
  unmount();
  expect(vi.getTimerCount()).toBe(0);
});

test("探测期间其他任务、发现作品、明确进度、失败和全量扫描立即显示", () => {
  vi.useFakeTimers();
  const view = (scans: ScanProgress[], jobs = idle) => (
    <StatusBar jobs={jobs} roots={[]} scans={scans} />
  );
  const { container, rerender } = render(view([probe]));
  const phase = { done: 0, queued: 0, running: 1, failed: 0 };
  rerender(
    view([probe], {
      ...idle,
      running: 1,
      phases: [{ ...phase, phase: "cover" }],
    }),
  );
  expect(screen.getByText("封面 0 / 1")).toBeTruthy();
  expect(screen.queryByText(/扫描/)).toBeNull();
  rerender(view([{ ...probe, editionsFound: 1 }]));
  expect(screen.getByText("扫描：已发现 1 本")).toBeTruthy();
  expect(container.querySelector(".status-dots")).toBeTruthy();
  rerender(view([{ ...probe, phase: "ingesting", dirsTotal: 3 }]));
  expect(screen.getByText("扫描 0 / 3")).toBeTruthy();
  rerender(
    view([probe], {
      ...idle,
      running: 1,
      phases: [{ ...phase, phase: "scan", failed: 1 }],
    }),
  );
  expect(screen.getByText(/失败 1/)).toBeTruthy();
  rerender(view([probe, { ...probe, jobId: 2, mode: "full" }]));
  expect(screen.getByText("扫描：已发现 0 本")).toBeTruthy();
  expect(container.querySelector(".status-dots")).toBeTruthy();
});

function root(id: number, editionCount: number): RootDto {
  return {
    id,
    volumeId: id,
    displayName: "示例",
    path: null,
    lastKnownPath: "示例",
    online: true,
    enabled: true,
    editionCount,
    missingCount: 0,
    lastFullScanAt: null,
    lastCheckAt: null,
    scanning: false,
  };
}
test("空闲摘要覆盖陈旧的根目录扫描标志和已完成的扫描阶段", () => {
  const roots = [{ ...root(1, 0), scanning: true }];
  const view = (jobs?: JobsSummary) => (
    <StatusBar jobs={jobs} roots={roots} scans={[]} />
  );
  const { rerender } = render(view());
  const status = screen.getByRole("region", { name: "后台状态" });
  expect(status.title).toContain("扫描：已发现 0 本");
  const completed = {
    phase: "scan",
    running: 0,
    queued: 0,
    done: 1,
    failed: 0,
  } as const;
  for (const phases of [[], [completed]]) {
    rerender(view({ ...idle, phases }));
    expect(status.dataset.state).toBe("idle");
    expect(status.title).not.toContain("扫描：已发现 0 本");
  }
  rerender(
    view({
      ...idle,
      queued: [1, 0, 0, 0],
      phases: [{ ...completed, queued: 1 }],
    }),
  );
  expect(status.title).toContain("扫描：已发现 0 本");
});

test("绿灯汇总全部根目录，支持再次点击、外部按下和 Escape 关闭", () => {
  render(
    <StatusBar jobs={idle} roots={[root(1, 2000), root(2, 804)]} scans={[]} />,
  );
  const trigger = screen.getByRole("button", {
    name: /后台静默空闲/,
    expanded: false,
  });
  expect(trigger.getAttribute("aria-haspopup")).toBe("dialog");
  fireEvent.click(trigger);
  const panel = screen.getByRole("dialog", { name: "后台状态详情" });
  expect(document.activeElement).toBe(panel);
  for (const label of [
    "后台静默空闲",
    "2804 本",
    "在线 2 / 2",
    "全部在线",
    "100%",
    "无排队任务",
  ])
    expect(within(panel).getByText(label)).toBeTruthy();
  expect(panel.querySelector('.status-meter[data-state="idle"]')).toBeTruthy();
  fireEvent.keyDown(within(panel).getByRole("button"), { key: "Escape" });
  expect(document.activeElement).toBe(trigger);
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(trigger);
  fireEvent.pointerDown(document.body);
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(trigger);
  fireEvent.click(trigger);
  expect(screen.queryByRole("dialog")).toBeNull();
});
test("扫描和多项任务实时切换，暂停后保留进度并支持恢复", () => {
  const invoke = vi.fn(() => null);
  mockIPC(invoke);
  const jobs: JobsSummary = {
    ...idle,
    running: 2,
    phases: [
      { phase: "cover", done: 2, queued: 0, running: 1, failed: 0 },
      { phase: "restore_index", done: 0, queued: 0, running: 1, failed: 0 },
    ],
  };
  const scan: ScanProgress = {
    jobId: 1,
    rootId: 1,
    mode: "full",
    phase: "ingesting",
    dirsDone: 12,
    dirsTotal: 40,
    editionsFound: 8,
  };
  const { rerender } = render(<StatusBar jobs={jobs} scans={[scan]} />);
  fireEvent.click(screen.getByRole("button"));
  const panel = screen.getByRole("dialog");
  const view = within(panel);
  for (const label of [
    "正在扫描资料库",
    "本次发现 8 本",
    "扫描 12 / 40",
    "30%",
    "封面 2 / 3",
    "67%",
    "正在恢复索引",
    "进行中",
  ])
    expect(view.getByText(label)).toBeTruthy();
  expect(view.getAllByText("—")).toHaveLength(2);
  expect(
    panel.querySelector<HTMLElement>(
      '[data-state="determinate"] .status-meter-fill',
    )?.style.width,
  ).toBe("30%");
  expect(panel.querySelectorAll('[data-state="indeterminate"]')).toHaveLength(
    1,
  );
  rerender(<StatusBar jobs={jobs} scans={[{ ...scan, phase: "listing" }]} />);
  expect(view.getAllByText("进行中")).toHaveLength(2);
  rerender(<StatusBar jobs={jobs} scans={[{ ...scan, dirsDone: 41 }]} />);
  expect(view.getByText("100%")).toBeTruthy();
  rerender(<StatusBar jobs={jobs} scans={[]} />);
  expect(view.getByText("后台处理中")).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "暂停" }));
  expect(invoke).toHaveBeenCalledWith("jobs_set_paused", {
    args: { paused: true },
  });
  rerender(<StatusBar jobs={{ ...jobs, paused: true }} scans={[]} />);
  expect(view.getByText("后台已暂停")).toBeTruthy();
  expect(view.getByText("67%")).toBeTruthy();
  expect(panel.querySelectorAll('[data-paused="true"]')).toHaveLength(2);
  fireEvent.click(view.getByRole("button", { name: "恢复" }));
  expect(invoke).toHaveBeenLastCalledWith("jobs_set_paused", {
    args: { paused: false },
  });
  rerender(<StatusBar jobs={{ ...idle, paused: true }} scans={[]} />);
  expect(view.getByText("队列为空")).toBeTruthy();
});
test("离线和启动失败均可查看详情，失败时隐藏控制按钮", () => {
  const { rerender } = render(
    <StatusBar
      roots={[{ ...root(1, 9), online: false, missingCount: 2 }]}
      scans={[]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: /离线 1/ }));
  const view = within(screen.getByRole("dialog"));
  for (const label of ["在线 0 / 1", "离线 1 个", "缺失 2 本"])
    expect(view.getByText(label)).toBeTruthy();
  fireEvent.keyDown(screen.getByRole("button", { expanded: true }), {
    key: "Escape",
  });
  rerender(
    <StatusBar
      scans={[]}
      jobs={idle}
      services={{
        state: "failed",
        error: {
          message: "读取失败",
          code: "io",
          detail: "无法打开索引数据库",
          retryable: true,
        },
      }}
    />,
  );
  const trigger = screen.getByRole("button", { name: /后台服务启动失败/ });
  fireEvent.click(trigger);
  const panel = screen.getByRole("dialog");
  const failure = within(panel);
  expect(document.activeElement).toBe(panel);
  expect(failure.getByText("读取失败")).toBeTruthy();
  expect(failure.getByText("无法打开索引数据库")).toBeTruthy();
  expect(failure.getByText("io")).toBeTruthy();
  expect(failure.queryByRole("button")).toBeNull();
  fireEvent.keyDown(panel, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(trigger);
});

test("短探测尾部静默最多 1500ms，摘要消失、失败或新进度立即解除", () => {
  vi.useFakeTimers();
  const view = (scans: ScanProgress[], failed = 0) => (
    <StatusBar
      scans={scans}
      roots={[]}
      jobs={{
        ...idle,
        running: 1,
        phases: [{ phase: "scan", done: 0, running: 1, queued: 0, failed }],
      }}
    />
  );
  const { rerender, container } = render(view([probe]));
  const finish = () => {
    rerender(view([probe]));
    act(() => vi.advanceTimersByTime(1999));
    rerender(view([]));
    expect(container.querySelector(".idle-dot")).toBeTruthy();
  };
  finish();
  act(() => vi.advanceTimersByTime(1499));
  rerender(view([]));
  expect(screen.queryByText(/扫描/)).toBeNull();
  act(() => vi.advanceTimersByTime(1));
  expect(screen.getByText(/扫描/)).toBeTruthy();
  finish();
  rerender(<StatusBar scans={[]} roots={[]} jobs={idle} />);
  rerender(view([]));
  expect(screen.getByText(/扫描/)).toBeTruthy();
  finish();
  rerender(view([], 1));
  expect(screen.getByText(/失败 1/)).toBeTruthy();
  finish();
  rerender(view([{ ...probe, mode: "full" }]));
  expect(screen.getByText(/扫描/)).toBeTruthy();
  finish();
  rerender(view([{ ...probe, editionsFound: 2 }]));
  expect(screen.getByText(/已发现 2 本/)).toBeTruthy();
});
