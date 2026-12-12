import { useCallback, useLayoutEffect, useRef, type MouseEvent } from "react";
import type { WorkId } from "../ipc";

type WorkClickHandlers = {
  open: (id: WorkId) => void;
  read: (id: WorkId) => void;
  activate: (id: WorkId, event: MouseEvent) => void;
  /** 双击时关掉第一次单击已经打开的详情。 */
  dismiss: () => void;
};

// 与 Windows 默认双击间隔和判定范围一致。
const DOUBLE_CLICK_MS = 500;
const DOUBLE_CLICK_PX = 4;

export function useWorkClicks({
  open,
  read,
  activate,
  dismiss,
}: WorkClickHandlers) {
  const pending = useRef<WorkId>(undefined);
  const detach = useRef<() => void>(undefined);
  const lastRead = useRef<{ id: WorkId; at: number }>(undefined);
  const cancel = useCallback(() => {
    detach.current?.();
    detach.current = undefined;
    pending.current = undefined;
  }, []);
  useLayoutEffect(() => cancel, [cancel]);

  function readNow(id: WorkId) {
    cancel();
    lastRead.current = { id, at: performance.now() };
    dismiss();
    read(id);
  }

  return {
    cancel,
    open(id: WorkId) {
      cancel();
      open(id);
    },
    click(event: MouseEvent, id: WorkId) {
      if (event.detail >= 2 && pending.current === id) {
        readNow(id);
        return;
      }
      cancel();
      activate(id, event);
      if (event.ctrlKey || event.shiftKey || event.detail >= 2) return;
      // 单击立即打开详情；第二次按下若落在刚打开的详情上，仍按双击打开查看器。
      open(id);
      if (event.detail !== 1) return;
      pending.current = id;
      const swallow = (next: globalThis.MouseEvent) => {
        next.preventDefault();
        next.stopPropagation();
      };
      const second = (next: globalThis.MouseEvent) => {
        if (
          next.button !== 0 ||
          pending.current !== id ||
          Math.abs(next.clientX - event.clientX) > DOUBLE_CLICK_PX ||
          Math.abs(next.clientY - event.clientY) > DOUBLE_CLICK_PX
        )
          return;
        swallow(next);
        readNow(id);
        // 吞掉这次按下对应的单击，避免点到详情里的按钮；松开后的单击派发完就移除。
        const stop = () => window.removeEventListener("click", swallow, true);
        window.addEventListener("click", swallow, {
          capture: true,
          once: true,
        });
        window.addEventListener("mouseup", () => setTimeout(stop), {
          capture: true,
          once: true,
        });
        setTimeout(stop, DOUBLE_CLICK_MS);
      };
      window.addEventListener("mousedown", second, true);
      const timer = setTimeout(cancel, DOUBLE_CLICK_MS);
      detach.current = () => {
        window.removeEventListener("mousedown", second, true);
        clearTimeout(timer);
      };
    },
    doubleClick(event: MouseEvent, id: WorkId) {
      const last = lastRead.current;
      if (last?.id === id && performance.now() - last.at < DOUBLE_CLICK_MS)
        return;
      cancel();
      if (!event.ctrlKey && !event.shiftKey) readNow(id);
    },
  };
}

export type WorkClicks = ReturnType<typeof useWorkClicks>;
