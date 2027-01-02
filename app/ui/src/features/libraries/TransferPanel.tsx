import { useEffect, useRef, useState } from "react";
import { displayName } from "./catalog";
import {
  commands,
  type DesktopLibraries,
  type PartitionStatus,
  type PartitionMode,
} from "../../ipc";
import { pickBackup } from "../../ipc/dialog";
import { displayPath } from "../../components/displays";
import { Icon } from "../../components/Icon";
import { useResource } from "../../state/useResource";
import { Preview } from "./transfer/Preview";
import {
  failureMessage,
  previewTransfer,
  restartTransfer,
  type Plan,
} from "./transfer/transaction";
import "./transfer/transfer.css";

const modesInfo = {
  split: { label: "按目录拆分", icon: "folder" },
  restore: { label: "恢复到本库", icon: "history" },
  copy: { label: "另存为新库", icon: "copy" },
} as const;

function RootSelection({
  selected,
  select,
  nameField,
  actions,
  manage,
  refresh,
}: {
  selected: string[];
  select: (items: string[]) => void;
  nameField: React.ReactNode;
  actions: (valid: boolean | null) => React.ReactNode;
  manage?: () => void;
  refresh: () => void;
}) {
  const roots = useResource(commands.rootsList);
  const list = roots.value ?? [];
  const multiple = list.length >= 2;
  const outdated = selected.some(
    (id) => !list.some((r) => String(r.id) === id),
  );
  const blocked =
    outdated ||
    new Set(list.map((r) => r.id)).size !== list.length ||
    list.some((r) => !r.online || r.scanning || !Number.isSafeInteger(r.id));
  const valid =
    !blocked && selected.length > 0 && selected.length < list.length;
  return (
    <>
      {multiple && nameField}
      <div className="transfer-actions transfer-folders">
        <strong>
          {multiple && <span className="transfer-step">2</span>}
          {multiple ? "选择要拆出的根目录" : "已登记的根目录"}
          {roots.value && `（${list.length} 个）`}
        </strong>
        <button
          type="button"
          onClick={refresh}
          disabled={!roots.value && !roots.error}
        >
          <Icon name="refresh" width={16} height={16} />
          刷新目录
        </button>
      </div>
      {roots.error ? (
        <div role="alert">{failureMessage(roots.error)}</div>
      ) : !roots.value ? (
        <div role="status">正在读取目录…</div>
      ) : (
        <>
          {!!list.length && (
            <div className="transfer-directories">
              {list.map((r) => {
                const id = String(r.id);
                const checked = selected.includes(id);
                const folder = (
                  <span>
                    {r.displayName} · {r.editionCount} 个版本
                    {!r.online ? " · 离线" : r.scanning ? " · 正在扫描" : ""}
                    <span className="muted transfer-root">
                      {displayPath(r.path ?? r.lastKnownPath)}
                    </span>
                  </span>
                );
                return multiple ? (
                  <label key={id} className="transfer-card transfer-folder">
                    <input
                      type="checkbox"
                      disabled={
                        blocked ||
                        (!checked && selected.length >= list.length - 1)
                      }
                      checked={checked}
                      onChange={(e) =>
                        select(
                          e.target.checked
                            ? [...selected, id]
                            : selected.filter((item) => item !== id),
                        )
                      }
                    />
                    {folder}
                  </label>
                ) : (
                  <div key={id} className="transfer-card transfer-folder">
                    <Icon name="folder" />
                    {folder}
                  </div>
                );
              })}
            </div>
          )}
          {!multiple ? (
            <div className="transfer-guidance">
              <strong>
                {list.length
                  ? "当前库只有一个根目录，无法拆分。"
                  : "当前库还没有根目录，无法拆分。"}
              </strong>
              <p>
                请先切换到有多个根目录的资料库，或在本库管理根目录。不能拆出根目录内的子文件夹。
              </p>
              {manage && (
                <button type="button" onClick={manage}>
                  <Icon name="folder" />
                  管理根目录
                </button>
              )}
            </div>
          ) : outdated ? (
            <span role="alert">所选目录已变化，请刷新目录后重新选择。</span>
          ) : blocked ? (
            <span>
              暂时无法拆分，请确认所有目录在线、扫描已完成且能核对目录编号，再刷新目录。
            </span>
          ) : (
            <span className="muted" aria-live="polite">
              {valid
                ? `新库接收 ${selected.length} 个根目录，原库保留 ${list.length - selected.length} 个。`
                : "勾选完整的根目录，原库至少保留一个。"}
            </span>
          )}
        </>
      )}
      {actions(multiple ? valid : null)}
    </>
  );
}

