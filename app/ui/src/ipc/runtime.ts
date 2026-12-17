import { invoke, type InvokeArgs } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { PrefValue } from "../state/uiPrefs";
import { ERROR_CODES, type IpcError } from "./bindings";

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

export async function call<T>(cmd: string, payload?: InvokeArgs): Promise<T> {
  try {
    return await invoke<T>(cmd, payload);
  } catch (error) {
    throw toIpcError(error);
  }
}

export async function listenRaw<T>(
  name: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  try {
    return await listen<T>(name, (event) => handler(event.payload));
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
