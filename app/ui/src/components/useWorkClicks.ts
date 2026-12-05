import { useCallback, useLayoutEffect, useRef, type MouseEvent } from "react";
import type { WorkId } from "../ipc";

type WorkClickHandlers = {
  open: (id: WorkId) => void;
  read: (id: WorkId) => void;
  activate: (id: WorkId, event: MouseEvent) => void;
};

export function useWorkClicks({ open, read, activate }: WorkClickHandlers) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const cancel = useCallback(() => {
    clearTimeout(timer.current);
  }, []);
  useLayoutEffect(() => cancel, [cancel]);

  return {
    cancel,
    open(id: WorkId) {
      cancel();
      open(id);
    },
    click(event: MouseEvent, id: WorkId) {
      cancel();
      activate(id, event);
      if (event.ctrlKey || event.shiftKey) return;
      // 等待双击判定，避免详情弹窗拦截第二次点击。
      if (event.detail === 1) timer.current = setTimeout(() => open(id), 500);
      else if (event.detail === 0) open(id);
    },
    doubleClick(event: MouseEvent, id: WorkId) {
      cancel();
      if (!event.ctrlKey && !event.shiftKey) read(id);
    },
  };
}

export type WorkClicks = ReturnType<typeof useWorkClicks>;
