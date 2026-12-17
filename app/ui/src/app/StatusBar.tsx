import { commands } from "../ipc";
import { useFeedback } from "../state/feedback";
import type {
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
  const active =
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

  const activities: { label: string; total?: number; done?: number }[] = [];
  if (services?.state === "starting") activities.push({ label: "正在启动…" });
  if (active) {
    const label = unknown
      ? "扫描：已发现 " + progress.found + " 本"
      : "扫描 " + progress.done + " / " + progress.total;
    activities.push({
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
        label: phase === "restore_index" ? "正在恢复索引" : "清理缩略图",
      });
      continue;
    }
    const total = done + failed + queued + running;
    activities.push({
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
    activities.push({ label: "正在校验" });
  if (
    jobs?.applyingFolderRules &&
    !phases.some((p) => p.phase === "folder_rules")
  )
    activities.push({ label: "正在应用文件夹规则" });
  if (otherJobs > 0)
    activities.push({ label: "后台任务 " + otherJobs + " 项" });

  const current = activities[0];
  const failed = services?.state === "failed";
  const state = jobs?.paused
    ? "paused"
    : failed
      ? "failed"
      : current
        ? "busy"
        : jobs
          ? "idle"
          : "unknown";
  const offlineCount = roots?.filter((root) => !root.online).length ?? 0;
  const title = [
    jobs?.paused && "已暂停",
    failed && "后台服务启动失败：" + (services.error?.message ?? "未知错误"),
    state === "idle" && "后台空闲",
    ...activities.map((activity) => activity.label),
    roots &&
      "在线根目录 " + (roots.length - offlineCount) + " / " + roots.length,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <div
      className="top-status"
      role="region"
      aria-label="后台状态"
      data-state={state}
      title={title}
    >
      {failed && (
        <details className="service-failure">
          <summary>后台服务启动失败</summary>
          <div>
            {services.error?.message ?? "未知错误"}{" "}
            {services.error && <code>{services.error.code}</code>}
          </div>
        </details>
      )}
      {jobs?.paused ? (
        <>
          <span role="status">已暂停</span>
          <button
            type="button"
            aria-label="继续后台任务"
            onClick={() =>
              void commands.jobsSetPaused({ paused: false }).catch(report)
            }
          >
            继续
          </button>
        </>
      ) : state === "busy" ? (
        <>
          <svg className="status-dots" viewBox="0 0 20 20" aria-hidden="true">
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
          <div className="status-phase" role="status">
            <span>{current.label}</span>
            {current.total !== undefined && (
              <progress
                aria-label={current.label}
                max={current.total || 1}
                value={current.done}
              />
            )}
          </div>
        </>
      ) : (
        state === "idle" &&
        roots &&
        !offlineCount && (
          <span className="idle-dot" role="img" aria-label={title} />
        )
      )}
      {offlineCount > 0 && (
        <span className="status-roots">离线 {offlineCount}</span>
      )}
    </div>
  );
}
