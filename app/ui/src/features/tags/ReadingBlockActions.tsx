import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { ConfirmDialog } from "../../components/Feedback";
import {
  commands,
  isIpcError,
  type ReadingSettings,
  type ReadingCommand,
  type ReadingConfigureArgs,
} from "../../ipc";
import { documentClosed, whenActive } from "../../ipc/desktop";
import { trackRuleWrite, useBlockWrites } from "./BlockWrites";
import { useFeedback } from "../../state/feedback";

// 等同一轮布局和清理完成再读，避免严格模式重挂载或快速离页重复调用。
// 调用方在 run 内核对本次请求是否仍然有效。
export function scheduleRuleRead(run: () => Promise<void>) {
  queueMicrotask(() => whenActive(() => void run()));
}

/** 只在管理页读取本库规则。切换资料库由宿主重建文档。 */
export function useReadingSettings(revision: number) {
  const writes = useBlockWrites();
  const state = useSyncExternalStore(writes.subscribe, writes.get);
  const [loading, setLoading] = useState(true);
  const { report } = useFeedback();
  const [settings, setSettings] = useState<ReadingSettings>();
  const [readError, setReadError] = useState(false);
  const epoch = state.rawRevision + state.readingRevision;
  // 原词保存也会改变阅读修订。已知写入结束后须等到对应的管理快照，
  // 与普通外部刷新区分；后者仍允许用户按原确认提交并由宿主校验。
  const [verified, setVerified] = useState(epoch);
  const stale = verified !== epoch;
  const reading = useRef<symbol | undefined>(undefined);
  // 首读、外部刷新和失败后的核对共用同一个位置。提交本身也返回完整快照，
  // 所以开始提交时要使之前的读取失效，包括错误，不能只比较两次读取。
  const reload = useCallback(() => {
    const request = Symbol();
    const { rawRevision, readingRevision } = writes.get();
    reading.current = request;
    const active = () => reading.current === request && !documentClosed.aborted;
    scheduleRuleRead(async () => {
      if (!active()) return;
      setLoading(true);
      try {
        const next = await commands.readingTagsManagement();
        if (!active()) return;
        reading.current = undefined;
        setSettings(next);
        setVerified(rawRevision + readingRevision);
        setLoading(false);
        setReadError(false);
      } catch (error) {
        if (!active()) return;
        setLoading(false);
        setReadError(true);
        report(error);
      }
    });
  }, [report, writes]);
  useLayoutEffect(() => {
    reload();
    return () => {
      reading.current = undefined;
    };
  }, [revision, reload, state.rawRevision, state.readingRevision]);
  return {
    writes,
    state,
    epoch,
    settings,
    loading,
    readError,
    reload,
    verifying: stale,
    recheck() {
      setVerified(-1);
      reload();
    },
    begin() {
      setVerified(epoch);
      reading.current = undefined;
      setLoading(false);
    },
    update(value: ReadingSettings) {
      setSettings((current) =>
        current?.revision === settings?.revision ? value : current,
      );
      setReadError(false);
      // 提交中又收到外部刷新，未完成或读取失败时，以提交后的重读为准。
      if (reading.current) reload();
    },
  };
}

export type Controls = {
  settings: ReadingSettings;
  busy: boolean;
  prepare: (
    command: ReadingCommand,
    title: string,
    action: string,
    message: React.ReactNode,
  ) => void;
};
type Actions = {
  source: ReturnType<typeof useReadingSettings>;
  changed: () => void;
  draft?: object;
  fallback?: React.ReactNode;
  children: (controls: Controls) => React.ReactNode;
};

/** 两处只展示各自的操作，确认、重试和提交共用同一条链。 */
export function ReadingControls(props: Actions) {
  const { settings, readError, reload } = props.source;
  if (!settings)
    return (
      <>
        {readError ? (
          <button disabled={props.source.loading} onClick={reload}>
            重试读取阅读设置
          </button>
        ) : (
          <p role="status">正在读取本库阅读设置…</p>
        )}
        {props.fallback}
      </>
    );
  return <ReadingAction {...props} settings={settings} />;
}

