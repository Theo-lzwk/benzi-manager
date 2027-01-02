import { startBackups } from "../app/backupPreferences";
import {
  commands,
  EVENTS,
  onEvent,
  toIpcError,
  type AppInfo,
  type IpcError,
  type ServicesStatus,
} from "../ipc";
import { bindDesktop } from "../ipc/desktop";
import { libraryPrefix, prefKey } from "./preferenceKeys";

// 新的拆分结果或还原内容可能复用旧编号。仅在恢复包应用之前失效旧查询。
export function resetStaleScene(generation: string) {
  const key = libraryPrefix() + "sceneGeneration";
  const old = localStorage.getItem(key);
  if (old === generation) return;
  if (old !== null) {
    localStorage.removeItem(libraryPrefix() + "scene." + old);
    localStorage.removeItem(prefKey("libraryQuery"));
    localStorage.removeItem(prefKey("libraryTagLabels"));
  }
  localStorage.setItem(key, generation);
}

export interface StartupResult {
  info?: AppInfo;
  fault?: IpcError;
  warning?: string | null;
}

async function serviceInfo(): Promise<AppInfo> {
  const info = await commands.appInfo();
  if (info.services.state !== "starting") return info;

  // 订阅后再读一次，覆盖首次读取到监听建立之间完成的启动。
  let finish!: (value: ServicesStatus) => void;
  const ready = new Promise<ServicesStatus>((resolve) => {
    finish = resolve;
  });
  const stop = await onEvent(EVENTS.appServices, (status) => {
    if (status.state !== "starting") finish(status);
  });
  let timer: number | undefined;
  try {
    const latest = await commands.appInfo();
    if (latest.services.state !== "starting") return latest;
    const services = await Promise.race([
      ready,
      new Promise<never>((_, reject) => {
        timer = window.setTimeout(
          () =>
            reject({
              code: "timeout",
              message: "等待资料库启动超时，请重试。",
              detail: null,
              retryable: true,
            } satisfies IpcError),
          30_000,
        );
      }),
    ]);
    return { ...latest, services };
  } finally {
    window.clearTimeout(timer);
    stop();
  }
}

export async function initializeDesktop(): Promise<StartupResult> {
  const initial = bindDesktop(await commands.windowBootstrap());
  if (!initial.context || initial.fault)
    return { fault: initial.fault ?? undefined };
  try {
    const info = await serviceInfo();
    if (info.services.state !== "ready") {
      return { fault: info.services.error ?? toIpcError("未能启动资料库服务") };
    }
    resetStaleScene(initial.context.dataGeneration);
    return { info, warning: await startBackups() };
  } catch (error) {
    return { fault: toIpcError(error) };
  }
}
