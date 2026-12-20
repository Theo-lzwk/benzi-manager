declare global {
  interface Window {
    BenziNative?: BenziNativeBridge;
  }
}

function native<T>(fn: (bridge: BenziNativeBridge) => T) {
  try {
    const bridge = window.BenziNative;
    if (bridge?.apiVersion === 1 && bridge.platform === "android")
      return fn(bridge);
  } catch {
    /* 原生接口未就绪时按浏览器处理 */
  }
}
export const isNativeAndroid = () => native(() => true) ?? false;
export const setImmersive = (value: boolean) =>
  native((b) => b.display.setImmersive(value));
export const setKeepScreenOn = (value: boolean) =>
  native((b) => b.display.setKeepScreenOn(value));
export const setVolumePageTurn = (value: boolean) =>
  native((b) => b.input.setVolumePageTurn(value));
export const openServerManager = () =>
  native((b) => b.server.openServerManager());
export const savePairing = (url: string, name: string) =>
  native((b) => b.server.savePairing(url, name));
export const getMediaCapabilities = () =>
  native((b) => b.media?.capabilities()) ?? {
    version: 0,
    backgroundAudio: false,
    mediaSession: false,
  };
function validFoldState(value: unknown): value is FoldState {
  if (!value || typeof value !== "object") return false;
  const state = value as Partial<FoldState>;
  return (
    (state.posture === "folded" ||
      state.posture === "half_opened" ||
      state.posture === "flat") &&
    (state.hingeOrientation === "vertical" ||
      state.hingeOrientation === "horizontal" ||
      state.hingeOrientation === "none") &&
    typeof state.hingeWidthPx === "number" &&
    Number.isFinite(state.hingeWidthPx) &&
    state.hingeWidthPx >= 0 &&
    typeof state.viewportWidthDp === "number" &&
    Number.isFinite(state.viewportWidthDp) &&
    state.viewportWidthDp > 0 &&
    typeof state.viewportHeightDp === "number" &&
    Number.isFinite(state.viewportHeightDp) &&
    state.viewportHeightDp > 0
  );
}
export function getFoldState(): FoldState {
  const state = native((b) => b.device.getFoldState());
  if (validFoldState(state)) return state;
  const { innerWidth: w, innerHeight: h } = window;
  return {
    posture: w >= 600 || w > h ? "flat" : "folded",
    hingeWidthPx: 0,
    hingeOrientation: "none",
    viewportWidthDp: w,
    viewportHeightDp: h,
  };
}
export function subscribeFoldState(cb: (state: FoldState) => void) {
  const update = (e: Event) => {
    const detail: unknown =
      e.type === "benzi:foldState" ? (e as CustomEvent).detail : undefined;
    cb(validFoldState(detail) ? detail : getFoldState());
  };
  const keys = ["benzi:foldState", "resize", "orientationchange"];
  keys.forEach((k) => window.addEventListener(k, update));
  return () => keys.forEach((k) => window.removeEventListener(k, update));
}
export function subscribeVolumeKey(cb: (direction: "up" | "down") => void) {
  const update = (e: Event) => {
    const d = (e as CustomEvent).detail?.direction;
    if (d === "up" || d === "down") cb(d);
  };
  window.addEventListener("benzi:volumeKey", update);
  return () => window.removeEventListener("benzi:volumeKey", update);
}
export interface BenziNativeBridge {
  readonly apiVersion: 1;
  readonly platform: "android";
  device: {
    getFoldState(): FoldState;
    getAppInfo(): { appVersion: string; versionCode: number; sdkInt: number };
  };
  display: {
    setImmersive(enabled: boolean): void;
    setKeepScreenOn(enabled: boolean): void;
  };
  input: {
    setVolumePageTurn(enabled: boolean): void;
  };
  server: {
    openServerManager(): void;
    scanQr(): void;
    savePairing(baseUrl: string, name: string): void;
  };
  /** 为未来 ASMR 音频接入 Android MediaSession 锁屏/蓝牙/息屏后台播预留 */
  media: {
    capabilities(): {
      version: number; // v0.4.0 为 0；接入 MediaSession 后升至 1
      backgroundAudio: boolean; // v0.4.0 为 false
      mediaSession: boolean; // v0.4.0 为 false
    };
    setMetadata(metaJson: string): void; // v0.4.0 安全空实现
    setPlaybackState(stateJson: string): void; // v0.4.0 安全空实现
  };
}

export interface FoldState {
  posture: "folded" | "half_opened" | "flat";
  hingeWidthPx: number;
  hingeOrientation: "vertical" | "horizontal" | "none";
  viewportWidthDp: number;
  viewportHeightDp: number;
}
