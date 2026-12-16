import { useEffect, useRef, useState, type RefObject } from "react";
import { commands } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useReaderWindow } from "./ReaderWindow";
import { useUiPref } from "../../state/uiPrefs";
import { useControls } from "./useControls";

export function useViewerWindow(
  stage: RefObject<HTMLDivElement | null>,
  flushProgress: () => Promise<boolean> | undefined,
  onClose: (save?: Promise<void>) => void,
  rtl: boolean,
  move: (offset: -1 | 1) => void,
) {
  const { report } = useFeedback();
  const [pinned, setPinned] = useUiPref("reader.pinned");
  const [jump, setJump] = useState<string>();
  const [fullscreen, setFullscreen] = useState(false);
  const [panel, setPanel] = useState<
    | "file"
    | "info"
    | "contextDetail"
    | "contextInfo"
    | "contextList"
    | "list"
    | "bookmarks"
    | "rating"
    | "detail"
    | "context"
  >();
  const contextOpen =
    panel === "context" ||
    panel === "contextInfo" ||
    panel === "contextList" ||
    panel === "contextDetail";
  const controls = useControls(pinned === "true", contextOpen);
  const fullscreenTouched = useRef(false);
  const fullscreenPending = useRef(false);
  const closing = useRef(false);
  const detailHost = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let active = true;
    void commands.windowIsFullscreen().then(
      (value) => {
        if (active && !fullscreenTouched.current) setFullscreen(value);
      },
      (error: unknown) => {
        if (active) report(error);
      },
    );
    return () => {
      active = false;
    };
  }, [report]);

  async function setWindowFullscreen(next: boolean) {
    if (fullscreenPending.current) return false;
    fullscreenPending.current = true;
    fullscreenTouched.current = true;
    try {
      await commands.windowSetFullscreen({ fullscreen: next });
      controls.reset();
      setFullscreen(next);
      return true;
    } catch (failure) {
      report(failure);
      return false;
    } finally {
      fullscreenPending.current = false;
    }
  }

  async function close(afterClose?: () => void, waitForSave = false) {
    if (closing.current || fullscreenPending.current) return;
    closing.current = true;
    if (fullscreen && !(await setWindowFullscreen(false))) {
      closing.current = false;
      return;
    }
    const save = flushProgress();
    if (waitForSave && save && !(await save)) {
      closing.current = false;
      return;
    }
    onClose(save?.then(() => undefined));
    afterClose?.();
  }

  function dismiss() {
    setPanel(undefined);
    setJump(undefined);
    focusStage();
  }
  function toggle(next: NonNullable<typeof panel>) {
    if (panel === next) dismiss();
    else {
      setJump(undefined);
      setPanel(next);
    }
  }
  function escape() {
    // 侧键不会触发原生 Esc，先让抽屉上层的对话框自行处理取消。
    const nested = detailHost.current?.querySelector(
      "dialog[open]:not(.detail-drawer)",
    );
    if (nested) {
      nested.dispatchEvent(new Event("cancel", { cancelable: true }));
      return;
    }
    if (panel) {
      dismiss();
      return;
    }
    if (fullscreenPending.current) return;
    if (fullscreen) void setWindowFullscreen(false);
    else void close();
  }

  function focusStage() {
    stage.current?.focus({ preventScroll: true });
  }

  const frameless = useReaderWindow(fullscreen, escape, (offset) =>
    move(rtl ? (offset === 1 ? -1 : 1) : offset),
  );
  const fullscreenLabel = fullscreen ? "退出全屏" : "全屏";
  const pinLabel = pinned === "true" ? "取消固定" : "固定工具栏";
  const togglePin = () => setPinned(pinned === "true" ? "false" : "true");

  return {
    panel,
    setPanel,
    jump,
    setJump,
    controls,
    contextOpen,
    dismiss,
    toggle,
    escape,
    focusStage,
    closing,
    close,
    fullscreen,
    setWindowFullscreen,
    detailHost,
    frameless,
    fullscreenLabel,
    pinned,
    pinLabel,
    togglePin,
  };
}
