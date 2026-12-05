import {
  useEffect,
  useEffectEvent,
  useImperativeHandle,
  useRef,
  useState,
  type KeyboardEvent,
  type Ref,
} from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type EditionId,
  type IpcError,
  type OpenEditionResult,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { PageImage } from "./PageImage";

const directionKey = "benzi.viewer.direction";

function readDirection() {
  try {
    return localStorage.getItem(directionKey) === "rtl";
  } catch {
    return false;
  }
}

export type ViewerHandle = {
  saveProgress: () => Promise<void> | undefined;
};

export function Viewer({
  editionId,
  previousSave,
  onClose,
  ref,
}: {
  editionId: EditionId;
  previousSave?: Promise<void>;
  onClose: (save?: Promise<void>) => void;
  ref?: Ref<ViewerHandle>;
}) {
  const { report } = useFeedback();
  const [edition, setEdition] = useState<OpenEditionResult>();
  const [error, setError] = useState<IpcError>();
  const [page, setPage] = useState(0);
  const [rtl, setRtl] = useState(readDirection);
  const [jump, setJump] = useState<string>();
  const closing = useRef(false);
  const stage = useRef<HTMLDivElement>(null);
  const currentPage = useRef(0);
  const debounce = useRef<ReturnType<typeof setTimeout>>(undefined);
  const progress = useRef<Promise<void>>(undefined);

  useEffect(() => {
    let active = true;
    async function open() {
      try {
        await previousSave;
        if (!active) return;
        const result = await commands.editionOpen({ editionId });
        if (!active) return;
        currentPage.current = result.startPage;
        setPage(result.startPage);
        setEdition(result);
      } catch (failure) {
        if (active) setError(toIpcError(failure));
      }
    }
    void open();
    return () => {
      active = false;
    };
  }, [editionId, previousSave]);

  function saveProgress() {
    const args = { editionId, page: currentPage.current };
    const write = async () => {
      try {
        await commands.progressSet(args);
      } catch (failure) {
        report(failure);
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
    stage.current?.focus({ preventScroll: true });
    const timer = setInterval(() => heartbeat(), 20_000);
    return () => {
      clearInterval(timer);
      clearTimeout(debounce.current);
    };
  }, [edition]);

  function flushProgress() {
    clearTimeout(debounce.current);
    return edition?.pageCount ? saveProgress() : undefined;
  }

  useImperativeHandle(ref, () => ({ saveProgress: flushProgress }));

  function close() {
    if (closing.current) return;
    closing.current = true;
    onClose(flushProgress());
  }

  function go(target: number) {
    if (!edition?.pageCount) return;
    const next = Math.max(0, Math.min(edition.pageCount - 1, target));
    if (next === currentPage.current) return;
    currentPage.current = next;
    setPage(next);
    clearTimeout(debounce.current);
    debounce.current = setTimeout(saveProgress, 500);
  }

  function move(offset: number) {
    go(currentPage.current + offset);
  }

  function keyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    if (
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.target instanceof HTMLInputElement ||
      (event.key === " " && event.target instanceof HTMLButtonElement)
    )
      return;

    switch (event.key) {
      case "ArrowLeft":
        move(rtl ? 1 : -1);
        break;
      case "ArrowRight":
        move(rtl ? -1 : 1);
        break;
      case "PageUp":
        move(-1);
        break;
      case "PageDown":
      case " ":
        move(1);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go((edition?.pageCount ?? 1) - 1);
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  function toggleDirection() {
    const next = !rtl;
    setRtl(next);
    try {
      localStorage.setItem(directionKey, next ? "rtl" : "ltr");
    } catch {
      // 无法写入时仍可在本次阅读中切换。
    }
    stage.current?.focus({ preventScroll: true });
  }

  const pageCount = edition?.pageCount ?? 0;
  return (
    <Modal title="查看器" className="viewer" onClose={close}>
      <div className="viewer-layout" onKeyDown={keyDown}>
        <header className="viewer-toolbar">
          {!!pageCount && (
            <button
              type="button"
              onClick={toggleDirection}
              aria-label="切换阅读方向"
            >
              {rtl ? "右→左（日漫）" : "左→右"}
            </button>
          )}
          <button type="button" className="viewer-close" onClick={close}>
            关闭
          </button>
        </header>
        <div
          className="viewer-stage"
          tabIndex={0}
          ref={stage}
          onWheel={(event) => {
            if (event.deltaY) move(Math.sign(event.deltaY));
          }}
        >
          {error ? (
            <p role="alert">{error.message}</p>
          ) : !edition ? (
            <p role="status">正在打开版本…</p>
          ) : pageCount === 0 ? (
            <p role="status">这个版本没有可显示的页面</p>
          ) : (
            <>
              <PageImage edition={edition} page={page} />
              <button
                type="button"
                className="viewer-zone viewer-left"
                aria-label={rtl ? "下一页" : "上一页"}
                onClick={() => {
                  move(rtl ? 1 : -1);
                  stage.current?.focus({ preventScroll: true });
                }}
              />
              <button
                type="button"
                className="viewer-zone viewer-right"
                aria-label={rtl ? "上一页" : "下一页"}
                onClick={() => {
                  move(rtl ? -1 : 1);
                  stage.current?.focus({ preventScroll: true });
                }}
              />
            </>
          )}
        </div>
        {!!pageCount && (
          <footer className="viewer-progress">
            {jump === undefined ? (
              <button type="button" onClick={() => setJump(String(page + 1))}>
                {page + 1} / {pageCount}
              </button>
            ) : (
              <form
                onSubmit={(event) => {
                  event.preventDefault();
                  const target = Number(jump);
                  if (
                    !Number.isInteger(target) ||
                    target < 1 ||
                    target > pageCount
                  )
                    return;
                  go(target - 1);
                  setJump(undefined);
                  stage.current?.focus({ preventScroll: true });
                }}
              >
                <input
                  autoFocus
                  type="number"
                  aria-label="跳转页码"
                  min={1}
                  max={pageCount}
                  required
                  value={jump}
                  onChange={(event) => setJump(event.currentTarget.value)}
                  onBlur={() => setJump(undefined)}
                />
                <span> / {pageCount}</span>
              </form>
            )}
            <input
              type="range"
              aria-label="阅读进度"
              min={1}
              max={pageCount}
              value={page + 1}
              onChange={(event) => go(event.currentTarget.valueAsNumber - 1)}
            />
          </footer>
        )}
      </div>
    </Modal>
  );
}