type Props = {
  currentName: string | null;
  onBackupSettings?: () => void;
  onManageRoots?: () => void;
  onBusyChange?: (busy: boolean) => void;
  initialPlan?: Plan;
  onCancel?: () => void;
};

export function TransferPanel({
  currentName,
  onBackupSettings,
  onManageRoots,
  onBusyChange,
  initialPlan,
  onCancel,
}: Props) {
  const [plan, setPlan] = useState(initialPlan);
  const [mode, setMode] = useState<PartitionMode>(
    initialPlan?.preview.mode ?? (currentName ? "split" : "copy"),
  );
  const [path, setPath] = useState(initialPlan?.path ?? "");
  const [name, setName] = useState("");
  const [selected, select] = useState<string[]>([]);
  const [rootRevision, refreshRoots] = useState(0);
  const [pending, setPending] = useState("");
  const [error, setError] = useState("");
  const lock = useRef(false);
  const busy = !!pending;
  const modes: PartitionMode[] = currentName
    ? ["split", "restore", "copy"]
    : ["copy"];
  async function run(
    message: string,
    work: () => Promise<boolean | void>,
    submitting = false,
  ) {
    if (lock.current) return;
    lock.current = true;
    onBusyChange?.(true);
    setPending(message);
    setError("");
    let restarting = false;
    try {
      restarting = (await work()) === true;
      if (restarting) setPending("已安排重启。启动后请核对处理结果。");
    } catch (e) {
      setPlan(undefined);
      const message = failureMessage(e);
      setError(
        message +
          (submitting && !message.includes("重新预览")
            ? " 请检查后重新预览。"
            : ""),
      );
    } finally {
      if (!restarting) {
        lock.current = false;
        onBusyChange?.(false);
        setPending("");
      }
    }
  }
  const nameField = (
    <label className="transfer-name">
      <strong>
        <span className="transfer-step">1</span>为新资料库命名
      </strong>
      <input
        aria-label="新资料库名称"
        placeholder="输入新库名"
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
    </label>
  );
  function actions(valid: boolean | null) {
    return (
      <div className="transfer-actions transfer-footer">
        {currentName && valid !== null && (
          <span className="muted">阅读中预览将保存进度并退出阅读器。</span>
        )}
        {onBackupSettings && (
          <button type="button" onClick={onBackupSettings}>
            备份设置
          </button>
        )}
        {onCancel && (
          <button type="button" onClick={onCancel}>
            取消
          </button>
        )}
        {valid !== null && (
          <button
            type="button"
            className="primary"
            disabled={!valid || (mode !== "restore" && !name.trim())}
            onClick={() => {
              void run("正在核验目录和可用空间…", async () => {
                const result = await previewTransfer({
                  mode,
                  roots: mode === "split" ? selected : [],
                  path: mode === "split" ? null : path.trim(),
                  name: mode === "restore" ? null : name.trim(),
                });
                if (!result) return;
                if (result.source.current !== currentName)
                  throw new Error("当前资料库已变化，请重新打开管理页");
                setPlan(result);
              });
            }}
          >
            预览
          </button>
        )}
      </div>
    );
  }
  return (
    <section className="library-transfer" aria-label="拆分与恢复">
      {plan ? (
        <Preview
          plan={plan}
          busy={busy}
          cancel={() => {
            setPlan(undefined);
            if (initialPlan) onCancel?.();
          }}
          confirm={(decisions, claim) =>
            void run(
              "正在保存现场并核验操作…",
              () => restartTransfer(plan, decisions, claim),
              true,
            )
          }
        />
      ) : (
        <fieldset disabled={busy}>
          <div className="transfer-actions">
            {modes.map((action) => (
              <button
                type="button"
                key={action}
                aria-pressed={mode === action}
                onClick={() => {
                  if (mode === action) return;
                  setMode(action);
                  setError("");
                  select([]);
                  setPath("");
                  setName("");
                }}
              >
                <Icon name={modesInfo[action].icon} />
                {modesInfo[action].label}
              </button>
            ))}
          </div>
          <div className="transfer-intro">
            {currentName && <strong>当前资料库 · {currentName}</strong>}
            <p>
              {mode === "copy"
                ? "从备份创建独立新库，不覆盖现有资料库。备份中的目录不能与已登记目录重叠。"
                : mode === "split"
                  ? "将选中根目录的索引拆到新库，作品文件留在原处。原库至少保留一个根目录。"
                  : "先备份当前数据，再用本库备份替换当前索引和偏好。恢复其他库前请先切到目标库。"}
            </p>
            <p className="muted">
              预览不会执行操作，确认并重启后才处理。
              {mode !== "restore" && "新库默认不共享。"}
            </p>
          </div>
          {mode === "split" ? (
            <RootSelection
              key={rootRevision}
              nameField={nameField}
              selected={selected}
              select={select}
              actions={actions}
              manage={onManageRoots}
              refresh={() => {
                select([]);
                setError("");
                refreshRoots((revision) => revision + 1);
              }}
            />
          ) : (
            <>
              {mode === "copy" && nameField}
              <strong>
                {mode === "copy" && <span className="transfer-step">2</span>}
                选择备份文件
              </strong>
              <div className="transfer-actions">
                <input
                  aria-label="备份文件路径"
                  placeholder="粘贴 .bzbak 文件的完整路径"
                  value={path}
                  onChange={(e) => setPath(e.target.value)}
                />
                <button
                  type="button"
                  onClick={() =>
                    void run("正在选择备份…", async () => {
                      const file = await pickBackup();
                      if (file) setPath(file);
                    })
                  }
                >
                  选择文件…
                </button>
              </div>
              <div className="muted">
                可以选择手动导出的备份或之前保留的备份包。内部回滚快照仅用于故障恢复。
              </div>
              {actions(!!path.trim())}
            </>
          )}
          {!initialPlan && <PreviousResult />}
        </fieldset>
      )}
      {busy && <div role="status">{pending}</div>}
      {error && (
        <div role="alert" className="text-danger">
          {error}
        </div>
      )}
    </section>
  );
}

