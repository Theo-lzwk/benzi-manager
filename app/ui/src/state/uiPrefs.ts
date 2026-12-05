import { useSyncExternalStore } from "react";

const values = {
  theme: ["dark", "light"],
  coverFit: ["crop", "contain"],
  gridDensity: ["auto", "5", "6", "8"],
} as const;

type PrefName = keyof typeof values;
type PrefValue<K extends PrefName> = (typeof values)[K][number];
const listeners = new Set<() => void>();
const unsaved = new Map<PrefName, string>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function isPrefValue<K extends PrefName>(
  name: K,
  value: string | null,
): value is PrefValue<K> {
  return (values[name] as readonly (string | null)[]).includes(value);
}

export function readUiPref<K extends PrefName>(name: K): PrefValue<K> {
  const fallback = values[name][0];
  try {
    const value = unsaved.get(name) ?? localStorage.getItem("benzi.ui." + name);
    return isPrefValue(name, value) ? value : fallback;
  } catch {
    return fallback;
  }
}

export function writeUiPref<K extends PrefName>(name: K, value: PrefValue<K>) {
  try {
    localStorage.setItem("benzi.ui." + name, value);
    unsaved.delete(name);
  } catch {
    // 存储不可用时，同一页面里的控件仍共享偏好。
    unsaved.set(name, value);
  }
  listeners.forEach((listener) => listener());
}

export function useUiPref<K extends PrefName>(name: K) {
  const value = useSyncExternalStore(subscribe, () => readUiPref(name));
  return [value, (next: PrefValue<K>) => writeUiPref(name, next)] as const;
}
