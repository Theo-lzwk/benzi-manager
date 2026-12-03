import { useState } from "react";
import { displayDate } from "../../components/displays";
import {
  ConfirmDialog,
  EmptyState,
  errorMessage,
} from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  pickFolder,
  type IpcError,
  type RootDto,
  type ScanMode,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";

const scanActions: { mode: ScanMode; label: string }[] = [
  { mode: "incremental", label: "增量检查" },
  { mode: "full", label: "全量重扫" },
  { mode: "verify", label: "校验" },
];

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
  const [adding, setAdding] = useState(false);
  const [browsing, setBrowsing] = useState(false);
  const [pending, setPending] = useState<RootDto["id"]>();
  const [confirm, setConfirm] = useState<RootDto>();
  const { report, notify } = useFeedback();

  async function browse() {
    setBrowsing(true);
    try {
      const selected = await pickFolder();
      if (selected !== null) setPath(selected);
    } catch (error) {
      report(error);
    } finally {
      setBrowsing(false);
    }
  }

  async function add() {
    const value = path.trim();
    if (!value || adding || browsing) return;
    setAdding(true);
    try {
      await commands.rootsAdd({ path: value });
      setPath("");
      reload();
      notify("根目录已添加，等待全量扫描");
    } catch (error) {
      report(error);
    } finally {
      setAdding(false);
    }
  }

  async function rescan(rootId: RootDto["id"], mode: ScanMode) {
    setPending(rootId);
    try {
      await commands.rootsRescan({ rootId, mode });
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
      await commands.rootsRemove({ rootId });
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
          void add();
        }}
      >
        <label htmlFor="root-path">添加资料库文件夹</label>
        <div className="root-form-controls">
          <input
            id="root-path"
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
      </form>
      {roots?.map((root) => (
        <article className="root-card" key={root.id}>
          <div className="root-title">
            <Icon name={root.online ? "folder" : "offline"} />
            <h3>{root.displayName}</h3>
            <span className={root.online ? "status-ok" : "status-offline"}>
              {root.online ? "在线" : "离线"}
            </span>
            {(root.scanning || scanning.has(root.id)) && (
              <span className="scan-label">扫描中</span>
            )}
          </div>
          <p className="path">{root.path ?? root.lastKnownPath}</p>
          <dl className="root-metadata">
            <div>
              <dt>本数</dt>
              <dd>{root.editionCount.toLocaleString("zh-CN")}</dd>
            </div>
            <div>
              <dt>失效数</dt>
              <dd>{root.missingCount.toLocaleString("zh-CN")}</dd>
            </div>
            <div>
              <dt>上次全量扫描</dt>
              <dd>{displayDate(root.lastFullScanAt)}</dd>
            </div>
            <div>
              <dt>上次检查</dt>
              <dd>{displayDate(root.lastCheckAt)}</dd>
            </div>
          </dl>
          <div className="root-actions">
            {scanActions.map(({ mode, label }) => (
              <button
                type="button"
                key={mode}
                disabled={pending !== undefined}
                onClick={() => void rescan(root.id, mode)}
              >
                {label}
              </button>
            ))}
            <button
              type="button"
              className="text-danger"
              disabled={pending !== undefined}
              onClick={() => setConfirm(root)}
            >
              删除
            </button>
          </div>
        </article>
      ))}
      {roots?.length === 0 && <EmptyState title="添加你的第一个资料库文件夹" />}
      {!roots && (
        <p role="status" className="loading">
          {error ? errorMessage(error) : "正在读取根目录…"}
        </p>
      )}
      {confirm && (
        <ConfirmDialog
          title={"删除根目录「" + confirm.displayName + "」"}
          message="只删除本程序里的记录，不会删除硬盘上的文件。"
          action="删除记录"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => void remove(confirm.id)}
        />
      )}
    </section>
  );
}
