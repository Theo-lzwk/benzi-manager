import type { DesktopBootstrap, LibraryContext, IpcError } from "./bindings";

// 一个 WebView 文档只绑定一次。切换后必须重载，迟到的闭包没有取得新库的途径。
let bootstrap: Readonly<DesktopBootstrap> | undefined;
const lifetime = new AbortController();
export const documentClosed = lifetime.signal;
let frozen: { done: Promise<void>; resume: () => void } | undefined;

function positiveSerial(value: unknown) {
  return (
    typeof value === "string" &&
    /^[1-9][0-9]{0,19}$/u.test(value) &&
    BigInt(value) <= 0xffffffffffffffffn
  );
}

export function validLibraryUid(value: unknown): value is string {
  return typeof value === "string" && /^[a-f0-9]{32}$/u.test(value);
}

export function validLibraryContext(value: unknown): value is LibraryContext {
  if (!value || typeof value !== "object") return false;
  const context = value as Partial<LibraryContext>;
  return (
    validLibraryUid(context.libraryUid) &&
    positiveSerial(context.dataGeneration) &&
    positiveSerial(context.selectionEpoch)
  );
}

export function matchesContext(context: LibraryContext, candidate: unknown) {
  return (
    validLibraryContext(candidate) &&
    candidate.libraryUid === context.libraryUid &&
    candidate.dataGeneration === context.dataGeneration &&
    candidate.selectionEpoch === context.selectionEpoch
  );
}

export function bindDesktop(initial: DesktopBootstrap) {
  if (bootstrap || documentClosed.aborted) throw new Error("此窗口已经初始化");
  if (
    !initial ||
    typeof initial.version !== "string" ||
    !initial.version ||
    typeof initial.legacy !== "boolean" ||
    (initial.context !== null && !validLibraryContext(initial.context)) ||
    (initial.context === null && initial.legacy) ||
    (initial.theme !== null && typeof initial.theme !== "string") ||
    (initial.updateUnavailable !== null &&
      typeof initial.updateUnavailable !== "string") ||
    (initial.fault !== null && typeof initial.fault?.message !== "string")
  )
    throw new Error("无法核实窗口与资料库的身份");
  const context = initial.context;
  bootstrap = Object.freeze({
    ...initial,
    context:
      context &&
      Object.freeze({
        libraryUid: context.libraryUid,
        dataGeneration: context.dataGeneration,
        selectionEpoch: context.selectionEpoch,
      }),
  });
  return bootstrap;
}

function unavailable(): IpcError {
  return {
    code: "cancelled",
    message: "当前窗口尚未就绪或资料库选择已失效",
    detail: null,
    retryable: false,
  };
}

export function desktop() {
  if (!bootstrap || documentClosed.aborted) throw unavailable();
  return bootstrap;
}

export function boundLibrary() {
  const { context, fault } = desktop();
  if (!context || fault) throw unavailable();
  return context;
}

export function activeLibrary() {
  if (frozen) throw unavailable();
  return boundLibrary();
}

export function isFrozen() {
  return !!frozen || documentClosed.aborted;
}

// 只有同一文档解冻才可继续。切换提交则释放等待者，由调用方丢弃旧结果。
export async function waitForThaw() {
  while (frozen) await frozen.done;
  return !documentClosed.aborted;
}

export function whenActive(run: () => void) {
  if (documentClosed.aborted) return;
  if (!frozen) run();
  else void frozen.done.then(() => whenActive(run));
}

export function freezeDesktop() {
  desktop();
  if (frozen) throw unavailable();
  let resume!: () => void;
  const done = new Promise<void>((resolve) => {
    resume = resolve;
  });
  const gate = { done, resume };
  frozen = gate;
  return () => {
    if (frozen !== gate) return;
    frozen = undefined;
    gate.resume();
  };
}

export function retireDesktop() {
  lifetime.abort();
  frozen?.resume();
  frozen = undefined;
}
