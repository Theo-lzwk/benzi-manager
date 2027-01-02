import { useLayoutEffect, useMemo, useSyncExternalStore } from "react";
import {
  commands,
  isIpcError,
  toIpcError,
  type ReadingOperation,
  type ReadingSnapshot,
  type ReadingSubmitArgs,
  type WorkTagDto,
} from "../../ipc";
import {
  boundLibrary,
  documentClosed,
  isFrozen,
  whenActive,
  waitForThaw,
} from "../../ipc/desktop";
import { departing } from "../../state/departure";
import { useFeedback } from "../../state/feedback";
import { trackWrite } from "../../state/pendingWrites";

type Result = {
  snapshot?: ReadingSnapshot;
  pending?: ReadingSubmitArgs;
  retryRequest?: ReadingSubmitArgs;
  error?: string;
  prompt?: { original: string; tags: number[] };
};

function message(action: ReadingOperation) {
  if (action.kind === "automatic") return "已按本库授权添加常用标签";
  if (action.kind === "respond")
    return {
      favorite: "已设为本库常用",
      never: "本库不再提示此标签",
      later: "已推迟提示",
    }[action.answer];
  return {
    add: "已添加到本作",
    addAndFavorite: "已添加到本作并设为本库常用",
    ignore: "本作已忽略，可手动添加恢复",
    block: "已在本库屏蔽，可在 Tag 管理中解除",
    clarify: "",
  }[action.action];
}

// 只记当前文档中未完成的提交和最近失败的请求，不缓存快照或文件证据。
// 真正换库会退役文档。身份对象也用于阻止迟到回执写入其他选择。
type Context = ReturnType<typeof boundLibrary>;
type Waiting = { request: ReadingSubmitArgs; settled: Promise<void> };
const waiting = new Map<number, Waiting>();
const failed = new Map<number, ReadingSubmitArgs | null>();
let selection: Context | undefined;
function clearRequests() {
  waiting.clear();
  failed.clear();
  selection = undefined;
}
documentClosed.addEventListener("abort", clearRequests, { once: true });
function rememberFailure(workId: number, request: ReadingSubmitArgs | null) {
  failed.delete(workId);
  failed.set(workId, request);
  if (failed.size > 16) failed.delete(failed.keys().next().value!);
}

