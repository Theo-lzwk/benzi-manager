import { useEffect, useMemo, useRef, useState } from "react";
import { commands } from "../ipc";
import { useFeedback } from "../state/feedback";
import type {
  JobId,
  JobPhase,
  JobsSummary,
  RootDto,
  ScanProgress,
  ServicesStatus,
} from "../ipc";

const phaseLabels: Record<
  Exclude<JobPhase, "scan" | "thumbs_gc" | "restore_index" | "ad_check">,
  string
> = {
  cover: "封面",
  fingerprint: "指纹",
  verify: "校验",
  folder_rules: "应用规则",
};

type Activity = { id: string; label: string; total?: number; done?: number };

function ProgressRow({
  activity,
  paused = false,
  idle = false,
}: {
  activity: Activity;
  paused?: boolean;
  idle?: boolean;
}) {
  const { label, total, done } = activity;
  const percent =
    total && total > 0 && done !== undefined
      ? Math.min(100, Math.max(0, Math.round((done / total) * 100)))
      : undefined;
  return (
    <div className="status-item">
      <div className="status-count">
        <span>{label}</span>
        <strong>{percent === undefined ? "进行中" : percent + "%"}</strong>
      </div>
      <div
        className="status-meter"
        aria-hidden="true"
        data-state={
          idle
            ? "idle"
            : percent === undefined
              ? "indeterminate"
              : "determinate"
        }
        data-paused={paused}
      >
        <div
          className="status-meter-fill"
          style={percent === undefined ? undefined : { width: percent + "%" }}
        />
      </div>
    </div>
  );
}

