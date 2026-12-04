import type { JobsSummary, RootDto, ScanProgress } from "../ipc";

export function StatusBar({
  scans,
  jobs,
  roots,
}: {
  scans: ScanProgress[];
  jobs?: JobsSummary;
  roots?: RootDto[];
}) {
  const remaining = scans.reduce(
    (total, scan) => total + Math.max(0, (scan.dirsTotal ?? 0) - scan.dirsDone),
    0,
  );
  const unknown = scans.some((scan) => scan.dirsTotal === null);
  const active = scans.length > 0 || roots?.some((root) => root.scanning);
  const background = jobs && jobs.queued[0] + jobs.queued[2] + jobs.queued[3];
  return (
    <footer className="status-bar" aria-label="后台状态">
      <span>
        <i className={active ? "active" : undefined} />
        {active
          ? scans.length && !unknown
            ? "扫描中 " + remaining + " 个目录"
            : "扫描中"
          : "扫描空闲"}
      </span>
      <span>
        {jobs ? "可见封面排队 " + jobs.queued[1] + " 个" : "封面队列 —"}
      </span>
      {jobs && (
        <span>
          后台排队 {background} 项{jobs.paused ? " · 已暂停" : ""}
        </span>
      )}
      {jobs &&
        "applyingFolderRules" in jobs &&
        jobs.applyingFolderRules === true && (
          <span role="status">正在应用文件夹规则</span>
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
