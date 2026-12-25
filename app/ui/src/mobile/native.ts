declare global {
  interface Window {
    __BenziHandleBack?: () => boolean;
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
export const appVersion = () => native((b) => b.device.getAppInfo().appVersion);
export function openRelease(url: string) {
  let target: URL;
  try {
    target = new URL(url);
  } catch {
    return false;
  }
  if (
    target.origin !== "https://github.com" ||
    target.username ||
    target.password ||
    !target.pathname.startsWith("/Theo-lzwk/benzi-manager/releases/")
  )
    return false;
  if (isNativeAndroid())
    return (
      native((b) => {
        if (!b.app) return false;
        b.app.openReleaseUrl(target.href);
        return true;
      }) ?? false
    );
  window.open(target.href, "_blank", "noopener,noreferrer");
  return true;
}
export const isNativeAndroid = () => native(() => true) ?? false;
export const setImmersive = (value: boolean) =>
  native((b) => b.display.setImmersive(value));
export const setKeepScreenOn = (value: boolean) =>
  native((b) => b.display.setKeepScreenOn(value));
export const setVolumePageTurn = (value: boolean) =>
  native((b) => b.input.setVolumePageTurn(value));
export const scanQr = () => native((b) => b.server.scanQr());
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
    if (validFoldState(detail)) return cb(detail);
    const state = getFoldState();
    cb({
      ...state,
      viewportWidthDp: window.innerWidth,
      viewportHeightDp: window.innerHeight,
    });
  };
  const keys = ["benzi:foldState", "resize", "orientationchange"];
  keys.forEach((k) => window.addEventListener(k, update));
  const orientation = window.screen.orientation;
  orientation?.addEventListener("change", update);
  return () => {
    orientation?.removeEventListener("change", update);
    keys.forEach((k) => window.removeEventListener(k, update));
  };
}
export function subscribeVolumeKey(cb: (direction: "up" | "down") => void) {
  const update = (e: Event) => {
    const d = (e as CustomEvent).detail?.direction;
    if (d === "up" || d === "down") cb(d);
  };
  window.addEventListener("benzi:volumeKey", update);
  return () => window.removeEventListener("benzi:volumeKey", update);
}
export function subscribeQrResult(cb: (raw: string) => void) {
  const update = (e: Event) => {
    const raw = (e as CustomEvent).detail?.raw;
    if (typeof raw === "string" && raw.trim()) cb(raw.trim());
  };
  window.addEventListener("benzi:qrResult", update);
  return () => window.removeEventListener("benzi:qrResult", update);
}
export interface BenziNativeBridge {
  readonly apiVersion: 1;
  readonly platform: "android";
  app?: { deviceId?(): string; openReleaseUrl(url: string): void };
  device: {
    getFoldState(): FoldState;
    getAppInfo(): {
      appVersion: string;
      versionCode: number;
      sdkInt: number;
      deviceId?: string;
      deviceModel?: string;
    };
  };
  display: {
    setThemeStyle?(isDark: boolean): void;
    setStatusBarStyle?(isDark: boolean): void;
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

export function waitNativeReady(timeoutMs = 250): Promise<void> {
  if (
    window.BenziNative ||
    !("__BenziAndroidBridge" in window) ||
    !(window as { __BenziAndroidBridge?: unknown }).__BenziAndroidBridge
  ) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timer);
      window.removeEventListener("benzi:nativeReady", finish);
      window.removeEventListener("benzi:foldState", finish);
      resolve();
    };
    const timer = window.setTimeout(finish, timeoutMs);
    window.addEventListener("benzi:nativeReady", finish, { once: true });
    window.addEventListener("benzi:foldState", finish, { once: true });
  });
}

let temporaryDeviceId: string | undefined;
export function deviceIdentity() {
  const info = native((b) => b.device.getAppInfo());
  const deviceName =
    (typeof info?.deviceModel === "string" && info.deviceModel.trim()) ||
    (isNativeAndroid() ? "Android" : "移动浏览器");
  const key = "benzi.mobile.deviceId";
  const stable = native((b) => b.app?.deviceId?.()?.trim());
  let deviceId =
    stable ||
    (typeof info?.deviceId === "string" ? info.deviceId.trim() : undefined);
  if (!deviceId) {
    try {
      deviceId = localStorage.getItem(key) || undefined;
    } catch {
      /* 禁用存储 */
    }
    if (!deviceId) {
      // 局域网 HTTP 环境不能依赖 randomUUID。
      if (!temporaryDeviceId) {
        const bytes = crypto.getRandomValues(new Uint8Array(16));
        bytes[6] = (bytes[6] & 15) | 64;
        bytes[8] = (bytes[8] & 63) | 128;
        temporaryDeviceId = Array.from(
          bytes,
          (b, i) =>
            ([4, 6, 8, 10].includes(i) ? "-" : "") +
            b.toString(16).padStart(2, "0"),
        ).join("");
      }
      deviceId = temporaryDeviceId;
      try {
        localStorage.setItem(key, deviceId);
        temporaryDeviceId = undefined;
      } catch {
        /* 本次页面会话中仍保持稳定 */
      }
    }
  }
  return { deviceId, deviceName };
}
export function notifyTheme(dark: boolean) {
  native(({ display }) => display.setThemeStyle?.(dark));
  native(({ display }) => display.setStatusBarStyle?.(dark));
}
