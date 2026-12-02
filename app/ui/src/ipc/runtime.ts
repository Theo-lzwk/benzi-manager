import { invoke, type InvokeArgs } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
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

export async function call<T>(cmd: string, payload?: InvokeArgs): Promise<T> {
  try {
    return await invoke<T>(cmd, payload);
  } catch (error) {
    if (isIpcError(error)) throw error;
    const normalized: IpcError = {
      code: "internal",
      message: "未知错误",
      detail: errorDetail(error),
      retryable: false,
    };
    throw normalized;
  }
}

export function listenRaw<T>(
  name: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  return listen<T>(name, (event) => handler(event.payload));
}
