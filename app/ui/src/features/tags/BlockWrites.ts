import { createContext, useContext, useLayoutEffect, useState } from "react";
import {
  isIpcError,
  type ReadingSettings,
  type LocalMappingSave,
  type ReadingConfigureArgs,
} from "../../ipc";
import { boundLibrary, documentClosed, isFrozen } from "../../ipc/desktop";
import { trackWrite } from "../../state/pendingWrites";
import { invalidatePreview, samePreview } from "./PreviewSession";

// 只登记写命令。离页和当前操作会收到同一个拒绝，按次复制宿主错误，
// 即便两个请求使用了同一对象也不能把其中一个当作重复转报。
export function trackRuleWrite<T>(write: Promise<T>) {
  return trackWrite(
    write.catch((error: unknown) => {
      if (!isIpcError(error)) throw error;
      const { code, message, detail, retryable } = error;
      throw { code, message, detail, retryable };
    }),
  );
}

// 未取得明确的业务拒绝时，写入可能已落地。只对本次操作之前的检查生效。
function uncertain(error: unknown) {
  return (
    !isIpcError(error) ||
    ["io", "internal", "timeout", "network", "parse_failed"].includes(
      error.code,
    )
  );
}

// 跟随当前库的 Workspace，不依附可反复卸载的历史条目。只保留在途写入与
// 读回代次，名单、对照表、草稿仍分别由原来的页面和读取命令维护。
type State = {
  saving: boolean;
  rawRevision: number;
  readingRevision: number;
  reading?: ReadingConfigureArgs;
  draft?: object;
};

function createWrites() {
  const library = boundLibrary();
  let mounted = false;
  let state: State = { saving: false, rawRevision: 0, readingRevision: 0 };
  const listeners = new Set<() => void>();
  const saved = new WeakSet<object>();
  const uncertainDrafts = new WeakMap<object, ReadingConfigureArgs>();
  const failures = new Map<string, object>();
  function publish(next: State) {
    state = next;
    for (const listener of listeners) listener();
  }
  function current() {
    return mounted && !documentClosed.aborted && boundLibrary() === library;
  }
  return {
    mount() {
      mounted = true;
      return () => {
        mounted = false;
      };
    },
    get: () => state,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    startRaw(request: LocalMappingSave, revision: number) {
      if (
        !current() ||
        isFrozen() ||
        request.libraryUid !== library.libraryUid ||
        state.saving ||
        state.rawRevision !== revision
      )
        return;
      // 原词命令没有操作号。只有库、修订、变更和批次完全相同才属于原请求重试。
      const key = JSON.stringify(request);
      const source = failures.get(key) ?? {};
      const matches = samePreview(library.libraryUid);
      publish({ ...state, saving: true });
      return (success: boolean, error?: unknown) => {
        if (!current()) return;
        if ((success || uncertain(error)) && matches()) invalidatePreview();
        if (success) failures.delete(key);
        else {
          failures.delete(key);
          failures.set(key, source);
          // 通知区最多保留四条错误，无需驻留整库的操作记录。
          if (failures.size > 4) failures.delete(failures.keys().next().value!);
        }
        publish({
          ...state,
          saving: false,
          rawRevision: state.rawRevision + 1,
        });
        return source;
      };
    },
    saved(draft: object, settings?: ReadingSettings) {
      if (saved.has(draft)) return true;
      const request = uncertainDrafts.get(draft);
      const command = request?.command;
      return (
        settings &&
        settings.revision !== request?.revision &&
        command?.kind === "configure" &&
        settings.mode === command.mode &&
        settings.authorized.length === command.authorized.length &&
        command.authorized.every((key) => settings.authorized.includes(key))
      );
    },
    startReading(request: ReadingConfigureArgs, epoch: number, draft?: object) {
      // 原词写会连带递增阅读修订。在回执和新快照之间，旧确认也无权提交。
      if (
        !current() ||
        isFrozen() ||
        state.saving ||
        state.reading ||
        state.rawRevision + state.readingRevision !== epoch
      )
        return;
      const matches = samePreview(library.libraryUid);
      publish({ ...state, reading: request, draft });
      return (success: boolean, detached: boolean, error?: unknown) => {
        if (!current() || state.reading !== request) return false;
        if (success && draft) saved.add(draft);
        if (!success && draft && uncertain(error))
          uncertainDrafts.set(draft, request);
        if (
          (success || uncertain(error)) &&
          request.command.kind === "unblock" &&
          matches()
        )
          invalidatePreview();
        // 留在原页时直接用命令回执。已切页则只让当前阅读视图重读。
        publish({
          ...state,
          reading: undefined,
          draft: undefined,
          readingRevision: state.readingRevision + Number(detached),
        });
        return true;
      };
    },
  };
}

export type BlockWrites = ReturnType<typeof createWrites>;
export const BlockContext = createContext<BlockWrites | undefined>(undefined);

export function useBlockWrites(provided?: BlockWrites) {
  const inherited = useContext(BlockContext);
  const parent = provided ?? inherited;
  const [writes] = useState(() => parent ?? createWrites());
  useLayoutEffect(() => {
    if (!parent) return writes.mount();
  }, [parent, writes]);
  return parent ?? writes;
}
