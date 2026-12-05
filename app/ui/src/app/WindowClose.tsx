import { useRef, useState, type RefObject } from "react";
import { Modal } from "../components/Feedback";
import type { ViewerHandle } from "../features/viewer/Viewer";
import { commands, EVENTS, type CloseAction } from "../ipc";
import { useFeedback } from "../state/feedback";
import { closeActionLabels, readUiPref, writeUiPref } from "../state/uiPrefs";
import { useIpcEvent } from "../state/useIpcEvent";

export function WindowClose({
  viewer,
}: {
  viewer: RefObject<ViewerHandle | null>;
}) {
  const [open, setOpen] = useState(false);
  const [remember, setRemember] = useState(false);
  const busy = useRef(false);
  const finishSavingEarly = useRef<(() => void) | null>(null);
  const { report } = useFeedback();

  async function close(action: CloseAction) {
    if (busy.current) return;
    busy.current = true;
    setOpen(false);
    try {
      if (action === "exit") {
        const save = viewer.current?.saveProgress();
        if (save) {
          let timer: ReturnType<typeof setTimeout> | undefined;
          try {
            await Promise.race([
              save.catch(report),
              new Promise<void>((resolve) => {
                finishSavingEarly.current = resolve;
                timer = setTimeout(resolve, 1000);
              }),
            ]);
          } finally {
            finishSavingEarly.current = null;
            clearTimeout(timer);
          }
        }
      }
      await commands.appWindowClose({ action });
    } catch (error) {
      report(error);
    } finally {
      busy.current = false;
    }
  }

  useIpcEvent(EVENTS.appCloseRequested, () => {
    if (finishSavingEarly.current) {
      finishSavingEarly.current();
      return;
    }
    if (busy.current || open) return;
    const action = readUiPref("closeAction");
    if (action === "ask") {
      setRemember(false);
      setOpen(true);
    } else {
      void close(action);
    }
  });

  if (!open) return null;
  function choose(action: CloseAction) {
    if (remember && action !== "cancel") writeUiPref("closeAction", action);
    void close(action);
  }

  return (
    <Modal
      title="关闭窗口时"
      className="confirm-dialog"
      onClose={() => choose("cancel")}
    >
      <h2>关闭窗口时</h2>
      <label className="close-remember">
        <input
          type="checkbox"
          checked={remember}
          onChange={(event) => setRemember(event.target.checked)}
        />
        记住我的选择
      </label>
      <div className="dialog-actions">
        <button type="button" onClick={() => choose("tray")}>
          {closeActionLabels.tray}
        </button>
        <button type="button" onClick={() => choose("exit")}>
          {closeActionLabels.exit}
        </button>
        <button type="button" autoFocus onClick={() => choose("cancel")}>
          取消
        </button>
      </div>
    </Modal>
  );
}
