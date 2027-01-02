import { useLayoutEffect, useState } from "react";
import type { Api, Identity } from "../api";
import { useMobile, useModalDialog } from "../shared";

export function writable(api: Api, identity?: Identity) {
  return identity?.role === "admin" && api.isCurrent() && api.canWrite();
}

// 只交接值，绝不交接旧请求、组件回调或授权对象。身份由会话层复核。
export type Draft = {
  note?: {
    workId: number;
    editionId?: number;
    value: string;
    attempted: boolean;
  };
  progress?: {
    workId: number;
    editionId: number;
    page: number;
    pageCount: number;
    rev: string;
    clientUpdatedAt: number;
    dirty: boolean;
  };
};

type Guard = {
  snapshot: () => Draft;
  confirm: () => boolean;
  kind: "笔记" | "阅读进度";
  dirty: () => boolean;
  save: () => Promise<boolean>;
  discard: () => void;
};

type Prompt = {
  message: string;
  busy: boolean;
  save?: () => void;
  discard: () => void;
};
type Boundary = {
  guards: Set<Guard>;
  restored?: Draft;
  show?: (prompt?: Prompt) => void;
  cancel?: () => void;
};
const boundaries = new WeakMap<Api, Boundary>();
function boundary(api: Api) {
  let value = boundaries.get(api);
  if (!value) {
    value = { guards: new Set() };
    boundaries.set(api, value);
  }
  return value;
}

export function takeDraft(api: Api): Draft | undefined {
  const state = boundaries.get(api);
  if (!state) return;
  const draft: Draft = { ...state.restored };
  state.restored = undefined;
  for (const guard of state.guards) Object.assign(draft, guard.snapshot());
  return draft.note || draft.progress ? draft : undefined;
}

export function restoreDraft(api: Api, draft: Draft) {
  if (api.canWrite() && api.isCurrent()) boundary(api).restored = { ...draft };
}

export function restoredDraft(api: Api) {
  return boundaries.get(api)?.restored;
}

export function clearDraft(api: Api, key: keyof Draft) {
  const draft = restoredDraft(api);
  if (draft) delete draft[key];
}

// 每个不可变 API 只管理本次选择下仍挂载的编辑器和阅读器。
export function registerLeave(api: Api, guard: Guard) {
  clearDraft(api, guard.kind === "笔记" ? "note" : "progress");
  const { guards } = boundary(api);
  guards.add(guard);
  return () => {
    guards.delete(guard);
  };
}

export function leaving(api: Api) {
  return !!boundaries.get(api)?.cancel;
}

export function cancelLeave(api: Api) {
  const { cancel } = boundary(api);
  cancel?.();
  return !!cancel;
}

export function hasUnsaved(draft?: Draft) {
  return !!(draft?.note || draft?.progress?.dirty);
}

export function guardLeave(api: Api, action: () => void) {
  confirmLeave(api, (ok) => {
    if (ok) action();
  });
}

export function confirmLeave(
  api: Api,
  done: (ok: boolean) => void,
  mode: "editable" | "discardOnly" = "editable",
) {
  const state = boundary(api);
  const discardOnly = mode === "discardOnly";
  const current = () => discardOnly || api.isCurrent();
  if (state.cancel || !current()) return done(false);
  const dirty = () => Array.from(state.guards).filter((g) => g.dirty());
  const restoring = () => hasUnsaved(state.restored);
  if (!discardOnly && !restoring() && !dirty().length) return done(true);
  if (!state.show) return done(false);
  function finish(ok: boolean) {
    if (state.cancel !== cancel) return;
    state.cancel = undefined;
    state.show?.();
    done(ok && current());
  }
  function cancel() {
    finish(false);
  }
  state.cancel = cancel;
  function ask(message: string, busy = false) {
    state.show?.({
      message,
      busy,
      save: discardOnly ? undefined : save,
      discard() {
        if (state.cancel !== cancel || busy) return;
        if (!discardOnly) {
          state.restored = undefined;
          for (const g of dirty()) g.discard();
        }
        finish(true);
      },
    });
  }
  async function save() {
    if (state.cancel !== cancel || !current()) return finish(false);
    if (restoring()) return ask("仍在恢复未保存的更改，请稍后重试或放弃。");
    ask("保存中…", true);
    const saved = await Promise.all(dirty().map((g) => g.save()));
    if (state.cancel !== cancel) return;
    if (!current()) return finish(false);
    if (saved.every(Boolean) && !dirty().length) return finish(true);
    ask("保存失败，请重试或放弃未保存的更改。");
  }
  if (discardOnly)
    ask("资料库暂时不可用。要放弃未保存的更改吗？取消后可重试恢复。");
  else if (restoring()) ask("仍在恢复未保存的更改，请稍后重试或放弃。");
  else if (dirty().some((g) => g.confirm()))
    ask(
      dirty().some((g) => g.kind === "笔记")
        ? "笔记尚未保存，离开前要保存吗？"
        : "阅读进度尚未保存，离开前要重试吗？",
    );
  else void save();
}

export function LeaveDialog() {
  const { api } = useMobile();
  const [prompt, show] = useState<Prompt>();
  const dialog = useModalDialog(!!prompt);
  useLayoutEffect(() => {
    const state = boundary(api);
    state.show = show;
    return () => {
      state.show = undefined;
      state.cancel?.();
      show(undefined);
    };
  }, [api]);
  if (!prompt) return null;
  return (
    <dialog
      ref={dialog}
      className="shade scrim shelfDialog"
      aria-label="离开前保存"
      onCancel={(e) => {
        e.preventDefault();
        cancelLeave(api);
      }}
    >
      <div className="confirm">
        <p role="status">{prompt.message}</p>
        <div className="line">
          <button onClick={() => cancelLeave(api)}>取消</button>
          <button disabled={prompt.busy} onClick={prompt.discard}>
            放弃
          </button>
          {prompt.save && (
            <button disabled={prompt.busy} onClick={prompt.save}>
              保存
            </button>
          )}
        </div>
      </div>
    </dialog>
  );
}