const lastResult = "benzi.transfer.lastResult";
function PreviousResult() {
  const [open, show] = useState(false);
  return (
    <details onToggle={(event) => show(event.currentTarget.open)}>
      <summary>上次拆分或恢复结果</summary>
      {open && <ResultDetail />}
    </details>
  );
}
function resultMessage(result: PartitionStatus, list?: DesktopLibraries) {
  const { phase, sourceUid, newUid, message } = result;
  if (!list || !result.operationId || phase !== "completed") return message;
  const source = list.libraries.find((item) => item.libraryUid === sourceUid);
  const added = list.libraries.find((item) => item.libraryUid === newUid);
  if (source && added && source !== added)
    return (
      "已从「" +
      displayName(source, list) +
      "」拆出「" +
      displayName(added, list) +
      "」。"
    );
  if (source && newUid === null)
    return "已将备份恢复到「" + displayName(source, list) + "」。";
  if (added && sourceUid === null)
    return "已从备份新建「" + displayName(added, list) + "」。";
  return message;
}
async function readPrevious() {
  const result = await commands.partitionStatus();
  if (result?.phase !== "completed") return result;
  const list = await commands.librariesList();
  return { ...result, message: resultMessage(result, list) };
}
function ResultDetail() {
  const { value, error, reload } = useResource(readPrevious);
  if (error)
    return (
      <div>
        {failureMessage(error)}{" "}
        <button type="button" onClick={reload}>
          重试
        </button>
      </div>
    );
  return (
    <div>
      {value === undefined ? "正在核对…" : (value?.message ?? "暂无操作记录")}
    </div>
  );
}
function previousResult() {
  try {
    return localStorage.getItem(lastResult);
  } catch {
    return null;
  }
}
export function TransferStatus({
  onManage,
  list,
}: {
  onManage: () => void;
  list?: DesktopLibraries;
}) {
  const { value, error, reload } = useResource(commands.partitionStatus);
  const [closed, close] = useState(previousResult);
  const key = value ? value.operationId + "." + value.phase : "error";
  useEffect(() => {
    if (value && key !== closed)
      try {
        localStorage.setItem(lastResult, key);
      } catch {
        /* 存储不可用时保留本次提示。 */
      }
  }, [key, closed, value]);
  if ((!value && !error) || key === closed) return null;
  const failed = error || value?.phase === "failed";
  return (
    <aside
      className="library-transfer transfer-result"
      aria-label="资料库操作结果"
    >
      <strong>
        {error
          ? "无法读取上次操作结果"
          : failed
            ? "上次操作未完成"
            : value?.phase === "completed"
              ? "上次资料库操作已完成"
              : "资料库操作待核验"}
      </strong>
      <div role={failed ? "alert" : "status"}>
        {error ? failureMessage(error) : value && resultMessage(value, list)}
      </div>
      <div className="transfer-actions">
        {error && (
          <button type="button" onClick={reload}>
            重试
          </button>
        )}
        <button
          type="button"
          onClick={() => {
            close(key);
            onManage();
          }}
        >
          管理资料库
        </button>
        <button type="button" onClick={() => close(key)}>
          知道了
        </button>
      </div>
    </aside>
  );
}