type Confirmation = {
  title: string;
  action: string;
  message: React.ReactNode;
  request: ReadingConfigureArgs;
  epoch: number;
};

function ReadingAction({
  settings,
  source,
  changed,
  draft,
  fallback,
  children,
}: Actions & { settings: ReadingSettings }) {
  const { readError, reload, begin, update } = source;
  const [pending, setPending] = useState<Confirmation>();
  const busy = !!source.state.reading;
  const savingRules = source.state.saving;
  const [failed, setFailed] = useState(false);
  const submitting = useRef(false);
  useLayoutEffect(
    () => () => {
      submitting.current = false;
    },
    [],
  );
  const { report, reportFrom, notify } = useFeedback();
  // 新快照使旧确认失效，但不能卸载在途命令的收尾和同号重试逻辑。
  const expired =
    pending &&
    (savingRules ||
      pending.request.revision !== settings.revision ||
      pending.epoch !== source.epoch);
  if (expired) setPending(undefined);
  function prepare(
    command: ReadingCommand,
    title: string,
    action: string,
    message: React.ReactNode,
  ) {
    if (busy || savingRules || source.verifying) return;
    setFailed(false);
    setPending({
      title,
      epoch: source.epoch,
      action,
      message,
      request: {
        operationId: crypto.randomUUID(),
        revision: settings.revision,
        command,
      },
    });
  }
  async function commit() {
    if (!pending || expired || submitting.current || busy) return;
    const request = pending.request;
    const finish = source.writes.startReading(
      request,
      pending.epoch,
      request.command.kind === "configure" ? draft : undefined,
    );
    if (!finish) return;
    submitting.current = true;
    begin();
    let result: ReadingSettings;
    try {
      result = await trackRuleWrite(commands.readingTagsConfigure(request));
    } catch (error) {
      if (!finish(false, !submitting.current, error)) return;
      if (reportFrom) reportFrom(error, request);
      else report(error);
      if (submitting.current) {
        submitting.current = false;
        // 结果可能已生效也不代表允许重发。结构化错误遵守宿主重试许可。
        if (isIpcError(error) && !error.retryable) setPending(undefined);
        else setFailed(true);
        source.recheck();
      }
      return;
    }
    if (!finish(true, !submitting.current)) return;
    if (submitting.current) {
      submitting.current = false;
      setPending(undefined);
      setFailed(false);
      update(result);
    }
    if (request.command.kind === "unblock") changed();
    notify(
      result.replay
        ? "此操作已处理，已同步本库最新设置。"
        : pending.request.command.kind === "unblock"
          ? "已解除标签屏蔽。"
          : "已更新本库阅读设置。",
      request,
    );
  }

  return (
    <>
      {readError && !busy ? (
        <>
          <button disabled={source.loading} onClick={reload}>
            重试读取阅读设置
          </button>
          {fallback}
        </>
      ) : (
        <>
          {savingRules ? (
            <p role="status">正在保存原词规则，核对后可继续操作。</p>
          ) : (
            source.verifying && <p role="status">正在核对阅读设置…</p>
          )}
          {children({
            settings,
            busy: busy || savingRules || source.verifying,
            prepare,
          })}
        </>
      )}
      {pending && (
        <ConfirmDialog
          key={failed ? "retry" : "confirm"}
          title={pending.title}
          action={failed ? "重试提交" : pending.action}
          actionClass="primary"
          message={
            <>
              {pending.message}
              {failed && (
                <p role="alert" className="reading-retry">
                  结果未确认。可重试同一次操作，或取消后核对。
                </p>
              )}
            </>
          }
          onCancel={() => setPending(undefined)}
          onConfirm={() => void commit()}
          busy={busy}
        />
      )}
    </>
  );
}
