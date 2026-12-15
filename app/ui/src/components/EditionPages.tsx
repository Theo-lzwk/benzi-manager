import {
  perfStart,
  elapsedPerf,
  recordPerf,
  isCurrentPerfTimer,
  type PerfTimer,
} from "../state/perfDiag";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { commands, pageUrl, toIpcError, type OpenEditionResult } from "../ipc";
import { acquireThumb, watchPreload, type Thumb } from "./thumbCache";

function Thumbnail({
  src,
  size,
  workId,
  index,
  ad,
  open,
}: {
  src: string;
  size?: number;
  workId?: Thumb["workId"];
  index: number;
  ad?: boolean;
  open?: (page: number) => void;
}) {
  const ref = useRef<HTMLImageElement>(null);
  useLayoutEffect(() => {
    const image = ref.current!;
    image.removeAttribute("data-failed");
    if (!size) {
      image.src = src;
      return () => image.removeAttribute("src");
    }
    let active = true;
    let request: ReturnType<typeof acquireThumb> | undefined;
    const load = () => {
      if (!active || request) return;
      const started = perfStart();
      request = acquireThumb({ src, size, workId });
      void request.result.then(
        (url) => {
          if (!active) return;
          if (isCurrentPerfTimer(started))
            image.onload = () => {
              image.onload = null;
              elapsedPerf("displayMs", started);
            };
          image.src = url;
        },
        () => {
          if (active) image.dataset.failed = "true";
        },
      );
    };
    const observer =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver(
            ([entry]) => {
              if (entry.isIntersecting) {
                observer?.disconnect();
                load();
              }
            },
            { rootMargin: "300px" },
          );
    if (observer) observer.observe(image);
    else load();
    return () => {
      active = false;
      observer?.disconnect();
      image.onload = null;
      request?.release();
      image.removeAttribute("src");
    };
  }, [src, size, workId]);
  if (open)
    return (
      <button
        type="button"
        className="page-thumbnail"
        aria-label={"打开第 " + (index + 1) + " 页" + (ad ? " 广告" : "")}
        onClick={() => open(index)}
      >
        <img
          onError={(event) => (event.currentTarget.dataset.failed = "true")}
          loading="lazy"
          ref={ref}
          alt=""
          draggable={false}
          data-ad={ad}
        />
        <span className="preview-error">无法加载</span>
        <span>
          {index + 1} {ad && <strong>广告</strong>}
        </span>
      </button>
    );
  return (
    <figure>
      <img ref={ref} alt="" draggable={false} />
      <figcaption>{index + 1}</figcaption>
    </figure>
  );
}

interface PagesProps {
  id: number;
  size?: number;
  mode?: "summary" | "detail";
  ads?: ReadonlySet<number>;
  open?: (page: number) => void;
  preview?: (id: number, rev: string) => string;
  sync?: (el: HTMLDivElement) => void;
  preloadSeconds?: number;
  refresh?: number;
}