const expiredMessage = "标签或规则已变化，请重新读取后再选择";
function session(
  workId: number,
  context: Context,
  { notify, dismissNotice }: ReturnType<typeof useFeedback>,
) {
  let result: Result = {};
  let generation = 0;
  let visible = false;
  let initial = true;
  let queued = false;
  let dirty = false;
  const listeners = new Set<() => void>();
  function current() {
    return (
      !documentClosed.aborted &&
      selection === context &&
      boundLibrary() === context
    );
  }
  function publish(next: Result) {
    result = next;
    listeners.forEach((listener) => listener());
  }

  async function write(request: ReadingSubmitArgs) {
    if (
      !visible ||
      isFrozen() ||
      boundLibrary() !== context ||
      result.pending ||
      waiting.has(workId) ||
      result.snapshot?.revision !== request.revision
    )
      return;
    const retry = request === result.retryRequest;
    const ticket = ++generation;
    let finish!: () => void;
    const settled = new Promise<void>((resolve) => {
      finish = resolve;
    });
    waiting.set(workId, { request, settled });
    failed.delete(workId);
    publish({
      snapshot: result.snapshot,
      prompt: result.prompt,
      pending: request,
    });
    try {
      const { snapshot, applied, prompts } = await trackWrite(
        commands.readingTagsSubmit(request),
      );
      if (isFrozen() && !(await waitForThaw())) return;
      if (!current()) return;
      // 原号重试复用同一请求对象。即使再次收起面板，也只撤下它自己的迟到失败提示。
      if (retry && snapshot.workId === workId) dismissNotice?.(request);
      if (!visible || ticket !== generation) return;
      if (snapshot.workId !== workId) throw new Error();
      const text =
        applied === "replay"
          ? "操作已处理，未重复写入"
          : applied === "alreadyAdded"
            ? "本作已添加，无需重复操作"
            : message(request.action);
      publish({
        snapshot,
        prompt:
          prompts.length && applied === "committed"
            ? { original: request.operationId, tags: prompts.slice(0, 1) }
            : undefined,
      });
      if (text) notify(text);
    } catch (failure) {
      if (isFrozen() && !(await waitForThaw())) return;
      if (!current()) return;
      const error = toIpcError(failure);
      const expired = ["conflict", "invalid_argument", "not_found"].includes(
        error.code,
      );
      const lost = ["permission_denied", "cancelled"].includes(error.code);
      const retryable =
        !expired && !lost && (error.retryable || !isIpcError(failure));
      rememberFailure(workId, retryable ? request : null);
      if (!visible || ticket !== generation) {
        notify("标签未能保存，请重新打开原作品的标签面板核对", request);
        return;
      }
      publish({
        snapshot: lost ? undefined : result.snapshot,
        prompt: expired || lost ? undefined : result.prompt,
        error: expired ? expiredMessage : error.message,
        retryRequest: retryable ? request : undefined,
      });
    } finally {
      if (waiting.get(workId)?.request === request) waiting.delete(workId);
      finish();
      if (dirty && !result.error && ticket === generation && visible) refresh();
    }
  }

  function submit(action: ReadingOperation) {
    if (!result.snapshot || result.error) return;
    void write({
      workId,
      operationId: crypto.randomUUID(),
      revision: result.snapshot.revision,
      action,
    });
  }

  async function read() {
    queued = false;
    if (!visible) return;
    if (result.pending && result.snapshot) {
      dirty = true;
      return;
    }
    dirty = false;
    const ticket = ++generation;
    const active = waiting.get(workId);
    const allowAuto = initial && !active && !failed.has(workId) && !departing();
    initial = false;
    try {
      // 重开只等待原提交；失败时须用新读的修订核实能否原号重试。
      if (active) {
        publish({ pending: active.request });
        await active.settled;
        if (isFrozen() && !(await waitForThaw())) return;
        if (!visible || ticket !== generation || !current()) return;
      }
      const snapshot = await commands.readingTagsGet({ workId });
      const suspended = isFrozen();
      if (isFrozen() && !(await waitForThaw())) return;
      if (!visible || ticket !== generation || !current()) return;
      if (snapshot.workId !== workId) throw new Error();
      const previous = failed.get(workId);
      if (previous !== undefined) {
        const retryRequest =
          previous &&
          previous.revision === snapshot.revision &&
          snapshot.status !== "disabled"
            ? previous
            : undefined;
        if (!retryRequest) failed.delete(workId);
        publish({
          snapshot,
          error: retryRequest
            ? "上次标签保存未确认，请核对后重试"
            : expiredMessage,
          retryRequest,
        });
        return;
      }
      const same = snapshot.revision === result.snapshot?.revision;
      publish({
        snapshot,
        prompt: same ? result.prompt : undefined,
      });
      if (
        !suspended &&
        !departing() &&
        allowAuto &&
        snapshot.canAutomatic &&
        snapshot.mode !== "manual" &&
        snapshot.status === "ready" &&
        !document.hidden
      )
        submit({ kind: "automatic" });
    } catch (failure) {
      if (isFrozen() && !(await waitForThaw())) return;
      if (!visible || ticket !== generation || !current()) return;
      const error = toIpcError(failure);
      const lost = ["permission_denied", "not_found", "cancelled"].includes(
        error.code,
      );
      if (lost) failed.delete(workId);
      publish({
        snapshot: lost ? undefined : result.snapshot,
        error: error.message,
      });
    }
  }
  function refresh() {
    if (!visible || queued) return;
    if (isFrozen()) initial = false;
    queued = true;
    queueMicrotask(() => whenActive(() => void read()));
  }
  return {
    get: () => result,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    open() {
      if (selection !== context) {
        clearRequests();
        selection = context;
      }
      if (waiting.has(workId) || failed.has(workId)) initial = false;
      visible = true;
      refresh();
      return () => {
        visible = false;
        ++generation;
        result = {};
      };
    },
    refresh,
    reload() {
      if (!visible || result.pending) return;
      if (result.retryRequest || failed.get(workId) === null)
        failed.delete(workId);
      refresh();
    },
    invalidate() {
      if (!visible || result.pending) return;
      // 手动增删和确认旧建议已在另一条命令上完成，不能再投影旧正式区。
      ++generation;
      failed.delete(workId);
      initial = false;
      publish({});
      refresh();
    },
    submit,
    retry() {
      if (result.retryRequest) void write(result.retryRequest);
      else refresh();
    },
  };
}

export function useReadingTags(
  workId: number,
  visible: boolean,
  revision: number,
) {
  const context = boundLibrary();
  const feedback = useFeedback();
  const state = useMemo(
    () => session(workId, context, feedback),
    [workId, context, feedback],
  );
  const result = useSyncExternalStore(state.subscribe, state.get);
  useLayoutEffect(() => {
    if (visible) return state.open();
  }, [visible, state]);
  useLayoutEffect(() => {
    if (visible) state.refresh();
  }, [visible, state, revision]);

  // 正式区按同一快照投影，work_get 补足编辑所需的全库使用数。
  function formal(previous: WorkTagDto[]): WorkTagDto[] {
    const snapshot = result.snapshot;
    if (!snapshot || snapshot.status === "disabled") return previous;
    const byId = new Map(previous.map((item) => [item.tag.id, item]));
    return snapshot.formal.map(({ id, name, namespace, source, confirmed }) => {
      const prior = byId.get(id);
      return {
        tag: { id, name, namespace, workCount: prior?.tag.workCount ?? 1 },
        confirmed,
        confidence: prior?.confidence ?? 1,
        source:
          source === "manual" ||
          source === "folder" ||
          source === "plugin" ||
          source === "filename"
            ? source
            : "rule",
      };
    });
  }
  return {
    ...result,
    formal,
    refresh: state.reload,
    invalidate: state.invalidate,
    submit: state.submit,
    retry: state.retry,
  };
}

export type ReadingTags = ReturnType<typeof useReadingTags>;