export function StatusBar({
  scans,
  jobs,
  roots,
  services,
}: {
  scans: ScanProgress[];
  jobs?: JobsSummary;
  roots?: RootDto[];
  services?: ServicesStatus;
}) {
  const { report } = useFeedback();
  const phases = jobs?.phases ?? [];
  const otherJobs =
    (jobs?.queued.reduce((count, n) => count + n, 0) ?? 0) +
    (jobs?.running ?? 0) -
    phases.reduce((count, phase) => count + phase.running + phase.queued, 0);
  const scanPhase = phases.find((phase) => phase.phase === "scan");
  const directoryScans = scans.filter((scan) => scan.mode !== "verify");
  const scanning =
    scanPhase ||
    directoryScans.length > 0 ||
    (scans.length === 0 &&
      !phases.some((phase) => phase.phase === "verify") &&
      roots?.some((root) => root.scanning));
  const unknown =
    directoryScans.length === 0 ||
    directoryScans.some(
      (scan) => scan.dirsTotal === null || scan.phase === "listing",
    );
  const progress = directoryScans.reduce(
    (counts, scan) => ({
      total: counts.total + (scan.dirsTotal ?? 0),
      done: counts.done + scan.dirsDone,
      found: counts.found + scan.editionsFound,
    }),
    { total: 0, done: 0, found: 0 },
  );

  // 仅延迟明确的增量探测，只有任务阶段或根目录状态时仍立即显示。
  const probing =
    directoryScans.length > 0 &&
    directoryScans.every((scan) => scan.mode === "incremental") &&
    progress.found === 0 &&
    (unknown || progress.total === 0) &&
    !scanPhase?.failed;
  // 交叠的探测按任务 ID 计时，后到的任务保留自己的静默期。
  const activeProbes = useMemo(
    () =>
      new Set(
        probing
          ? scans
              .filter((scan) => scan.mode === "incremental")
              .map((scan) => scan.jobId)
          : [],
      ),
    [probing, scans],
  );
  const [visibleProbes, setVisibleProbes] = useState<JobId[]>([]);
  const stillVisible = visibleProbes.filter((id) => activeProbes.has(id));
  if (stillVisible.length !== visibleProbes.length)
    setVisibleProbes(stillVisible);

  const probeTimers = useRef(new Map<JobId, ReturnType<typeof setTimeout>>());
  useEffect(() => {
    const timers = probeTimers.current;
    return () => {
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    };
  }, []);
  useEffect(() => {
    const timers = probeTimers.current;
    for (const [id, timer] of timers) {
      if (activeProbes.has(id)) continue;
      clearTimeout(timer);
      timers.delete(id);
    }
    for (const id of activeProbes) {
      if (timers.has(id)) continue;
      timers.set(
        id,
        setTimeout(() => setVisibleProbes((current) => [...current, id]), 2000),
      );
    }
  }, [activeProbes]);
  // 短探测结束后，节流的任务摘要可能仍滞留一轮。只为静默探测保留冷却。
  const silent = probing && stillVisible.length === 0;
  const [cooling, setCooling] = useState(false);
  const lingering = scans.length === 0 && !!scanPhase && !scanPhase.failed;
  if (silent && !cooling) setCooling(true);
  if (!silent && !lingering && cooling) setCooling(false);
  useEffect(() => {
    if (!cooling || !lingering) return;
    const timer = setTimeout(() => setCooling(false), 1500);
    return () => clearTimeout(timer);
  }, [cooling, lingering]);
  const active = scanning && !silent && !(cooling && lingering);

  const activities: Activity[] = [];
  if (services?.state === "starting")
    activities.push({ id: "starting", label: "正在启动…" });
  if (active) {
    const label = unknown
      ? "扫描：已发现 " + progress.found + " 本"
      : "扫描 " + progress.done + " / " + progress.total;
    activities.push({
      id: "scan",
      label: label + (scanPhase?.failed ? " · 失败 " + scanPhase.failed : ""),
      total: unknown ? 0 : progress.total,
      done: unknown ? undefined : progress.done,
    });
  }
  for (const { phase, queued, running, done, failed } of phases) {
    if (phase === "scan" || phase === "ad_check" || !(queued + running))
      continue;
    if (phase === "restore_index" || phase === "thumbs_gc") {
      activities.push({
        id: phase,
        label: phase === "restore_index" ? "正在恢复索引" : "清理缩略图",
      });
      continue;
    }
    const total = done + failed + queued + running;
    activities.push({
      id: phase,
      label:
        phaseLabels[phase] +
        " " +
        done +
        " / " +
        total +
        (failed ? " · 失败 " + failed : ""),
      total,
      done: done + failed,
    });
  }
  if (
    scans.some((scan) => scan.mode === "verify") &&
    !phases.some((p) => p.phase === "verify")
  )
    activities.push({ id: "verify", label: "正在校验" });
  if (
    jobs?.applyingFolderRules &&
    !phases.some((p) => p.phase === "folder_rules")
  )
    activities.push({ id: "folder_rules", label: "正在应用文件夹规则" });
  if (otherJobs > 0)
    activities.push({ id: "other", label: "后台任务 " + otherJobs + " 项" });

  const current = activities[0];
  const failed = services?.state === "failed";

  const state = failed
    ? "failed"
    : jobs?.paused
      ? "paused"
      : current
        ? "busy"
        : jobs
          ? "idle"
          : "unknown";
  const offlineCount = roots?.filter((root) => !root.online).length ?? 0;
  const onlineCount = (roots?.length ?? 0) - offlineCount;
  const missingTotal =
    roots?.reduce((sum, root) => sum + root.missingCount, 0) ?? 0;
  const visible =
    offlineCount > 0 || (state !== "unknown" && (state !== "idle" || !!roots));
  const [expanded, setExpanded] = useState(false);
  const open = visible && expanded;
  const region = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const dialog = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!open) return;
    dialog.current?.focus({ preventScroll: true });
    function outside(event: PointerEvent) {
      // 返回侧键由 AppFrame 的 mousedown 统一处理，避免同时后退一页。
      if (
        event.button !== 3 &&
        event.target instanceof Node &&
        !region.current?.contains(event.target)
      )
        setExpanded(false);
    }
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [open]);
  if (!visible && expanded) setExpanded(false);
  const [heading, description] = {
    failed: ["后台服务启动失败", services?.error?.message ?? "未知错误"],
    paused: ["后台已暂停", "恢复后将继续未完成任务"],
    busy: active
      ? ["正在扫描资料库", "正在检索目录与登记新增作品"]
      : ["后台处理中", "正在执行后台任务队列"],
    idle: ["后台静默空闲", "所有监听与索引已就绪"],
    unknown: ["后台状态未知", "等待后台任务信息"],
  }[state];
  const title = [
    state === "idle" ? "后台空闲" : heading,
    failed && description,
    ...activities.map((a) => a.label),
    roots && "在线根目录 " + onlineCount + " / " + roots.length,
    offlineCount > 0 && "离线 " + offlineCount,
  ]
    .filter(Boolean)
    .join(" · ");
  const paused = state === "paused";
  function setPaused(paused: boolean) {
    void commands.jobsSetPaused({ paused }).catch(report);
  }
  return (
    <div
      className="top-status"
      ref={region}
      role="region"
      aria-label="后台状态"
      data-state={state}
      title={title}
      onKeyDown={(event) => {
        if (open && event.key === "Escape") {
          event.stopPropagation();
          event.preventDefault();
          setExpanded(false);
          trigger.current?.focus();
        }
      }}
    >
      {visible && (
        <button
          type="button"
          ref={trigger}
          className="status-trigger"
          aria-expanded={open}
          aria-haspopup="dialog"
          aria-label={
            "后台状态：" +
            heading +
            (offlineCount ? " · 离线 " + offlineCount : "")
          }
          title={title}
          onClick={() => setExpanded(!open)}
        >
          {failed || paused ? (
            <span role="status" className="status-alert">
              <span className="status-light" />
              {failed ? "后台服务启动失败" : "已暂停"}
            </span>
          ) : state === "busy" ? (
            <>
              <svg
                className="status-dots"
                viewBox="0 0 20 20"
                aria-hidden="true"
              >
                {Array.from({ length: 8 }, (_, i) => (
                  <circle
                    key={i}
                    cx="10"
                    cy="3"
                    r="1.6"
                    fill="currentColor"
                    transform={"rotate(" + i * 45 + " 10 10)"}
                    opacity={(i + 1) / 8}
                  />
                ))}
              </svg>
              <span className="status-phase" role="status">
                <span>{current.label}</span>
                {current.total !== undefined && (
                  <progress
                    aria-label={current.label}
                    max={current.total || 1}
                    value={current.done}
                  />
                )}
              </span>
            </>
          ) : (
            !offlineCount && <span className="idle-dot" aria-hidden="true" />
          )}
          {offlineCount > 0 && (
            <span className="status-roots">
              <span className="status-light" />
              离线 {offlineCount}
            </span>
          )}
        </button>
      )}
      {paused && (
        <button
          type="button"
          aria-label="继续后台任务"
          onClick={() => setPaused(false)}
        >
          继续
        </button>
      )}
      {open && (
        <section
          ref={dialog}
          className="status-popover"
          role="dialog"
          aria-label="后台状态详情"
          tabIndex={-1}
        >
          <header className="status-popover-header">
            <span className="status-beacon" aria-hidden="true" />
            <div>
              <strong>{heading}</strong>
              <small>{description}</small>
              {failed && services?.error?.detail && (
                <small className="status-error-detail">
                  {services.error.detail}
                </small>
              )}
              {failed && services?.error && <code>{services.error.code}</code>}
            </div>
            {jobs && !failed && (
              <button type="button" onClick={() => setPaused(!paused)}>
                {paused ? "恢复" : "暂停"}
              </button>
            )}
          </header>
          <div className="status-popover-metrics">
            <div>
              <small>已添加本数</small>
              <strong>
                {roots
                  ? roots.reduce((sum, root) => sum + root.editionCount, 0) +
                    " 本"
                  : "—"}
              </strong>
              {active && progress.found > 0 ? (
                <small>本次发现 {progress.found} 本</small>
              ) : (
                missingTotal > 0 && <small>缺失 {missingTotal} 本</small>
              )}
            </div>
            <div>
              <small>根目录状态</small>
              <strong>
                {roots ? "在线 " + onlineCount + " / " + roots.length : "—"}
              </strong>
              {offlineCount > 0 ? (
                <small className="status-roots">离线 {offlineCount} 个</small>
              ) : (
                !!roots?.length && <small>全部在线</small>
              )}
            </div>
          </div>
          <div className="status-popover-progress">
            {state === "idle" ? (
              <>
                <ProgressRow
                  idle
                  activity={{
                    id: "idle",
                    label: "任务进度",
                    done: 1,
                    total: 1,
                  }}
                />
                <small>无排队任务</small>
              </>
            ) : paused && !current ? (
              "队列为空"
            ) : (
              activities.map((activity) => (
                <ProgressRow
                  key={activity.id}
                  activity={activity}
                  paused={paused || failed}
                />
              ))
            )}
          </div>
        </section>
      )}
    </div>
  );
}
