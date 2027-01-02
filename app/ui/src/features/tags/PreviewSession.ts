import { useEffect, useSyncExternalStore } from "react";
import {
  commands,
  toIpcError,
  type LocalImportDiscovery,
  type LocalImportSelection,
  type LocalImportStatus,
  type TagNamespace,
} from "../../ipc";

export type PreviewView = {
  query: string;
  filter: string;
  namespace: TagNamespace | null;
  limit: number;
  top: number;
};
export type Preview = {
  // 书架入口和用户实际选定的检查范围可以不同。
  shelf: LocalImportSelection["workIds"];
  selection: LocalImportSelection;
  description: string;
  result: LocalImportDiscovery;
  stamp: string;
  view: PreviewView;
};

type Scope = Pick<Preview, "selection" | "shelf" | "description">;
type Check = Scope & {
  id: string;
  phase: "running" | "cancelling" | "cancelled" | "failed" | "expired";
  message?: string;
};
type Session = {
  check?: Check;
  preview?: Preview;
  origin?: string;
  invalidated?: boolean;
};
// 保留窗口最后一项检查或预览。组件只订阅状态，卸载不会中断检查或丢失结果。
let session: Session = {};
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
function publish(next: Session) {
  session = next;
  for (const listener of listeners) listener();
}
function active(check?: Check) {
  return check?.phase === "running" || check?.phase === "cancelling";
}
// 只失效提交时那一轮检查（包括稍后生成的预览）。新一轮检查由自己的
// checkId 标识，不能被先前写入的迟到回执取消。
export function samePreview(libraryUid: string) {
  const original = session;
  const scope = original.check ?? original.preview;
  const id = original.check?.id ?? original.origin;
  return () => {
    if (scope && scope.selection.libraryUid !== libraryUid) return false;
    return (
      session === original ||
      (!!id && (session.check?.id ?? session.origin) === id)
    );
  };
}

export function invalidatePreview() {
  if (!active(session.check)) {
    publish({});
    return;
  }
  // 先撤销本轮结果，再尝试停止宿主。保留 check 对象身份，让已经发出的
  // 主动取消仍能收尾。即使取消失败并允许重试，也不能恢复旧结果。
  if (session.invalidated) return;
  publish({ ...session, invalidated: true });
  void cancelCheck();
}

export async function cancelCheck() {
  const check = session.check;
  if (check?.phase !== "running") return;
  const cancelling: Check = { ...check, phase: "cancelling" };
  publish({ ...session, check: cancelling });
  // 取消可能先于检查到达宿主。仅对本轮重试，直至检查结束或宿主确认。
  while (session.check === cancelling) {
    try {
      await commands.localImportCancelCheck({
        libraryUid: check.selection.libraryUid,
        checkId: check.id,
      });
      return;
    } catch (error) {
      if (session.check !== cancelling) return;
      if (toIpcError(error).code !== "conflict") {
        publish({
          ...session,
          check: { ...check, message: "取消失败，请重试。" },
        });
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
  }
}

export async function beginCheck(
  scope: Scope,
  load: (id: string, stopped: () => boolean) => Promise<Preview | undefined>,
) {
  if (active(session.check)) return false;
  const check: Check = { ...scope, id: crypto.randomUUID(), phase: "running" };
  publish({ check });
  const stopped = () =>
    session.check?.id !== check.id ||
    session.check.phase !== "running" ||
    !!session.invalidated;
  let message = "范围、规则或批次已变化，请重新检查。";
  try {
    const preview = await load(check.id, stopped);
    if (preview && !stopped()) {
      publish({ preview, origin: check.id });
      return true;
    }
  } catch (error) {
    const failure = toIpcError(error);
    if (failure.code !== "conflict" && failure.code !== "invalid_argument")
      message = "检查失败：" + failure.message;
  }
  if (session.check?.id === check.id)
    publish({
      check: session.invalidated
        ? {
            ...check,
            phase: "expired",
            message: "原检查结果已失效，请重新检查。",
          }
        : stopped()
          ? { ...check, phase: "cancelled", message: "已取消检查。" }
          : { ...check, phase: "failed", message },
    });
  return false;
}
export function previewStamp({
  libraryUid,
  enabled,
  onScan,
  revision,
  rules,
  batches,
  cancellableBatchIds,
}: LocalImportStatus) {
  return JSON.stringify([
    libraryUid,
    enabled,
    onScan,
    revision,
    rules,
    batches,
    cancellableBatchIds,
  ]);
}
export function usePreviewSession(
  status: LocalImportStatus,
  selected: Preview["shelf"],
) {
  const state = useSyncExternalStore(subscribe, () => session);
  const last = state.preview ?? state.check;
  const foreign = last && last.selection.libraryUid !== status.libraryUid;
  const ids = new Set(selected);
  const matches =
    !foreign &&
    last &&
    (!ids.size ||
      (ids.size === last.shelf.length &&
        last.shelf.every((id) => ids.has(id))));
  useEffect(() => {
    if (foreign && state === session) publish({});
  }, [foreign, state]);
  return {
    preview:
      matches && state.preview?.stamp === previewStamp(status)
        ? state.preview
        : undefined,
    check:
      !foreign && (matches || active(state.check)) ? state.check : undefined,
    checking: !foreign && active(state.check),
    invalidated: state.invalidated,
    scope: matches ? last : undefined,
    // 只允许发起重算或提交的那一轮更新预览。离页后的旧回调也可能迟到。
    replacePreview(preview?: Preview) {
      if (session === state && !active(state.check))
        publish({ preview, origin: preview && state.origin });
    },
  };
}