function PreviewGrid({
  id,
  mode,
  edition,
  ads,
  open,
  preview,
  preloadSeconds = 0,
  refresh,
  enteredAt,
}: PagesProps & { edition: OpenEditionResult; enteredAt: number }) {
  const [expanded, setExpanded] = useState(false);
  const grid = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!expanded || mode !== "detail") return;
    let frame: number | undefined;
    let last: number | undefined;
    let scrolling: PerfTimer | undefined;
    function sample(now: number) {
      frame = undefined;
      if (!isCurrentPerfTimer(scrolling) || now - scrolling.time > 100) {
        last = undefined;
        return;
      }
      if (last !== undefined) recordPerf("scrollFrameMs", now - last);
      last = now;
      frame = requestAnimationFrame(sample);
    }
    // 网格随外层详情容器滚动，捕获其祖先的滚动事件。
    function scroll(event: Event) {
      const started = perfStart();
      if (
        !started ||
        !(event.target instanceof Node) ||
        !event.target.contains(grid.current)
      )
        return;
      if (!isCurrentPerfTimer(scrolling) || started.time - scrolling.time > 100)
        last = undefined;
      scrolling = started;
      if (frame === undefined) frame = requestAnimationFrame(sample);
    }
    document.addEventListener("scroll", scroll, true);
    return () => {
      document.removeEventListener("scroll", scroll, true);
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [expanded, mode]);
  const [columns, setColumns] = useState(3);
  const gap = mode === "summary" ? 6 : 8;
  const minWidth = mode === "summary" ? 86 : 112;
  useLayoutEffect(() => {
    const el = grid.current!;
    const measure = () => {
      if (!el.clientWidth) return;
      setColumns(
        Math.max(1, Math.floor((el.clientWidth + gap) / (minWidth + gap))),
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [gap, minWidth]);

  const { pageCount: count, rev } = edition;
  const source = useCallback(
    (index: number) =>
      preview ? preview(id + index, rev) : pageUrl(id, index, rev),
    [id, rev, preview],
  );
  const thumb = useCallback(
    (index: number) => ({
      workId: edition.workId,
      src: source(index),
      size: minWidth,
    }),
    [edition, source, minWidth],
  );

  useEffect(() => {
    if (mode !== "detail" || !preloadSeconds) return;
    let next = 0;
    let stopped = false;
    const pending = new Set<ReturnType<typeof acquireThumb>>();
    function loadNext() {
      if (stopped || next >= count) return;
      const request = acquireThumb(thumb(next++));
      pending.add(request);
      const done = () => {
        if (pending.delete(request)) {
          request.release();
          loadNext();
        }
      };
      void request.result.then(done, done);
    }
    const elapsed = performance.now() - enteredAt;
    const timer = window.setTimeout(
      () => {
        loadNext();
        loadNext();
      },
      Math.max(0, preloadSeconds * 1000 - elapsed),
    );
    return watchPreload(edition.workId, () => {
      window.clearTimeout(timer);
      stopped = true;
      for (const request of pending) request.release();
      pending.clear();
    });
  }, [mode, preloadSeconds, count, thumb, enteredAt, edition.workId]);

  const limit = expanded ? count : columns * 3;
  const collapsed = count > limit;
  return (
    <div
      ref={grid}
      style={{
        gap,
        gridTemplateColumns: "repeat(" + columns + ", minmax(0, 1fr))",
      }}
      className={"preview-grid " + mode + "-grid"}
    >
      {Array.from({ length: Math.min(limit, count) }, (_, index) => (
        <Thumbnail
          key={refresh + ":" + index}
          index={index}
          ad={ads?.has(index)}
          open={open}
          {...thumb(index)}
        />
      ))}
      {collapsed && (
        <div className="preview-fade">
          <button className="primary" onClick={() => setExpanded(true)}>
            显示全部（共 {count} 页）
          </button>
        </div>
      )}
    </div>
  );
}

export function EditionPages(props: PagesProps) {
  return <PagesContent key={props.id} {...props} />;
}

function PagesContent(props: PagesProps) {
  const { id, mode, size = 96, sync, ads, open, preview, refresh = 0 } = props;
  // 版本切换会重新挂载，等待 edition_preview 的时间也计入停留时间。
  const [enteredAt] = useState(() => performance.now());
  const [edition, setEdition] = useState<OpenEditionResult>();
  const [loadedRefresh, setLoadedRefresh] = useState(refresh);
  const [failure, setFailure] = useState<string>();
  const ref = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(
    typeof IntersectionObserver === "undefined",
  );
  const [layout, setLayout] = useState({ width: 0, height: 0, top: 0 });
  useEffect(() => {
    let active = true;
    commands.editionPreview({ editionId: id }).then(
      (result) => {
        if (!active) return;
        setFailure(undefined);
        setEdition(result);
        // 同一版本更新也可能取消在途图片。取得新 rev 后重建缩略图，保留展开状态。
        setLoadedRefresh(refresh);
      },
      (e) => {
        if (active) setFailure(toIpcError(e).message);
      },
    );
    return () => {
      active = false;
    };
  }, [id, refresh]);
  useLayoutEffect(() => {
    if (mode) return;
    const el = ref.current!;
    const measure = () =>
      setLayout({
        width: el.clientWidth,
        height: el.clientHeight,
        top: el.scrollTop,
      });
    measure();
    const resize = new ResizeObserver(measure);
    resize.observe(el);
    const observer =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver(([entry]) =>
            setVisible(entry.isIntersecting),
          );
    observer?.observe(el);
    return () => {
      resize.disconnect();
      observer?.disconnect();
    };
  }, [mode]);
  const columns = Math.max(1, Math.floor(layout.width / size));
  const step = Math.round(size * 1.4) + 30;
  const first =
    Math.max(0, Math.floor((layout.top - layout.height) / step)) * columns;
  const count = edition?.pageCount ?? 0;
  if (mode) {
    if (failure) return <p role="alert">{failure}</p>;
    if (!edition) return <p role="status">正在打开…</p>;
    return (
      <PreviewGrid
        {...props}
        refresh={loadedRefresh}
        edition={edition}
        enteredAt={enteredAt}
      />
    );
  }
  const end = Math.min(
    count,
    Math.ceil((layout.top + layout.height * 2) / step) * columns,
  );
  return (
    <div
      ref={ref}
      className="comparison-pages"
      onScroll={(e) => {
        const el = e.currentTarget;
        setLayout({
          top: el.scrollTop,
          width: el.clientWidth,
          height: el.clientHeight,
        });
        sync?.(el);
      }}
    >
      {failure ? (
        <p role="alert">{failure}</p>
      ) : !edition ? (
        <p role="status">正在打开…</p>
      ) : (
        <div style={{ height: Math.ceil(count / columns) * step }}>
          <div
            className="comparison-grid"
            style={{
              paddingTop: (first / columns) * step,
              gridTemplateColumns: "repeat(" + columns + ", minmax(0, 1fr))",
              gridAutoRows: step,
            }}
          >
            {visible &&
              Array.from({ length: Math.max(0, end - first) }, (_, i) => {
                const index = first + i;
                return (
                  <Thumbnail
                    key={index}
                    index={index}
                    ad={ads?.has(index)}
                    open={open}
                    src={
                      preview
                        ? preview(id + index, edition.rev)
                        : pageUrl(id, index, edition.rev)
                    }
                  />
                );
              })}
          </div>
        </div>
      )}
    </div>
  );
}
