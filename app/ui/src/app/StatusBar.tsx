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
  Exclude<JobPhase, "scan" | "thumbs_gc" | "restore_index">,
  string
> = {
  ad_check: "检查广告页",
  cover: "封面",
  fingerprint: "指纹",
  verify: "校验",
  folder_rules: "应用规则",
};

function PhaseBar({
  label,
  total,
  done,
  failed = 0,
}: {
  label: string;
  total?: number;
  done?: number;
  failed?: number;
}) {
  return (
    <div className="status-phase">
      <span>
        {label}
        {failed > 0 && " · 失败 " + failed}
      </span>
      <progress aria-label={label} max={total || 1} value={done} />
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

  return (
    <footer className="status-bar" aria-label="后台状态">
      {jobs &&
        (jobs.paused ||
          phases.some(
            (p) => p.phase === "ad_check" && p.queued + p.running > 0,
          )) && (
          <button
            type="button"
            onClick={() =>
              void commands
                .jobsSetPaused({ paused: !jobs.paused })
                .catch(report)
            }
          >
            {jobs.paused ? "继续后台任务" : "暂停后台任务"}
          </button>
        )}
      {jobs?.paused ? (
        <span role="status">后台已暂停</span>
      ) : (
        !active &&
        phases.length === 0 &&
        otherJobs <= 0 &&
        jobs && <span>后台空闲</span>
      )}
      {!jobs?.paused && otherJobs > 0 && (
        <span role="status">后台任务 {otherJobs} 项</span>
      )}
      {active && (
        <PhaseBar
          label={
            unknown
              ? "扫描：已发现 " + progress.found + " 本"
              : "扫描 " + progress.done + " / " + progress.total
          }
          total={unknown ? undefined : progress.total}
          done={unknown ? undefined : progress.done}
          failed={scanPhase?.failed}
        />
      )}
      {phases.map(({ phase, queued, running, done, failed }) => {
        if (phase === "scan" || phase === "thumbs_gc") return null;
        if (phase === "restore_index") {
          return queued + running > 0 ? (
            <span key={phase} role="status">
              正在恢复索引
            </span>
          ) : null;
        }
        const total = done + failed + queued + running;
        return (
          <PhaseBar
            key={phase}
            label={phaseLabels[phase] + " " + done + " / " + total}
            total={total}
            done={done + failed}
            failed={failed}
          />
        );
      })}
      {jobs?.applyingFolderRules && (
        <span role="status">正在应用文件夹规则</span>
      )}
      {services?.state === "starting" && (
        <span role="status">正在启动后台服务…</span>
      )}
      {services?.state === "failed" && (
        <details className="service-failure">
          <summary>
            后台服务启动失败：{services.error?.message ?? "未知错误"}
          </summary>
          {services.error && <code>{services.error.code}</code>}
        </details>
      )}
      {roots && (
        <span className="status-roots">
          在线根目录 {roots.filter((root) => root.online).length} /{" "}
          {roots.length}
        </span>
      )}
    </footer>
  );
}
