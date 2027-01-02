import { type RefObject, useEffect, useEffectEvent, useRef } from "react";
import { commands, type EditionId, type OpenEditionResult } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { departing } from "../../state/departure";

export function useReaderProgress(
  editionId: EditionId,
  edition: OpenEditionResult | undefined,
  currentPage: RefObject<number>,
  refreshing: RefObject<boolean>,
) {
  const { report } = useFeedback();
  const debounce = useRef<ReturnType<typeof setTimeout>>(undefined);
  const progress = useRef<Promise<boolean>>(undefined);
  function saveProgress() {
    if (refreshing.current) return;
    const args = { editionId, page: currentPage.current };
    const write = async () => {
      if (refreshing.current) return false;
      try {
        await commands.progressSet(args);
        return true;
      } catch (failure) {
        report(failure);
        return false;
      }
    };
    // 顺序写入，保证较早的进度不会覆盖关闭时保存的页。
    const pending = progress.current ? progress.current.then(write) : write();
    progress.current = pending;
    void pending.then(() => {
      if (progress.current === pending) progress.current = undefined;
    });
    return pending;
  }

  const heartbeat = useEffectEvent(saveProgress);
  useEffect(() => {
    if (!edition || edition.pageCount === 0) return;
    const timer = setInterval(() => {
      // 预览前的最后一次保存已由阅读器接管，退出全屏的异步间隙不能再排队写入。
      if (!departing()) heartbeat();
    }, 20_000);
    return () => {
      clearInterval(timer);
      clearTimeout(debounce.current);
    };
  }, [edition]);

  function flushProgress() {
    clearTimeout(debounce.current);
    if (refreshing.current) return Promise.resolve(false);
    return edition?.pageCount ? saveProgress() : undefined;
  }

  function scheduleProgress() {
    clearTimeout(debounce.current);
    debounce.current = setTimeout(saveProgress, 500);
  }
  async function drainProgress() {
    clearTimeout(debounce.current);
    await progress.current;
  }
  return {
    scheduleProgress,
    flushProgress,
    drainProgress,
  };
}
