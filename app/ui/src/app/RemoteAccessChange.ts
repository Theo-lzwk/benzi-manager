import { useSyncExternalStore } from "react";

// 两个入口共用窗口内的操作计数。即使发起面板卸载，也要等最后一项写入结束才重新核权。
let pending = 0;
let generation = 0;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function accessGeneration() {
  return pending ? null : generation;
}

export function useAccessGeneration() {
  return useSyncExternalStore(subscribe, accessGeneration);
}

export async function changeRemoteAccess<T>(write: () => Promise<T>) {
  if (++pending === 1) listeners.forEach((notify) => notify());
  try {
    return await write();
  } finally {
    // 即使回执失败也不能推定服务端未生效，旧状态、授权和码都不可再用。
    if (--pending === 0) {
      generation++;
      listeners.forEach((notify) => notify());
    }
  }
}
