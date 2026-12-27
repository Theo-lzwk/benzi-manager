import { useCallback, useEffect, useState } from "react";
import {
  commands,
  type LocalImportSelection,
  type WorkId,
  type LocalImportProgress,
} from "../../ipc";
import { useResource } from "../../state/useResource";

export function Checking({
  label,
  checkId,
}: {
  label: string;
  checkId?: string;
}) {
  const [progress, setProgress] = useState<LocalImportProgress>();
  useEffect(() => {
    let active = true;
    let timer: number;
    async function poll() {
      try {
        const next = await commands.localImportProgress();
        if (active && (!checkId || next.checkId === checkId)) setProgress(next);
      } catch {
        // 短暂的进度读取失败不影响后台检查，继续轮询。
      }
      if (active) timer = window.setTimeout(() => void poll(), 500);
    }
    timer = window.setTimeout(() => void poll(), checkId ? 100 : 350);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [checkId]);
  return (
    <span role="status">
      {label}中…
      {progress &&
        (!checkId || progress.checkId === checkId) &&
        progress.total > 0 &&
        ` ${progress.checked} / ${progress.total} 部`}
    </span>
  );
}

export function ImportScope({
  libraryUid,
  selected,
  busy,
  check,
  previous: resumable,
  draft,
  retry,
  resume,
  discard,
}: {
  previous?: LocalImportSelection;
  draft?: LocalImportSelection;
  retry?: boolean;
  resume: () => void;
  discard: () => void;
  libraryUid: string;
  selected: WorkId[];
  busy: boolean;
  check: (selection: LocalImportSelection, description: string) => void;
}) {
  const roots = useResource(commands.rootsList);
  const previous = resumable ?? draft;
  const [mode, setMode] = useState(
    previous?.rootId != null
      ? previous.directory == null
        ? "root"
        : "folder"
      : (previous?.workIds ?? selected).length
        ? "selection"
        : "all",
  );
  const [root, setRoot] = useState(String(previous?.rootId ?? ""));
  const [path, setPath] = useState(previous?.directory ?? "/");
  const [recursive, setRecursive] = useState(
    previous?.directory != null && previous.recursive,
  );
  const directory = mode === "folder";
  const needRoot = mode === "root" || directory;
  const current = roots.value?.find(
    (r) => r.id === Number(root) && r.enabled && r.online,
  );
  const rootId = needRoot && current ? current.id : null;
  const folders = useResource(
    useCallback(
      async () =>
        directory && rootId !== null
          ? {
              rootId,
              paths: await commands.localImportFolders({ libraryUid, rootId }),
            }
          : undefined,
      [directory, libraryUid, rootId],
    ),
  );
  const paths =
    folders.value?.rootId === rootId ? folders.value?.paths : undefined;
  const options = [
    ["all", "整个资料库"],
    ["root", "根目录"],
    ["folder", "子目录"],
    [
      "selection",
      selected.length ? `书架已选 · ${selected.length} 部` : "书架已选",
    ],
  ];
  const ready =
    (!needRoot || !!current) &&
    (!directory || (path !== "/" && (path === "" || paths?.includes(path)))) &&
    (mode !== "selection" || !!selected.length);
  const summary = needRoot
    ? (current?.displayName ?? "") +
      (directory
        ? ` / ${path || "根目录"}（${recursive ? "含子目录" : "仅本层"}）`
        : "")
    : (options.find((o) => o[0] === mode)?.[1] ?? "");
  return (
    <div className="local-import-section">
      <h4>为已有作品补标</h4>
      <div className="tag-settings-filters">
        <select
          aria-label="检查范围"
          disabled={busy}
          value={mode}
          onChange={(e) => {
            discard();
            setMode(e.currentTarget.value);
          }}
        >
          {options.map(([value, label]) => (
            <option
              key={value}
              value={value}
              disabled={value === "selection" && !selected.length}
            >
              {label}
            </option>
          ))}
        </select>
        {needRoot && (
          <select
            aria-label="选择根目录"
            value={root}
            disabled={busy}
            onChange={(e) => {
              discard();
              setRoot(e.currentTarget.value);
              setPath("/");
            }}
          >
            <option value="">请选择根目录</option>
            {roots.value?.map((r) => (
              <option
                key={r.id}
                value={r.id}
                disabled={!r.enabled || !r.online}
              >
                {r.displayName}
                {!r.online ? "（离线）" : !r.enabled ? "（已停用）" : ""}
              </option>
            ))}
          </select>
        )}
        {directory && (
          <>
            <select
              aria-label="选择相对子目录"
              title={path}
              value={path}
              disabled={busy || !current}
              onChange={(e) => {
                discard();
                setPath(e.currentTarget.value);
              }}
            >
              <option disabled value="/">
                请选择目录
              </option>
              <option value="">根目录本身</option>
              {paths?.filter(Boolean).map((p) => (
                <option key={p} value={p}>
                  {p}
                </option>
              ))}
            </select>
            <label>
              <input
                type="checkbox"
                checked={recursive}
                disabled={busy}
                onChange={(e) => {
                  discard();
                  setRecursive(e.currentTarget.checked);
                }}
              />
              包含子目录
            </label>
          </>
        )}
        {needRoot && roots.error && (
          <button onClick={roots.reload}>重试读取根目录</button>
        )}
        {directory && folders.error && (
          <button onClick={folders.reload}>重试读取子目录</button>
        )}
      </div>
      <p className="tag-settings-hint">
        先检查所选范围，再从有元数据的作品中抽取最多 30 部。预览不改动作品。
        {!selected.length && "可在资料库多选作品后点击「自动打 Tag」。"}
      </p>
      <div className="tag-settings-buttons">
        {resumable && (
          <button
            className="primary"
            disabled={!ready || busy}
            onClick={resume}
          >
            继续预览
          </button>
        )}
        <button
          className={resumable ? undefined : "primary"}
          disabled={!ready || busy}
          onClick={() =>
            check(
              {
                libraryUid,
                rootId,
                directory: directory ? path : null,
                recursive: directory ? recursive : true,
                workIds: mode === "selection" ? selected : [],
                excludedRawTags: [],
              },
              summary,
            )
          }
        >
          {resumable ? "重新检查" : retry ? "重试检查" : "检查并预览"}
        </button>
        {resumable && (
          <span className="tag-settings-hint">
            重新检查会重新抽样并清空本次排除。
          </span>
        )}
      </div>
    </div>
  );
}
