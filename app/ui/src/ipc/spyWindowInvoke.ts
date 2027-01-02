import type { invoke } from "@tauri-apps/api/core";
import { vi } from "vitest";

// mockIPC 丢弃了第三个参数。在 Tauri JS 实际调用原生桥的边界检查 headers。
export function spyWindowInvoke() {
  if (!("__TAURI_INTERNALS__" in window))
    throw new Error("未安装 Tauri 模拟器");
  const bridge = window.__TAURI_INTERNALS__ as { invoke: typeof invoke };
  return vi.spyOn(bridge, "invoke");
}
