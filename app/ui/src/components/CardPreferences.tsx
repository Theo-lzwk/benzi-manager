import {
  createContext,
  useContext,
  useSyncExternalStore,
  useMemo,
  type ReactNode,
} from "react";
import { useUiPref, readUiPref, subscribe } from "../state/uiPrefs";

function usePreferences() {
  const [fit] = useUiPref("coverFit");
  const [titleOnly] = useUiPref("display.titleOnly");
  const [gloss] = useUiPref("display.katakanaGloss");
  return useMemo(
    () => ({
      coverFit: fit,
      "display.titleOnly": titleOnly,
      "display.katakanaGloss": gloss,
    }),
    [fit, titleOnly, gloss],
  );
}
const Preferences = createContext<ReturnType<typeof usePreferences> | null>(
  null,
);
export function CardPreferences({ children }: { children: ReactNode }) {
  const value = usePreferences();
  return <Preferences.Provider value={value}>{children}</Preferences.Provider>;
}
const inert = () => () => {};
// 独立挂载的详情、弹窗仍可直接订阅。列表共享上层的三项偏好。
export function useCardPreference<
  K extends keyof ReturnType<typeof usePreferences>,
>(name: K) {
  const value = useContext(Preferences);
  return useSyncExternalStore(value ? inert : subscribe, () =>
    value ? value[name] : readUiPref(name),
  );
}
