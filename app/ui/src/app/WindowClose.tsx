import { useRef, useState, type RefObject } from "react";
import { Modal } from "../components/Feedback";
import type { ViewerHandle } from "../features/viewer/Viewer";
import { commands, EVENTS, type CloseAction } from "../ipc";
import { useFeedback } from "../state/feedback";
import { closeActionLabels, readUiPref, writeUiPref } from "../state/uiPrefs";
import { useIpcEvent } from "../state/useIpcEvent";
import { beginExit, departing, saveNotesOnExit } from "../state/departure";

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
    let release: (() => void) | undefined;
    try {
      if (action === "exit") {
        release = beginExit();
        const save = viewer.current?.saveProgress();
        if (!(await saveNotesOnExit())) {
          await commands.appWindowClose({ action: "cancel" });
          return;
        }
        if (save) {
          let timer: ReturnType<typeof setTimeout> | undefined;
          try {
            const saved = await Promise.race([
              save,
              new Promise<void>((resolve) => {
                finishSavingEarly.current = resolve;
                timer = setTimeout(resolve, 1000);
              }),
            ]);
            if (saved === false) {
              await commands.appWindowClose({ action: "cancel" });
              return;
            }
          } finally {
            finishSavingEarly.current = null;
            clearTimeout(timer);
          }
        }
      }
      await commands.appWindowClose({ action });
    } catch (error) {
      report(error);
      if (action === "exit")
        await commands.appWindowClose({ action: "cancel" }).catch(report);
    } finally {
      release?.();
      busy.current = false;
    }
  }

  useIpcEvent(EVENTS.appCloseRequested, () => {
    if (finishSavingEarly.current) {
      finishSavingEarly.current();
      return;
    }
    if (busy.current || open) return;
    if (departing()) {
      void commands.appWindowClose({ action: "cancel" }).catch(report);
      return;
    }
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
