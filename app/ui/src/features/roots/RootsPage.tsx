import { useState } from "react";
import {
  displayDate,
  displayPath,
  unavailableLabels,
} from "../../components/displays";
import {
  ConfirmDialog,
  errorMessage,
  reportFailure,
} from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  pickFolder,
  type IpcError,
  type RootDto,
  type ScanMode,
} from "../../ipc";
import { trackWrite } from "../../state/pendingWrites";
import { useFeedback } from "../../state/feedback";

const scanActions: { mode: ScanMode; label: string }[] = [
  { mode: "incremental", label: "增量检查" },
  { mode: "full", label: "全量扫描" },
  { mode: "verify", label: "校验" },
];

export function PruneMissingButton({
  rootId,
  count,
  reload,
  disabled,
}: {
  rootId: RootDto["id"] | null;
  count: number;
  reload: () => void;
  disabled?: boolean;
}) {
  const [confirmCount, setConfirmCount] = useState<number>();
  const [busy, setBusy] = useState(false);
  const { report, notify } = useFeedback();
  async function prune() {
    setConfirmCount(undefined);
    setBusy(true);
    try {
      const { editionsRemoved } = await trackWrite(
        commands.rootsPruneMissing({ rootId }),
      );
      reload();
      notify(
        editionsRemoved
          ? "已清理 " + editionsRemoved + " 条失效记录，后台正在清理对应缩略图"
          : "没有失效记录",
      );
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <button
        type="button"
        disabled={disabled || busy || !count}
        onClick={() => setConfirmCount(count)}
      >
        {count
          ? (rootId === null ? "清理" : "清理失效") + "（" + count + "）"
          : "没有失效记录"}
      </button>
      {confirmCount !== undefined && (
        <ConfirmDialog
          title="清理失效记录及缩略图"
          message={
            "将从索引中移除 " +
            confirmCount +
            " 条已失效的文件记录并清理其缩略图缓存（不会修改硬盘上的任何文件），确认继续吗？"
          }
          action="确认清理"
          onCancel={() => setConfirmCount(undefined)}
          onConfirm={() => void prune()}
        />
      )}
    </>
  );
}

export function RootsPage({
  roots,
  error,
  scanning,
  reload,
  removed,
}: {
  roots?: RootDto[];
  error?: IpcError;
  scanning: ReadonlySet<RootDto["id"]>;
  reload: () => void;
  removed: () => void;
}) {
  const [path, setPath] = useState("");
  const [addError, setAddError] = useState<string>();
  const [addedName, setAddedName] = useState<string>();
  const [adding, setAdding] = useState(false);
  const [browsing, setBrowsing] = useState(false);
  const [pending, setPending] = useState<RootDto["id"]>();
  const [confirm, setConfirm] = useState<RootDto>();
  const { report, notify } = useFeedback();

  async function browse() {
    if (adding || browsing) return;
    setBrowsing(true);
    try {
      const selected = await pickFolder();
      if (selected !== null) await add(selected);
    } catch (error) {
      report(error);
    } finally {
      setBrowsing(false);
    }
  }

  async function add(candidate: string) {
    if (!candidate.trim() || adding) return;
    setPath(candidate);
    setAddError(undefined);
    setAddedName(undefined);
    setAdding(true);
    try {
      const root = await trackWrite(commands.rootsAdd({ path: candidate }));
      setAddedName(root.displayName);
      setPath("");
      reload();
    } catch (error) {
      reportFailure(error, (message, problem) =>
        setAddError(problem.detail || message),
      );
    } finally {
      setAdding(false);
    }
  }

  async function rescan(rootId: RootDto["id"], mode: ScanMode) {
    setPending(rootId);
    try {
      await trackWrite(commands.rootsRescan({ rootId, mode }));
      reload();
      notify("扫描任务已排队");
    } catch (error) {
      report(error);
    } finally {
      setPending(undefined);
    }
  }

  async function remove(rootId: RootDto["id"]) {
    setConfirm(undefined);
    setPending(rootId);
    try {
      await trackWrite(commands.rootsRemove({ rootId }));
      reload();
      removed();
      notify("根目录记录已删除");
    } catch (error) {
      report(error);
    } finally {
      setPending(undefined);
    }
  }

  return (
    <section className="content-page">
      <div className="page-heading">
        <h2>根目录</h2>
        {roots && (
          <span className="collection-total">{roots.length} 个目录</span>
        )}
      </div>
      <form
        className="root-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (!browsing) void add(path);
        }}
      >
        <label htmlFor="root-path">添加资料库文件夹</label>
        <div className="root-form-controls">
          <input
            id="root-path"
            aria-invalid={addError ? true : undefined}
            aria-describedby={addError ? "root-path-error" : undefined}
            placeholder="粘贴文件夹路径"
            value={path}
            onChange={(event) => setPath(event.target.value)}
            disabled={adding}
          />
          <button
            type="button"
            disabled={adding || browsing}
            onClick={() => void browse()}
          >
            <Icon name="folder" /> 浏览…
          </button>
          <button
            type="submit"
            className="primary"
            disabled={adding || browsing || !path.trim()}
          >
            <Icon name="plus" /> 添加
          </button>
        </div>
        {addError && (
          <p
            id="root-path-error"
            className="root-form-error text-danger"
            role="alert"
          >
            {addError}
          </p>
        )}
      </form>
      {addedName !== undefined && (
        <div className="root-registration">
          <p role="status">
            已添加「{addedName}
            」，正在扫描。进度见底部状态栏：先扫描目录，再生成封面，最后计算版本指纹。扫描期间可以正常浏览已入库的本子。
          </p>
          <button
            type="button"
            className="icon-button"
            aria-label="关闭添加提示"
            onClick={() => setAddedName(undefined)}
          >
            <Icon name="close" />
          </button>
        </div>
      )}
      {roots?.map((root) => {
        const isScanning = root.scanning || scanning.has(root.id);
        const reason = root.offlineReason ?? null;
        const status = root.online
          ? "在线"
          : reason === "root_missing"
            ? "找不到根目录"
            : reason === "volume_offline"
              ? unavailableLabels.volume_offline
              : "离线";
        return (
          <article className="root-card" key={root.id}>
            <div className="root-title">
              <Icon name={root.online ? "folder" : "offline"} />
              <h3>{root.displayName}</h3>
              <span className={root.online ? "status-ok" : "status-offline"}>
                {status}
              </span>
              {isScanning && <span className="scan-label">正在扫描</span>}
            </div>
            <p className="path">
              {displayPath(root.path ?? root.lastKnownPath)}
            </p>
            <dl className="root-metadata">
              <div>
                <dt>本数</dt>
                <dd>{root.editionCount.toLocaleString("zh-CN")}</dd>
              </div>
              <div>
                <dt>失效数</dt>
                <dd>
                  {root.missingCount.toLocaleString("zh-CN")}
                  {root.missingCount > 0 && (
                    <span className="muted">
                      {" "}
                      · {unavailableLabels.missing}
                    </span>
                  )}
                </dd>
              </div>
              <div>
                <dt>上次全量扫描</dt>
                <dd>{displayDate(root.lastFullScanAt)}</dd>
              </div>
              <div>
                <dt>上次检查</dt>
                <dd>{displayDate(root.lastCheckAt)}</dd>
              </div>
              <div>
                <dt>索引副本</dt>
                <dd>
                  {root.indexCopyProtected
                    ? "副本无法读取或未完整恢复，已暂停覆盖"
                    : displayDate(root.indexCopyAt ?? null)}
                </dd>
              </div>
            </dl>
            <div className="root-actions">
              {scanActions.map(({ mode, label }) => (
                <button
                  type="button"
                  key={mode}
                  disabled={isScanning || pending !== undefined}
                  title={isScanning ? "正在扫描" : undefined}
                  onClick={() => void rescan(root.id, mode)}
                >
                  {label}
                </button>
              ))}
              {root.missingCount > 0 && (
                <PruneMissingButton
                  rootId={root.id}
                  count={root.missingCount}
                  reload={reload}
                  disabled={pending !== undefined}
                />
              )}
              <button
                className="icon-action danger"
                aria-label="删除"
                title="删除记录"
                type="button"
                disabled={pending !== undefined}
                onClick={() => setConfirm(root)}
              >
                <Icon name="trash" />
              </button>
            </div>
          </article>
        );
      })}
      {roots?.length === 0 && (
        <button
          type="button"
          className="empty-state root-empty-action"
          disabled={adding || browsing}
          onClick={() => void browse()}
        >
          <Icon name="folder" />
          <span>添加你的第一个资料库文件夹</span>
        </button>
      )}
      {!roots && (
        <p role="status" className="loading">
          {error ? errorMessage(error) : "正在读取根目录…"}
        </p>
      )}
      {confirm && (
        <ConfirmDialog
          title={"删除根目录「" + confirm.displayName + "」"}
          message={
            <>
              只删除本程序里的记录，不会删除硬盘上的文件。
              <br />
              {displayPath(confirm.path ?? confirm.lastKnownPath)}
            </>
          }
          action="删除记录"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => void remove(confirm.id)}
        />
      )}
    </section>
  );
}
