import { useEffect, useRef, useState, type RefObject } from "react";
import { commands } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useReaderWindow } from "./ReaderWindow";
import { useUiPref } from "../../state/uiPrefs";
import { useControls } from "./useControls";
import { departing, departureFailure } from "../../state/departure";
import { trackWrite } from "../../state/pendingWrites";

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
    | "tags"
    | "context"
  >();
  const drawerOpen =
    panel === "detail" || panel === "contextDetail" || panel === "tags";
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
    if (closing.current || fullscreenPending.current || departing()) return;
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
    // 允许立即关闭后重开，但切库不能越过仍在写入的最后一页。
    if (save && !waitForSave)
      trackWrite(
        save.then((ok) => {
          if (!ok)
            throw departureFailure("阅读进度未保存，请重新打开作品后重试");
        }),
      );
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

  const frameless = useReaderWindow(fullscreen, drawerOpen, escape, (offset) =>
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
    drawerOpen,
    frameless,
    fullscreenLabel,
    pinned,
    pinLabel,
    togglePin,
  };
}
