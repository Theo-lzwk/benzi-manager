import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { commands, pageUrl, toIpcError, type OpenEditionResult } from "../ipc";
function Thumbnail({
  src,
  index,
  ad,
  open,
}: {
  src: string;
  index: number;
  ad?: boolean;
  open?: (page: number) => void;
}) {
  const ref = useRef<HTMLImageElement>(null);
  useLayoutEffect(() => {
    const image = ref.current!;
    image.removeAttribute("data-failed");
    image.src = src;
    return () => image.removeAttribute("src");
  }, [src]);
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

export function EditionPages({
  ads,
  open,
  preview,
  id,
  size = 96,
  mode,
  sync,
}: {
  id: number;
  size?: number;
  mode?: "summary" | "detail";
  ads?: ReadonlySet<number>;
  open?: (page: number) => void;
  preview?: (id: number, rev: string) => string;
  sync?: (el: HTMLDivElement) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const [edition, setEdition] = useState<OpenEditionResult>();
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
        if (active) setEdition(result);
      },
      (e) => {
        if (active) setFailure(toIpcError(e).message);
      },
    );
    return () => {
      active = false;
    };
  }, [id]);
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
    const collapsed = mode === "detail" && !expanded && count > 20;
    const limit = mode === "summary" ? 6 : collapsed ? 20 : count;
    return (
      <div className={"preview-grid " + mode + "-grid"}>
        {Array.from({ length: Math.min(limit, count) }, (_, index) => (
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
