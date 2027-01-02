import { invoke, type InvokeArgs } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { PrefValue } from "../state/uiPrefs";
import {
  COMMAND_SCOPES,
  MANUAL_COMMAND_SCOPES,
  EVENT_SCOPES,
  ERROR_CODES,
  type IpcError,
  type IpcScope,
} from "./bindings";
import {
  activeLibrary,
  boundLibrary,
  desktop,
  documentClosed,
  isFrozen,
  matchesContext,
  waitForThaw,
  whenActive,
} from "./desktop";

export function isIpcError(error: unknown): error is IpcError {
  if (typeof error !== "object" || error === null) return false;

  try {
    return (
      "code" in error &&
      ERROR_CODES.some((code) => code === error.code) &&
      "message" in error &&
      typeof error.message === "string" &&
      "detail" in error &&
      (error.detail === null || typeof error.detail === "string") &&
      "retryable" in error &&
      typeof error.retryable === "boolean"
    );
  } catch {
    return false;
  }
}

function errorDetail(error: unknown): string {
  try {
    return String(error);
  } catch {
    return "无法转换错误详情";
  }
}

export function toIpcError(error: unknown): IpcError {
  if (isIpcError(error)) return error;
  return {
    code: "internal",
    message: "未知错误",
    detail: errorDetail(error),
    retryable: false,
  };
}

function scopeOf(scopes: Record<string, IpcScope>, key: string) {
  if (!Object.hasOwn(scopes, key)) throw new Error("未知的桌面调用");
  return scopes[key];
}

// 这些组件用自己的防抖或单次轮询，不经 useResource。仅推迟尚未发出的读取，
// 不能把写入、授权或后台作业在解冻后自动重试。
const deferredReads = new Set<string>([
  "library_facets",
  "search_assist",
  "tags_list",
  "local_import_status",
  "local_import_progress",
] satisfies (keyof typeof COMMAND_SCOPES)[]);

export async function call<T>(cmd: string, payload?: InvokeArgs): Promise<T> {
  try {
    if (cmd === "window_bootstrap") return await invoke<T>(cmd);
    const scope = scopeOf(
      Object.hasOwn(COMMAND_SCOPES, cmd)
        ? COMMAND_SCOPES
        : MANUAL_COMMAND_SCOPES,
      cmd,
    );
    const initial = desktop();
    if (scope === "library" && isFrozen() && deferredReads.has(cmd))
      await waitForThaw();
    const context = scope === "library" ? activeLibrary() : initial.context;
    try {
      return await invoke<T>(cmd, payload, {
        headers: { "x-benzi-context": JSON.stringify(context) },
      });
    } finally {
      // 只延迟已发出命令的回执（成功或失败），绝不重新调用写命令。
      if ((scope === "library" || cmd === "plugin:dialog|open") && isFrozen())
        await waitForThaw();
      desktop();
    }
  } catch (error) {
    throw toIpcError(error);
  }
}

export async function listenRaw<T>(
  name: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  try {
    const scope = scopeOf(EVENT_SCOPES, name);
    desktop();
    const context = scope === "library" ? boundLibrary() : null;
    let closed = false;
    const stop = await listen<unknown>(name, ({ payload }) => {
      if (closed || documentClosed.aborted) return;
      if (!context) {
        handler(payload as T);
        return;
      }
      if (
        !payload ||
        typeof payload !== "object" ||
        !("context" in payload) ||
        !("payload" in payload) ||
        !matchesContext(context, payload.context)
      )
        return;
      // 先核对身份再排队。旧文档退役或监听已卸载时跳过对应通知。
      whenActive(() => {
        if (!closed) handler(payload.payload as T);
      });
    });
    const onClose = () => {
      // 已卸载的窗口可能无法再向宿主注销监听。闭包自身仍核对文档状态。
      void Promise.resolve()
        .then(unsubscribe)
        .catch(() => {});
    };
    const unsubscribe = () => {
      if (closed) return;
      closed = true;
      documentClosed.removeEventListener("abort", onClose);
      return stop();
    };
    if (documentClosed.aborted) onClose();
    else documentClosed.addEventListener("abort", onClose);
    return unsubscribe;
  } catch (error) {
    throw toIpcError(error);
  }
}

export async function syncCaption(
  dark: boolean,
  surface: PrefValue<"surfaceStyle"> = "gradient",
  sharpCorners = false,
): Promise<boolean> {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window))
    return false;
  try {
    return (
      (await call<boolean>("sync_caption", {
        dark,
        backdrop: surface,
        sharpCorners,
      })) === true
    );
  } catch (error) {
    console.debug("无法同步窗口外观", error);
    return false;
  }
}
