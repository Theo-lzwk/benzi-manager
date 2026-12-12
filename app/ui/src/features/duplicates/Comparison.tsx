import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  commands,
  pageUrl,
  toIpcError,
  type DuplicateMember,
  type OpenEditionResult,
} from "../../ipc";
import { useUiPref } from "../../state/uiPrefs";

const sizes = { medium: 122, small: 84, large: 184 };

function Thumbnail({ src, index }: { src: string; index: number }) {
  const ref = useRef<HTMLImageElement>(null);
  useLayoutEffect(() => {
    const image = ref.current!;
    image.src = src;
    return () => image.removeAttribute("src");
  }, [src]);
  return (
    <figure>
      <img ref={ref} alt="" draggable={false} />
      <figcaption>{index + 1}</figcaption>
    </figure>
  );
}

function Pages({
  id,
  size,
  sync,
}: {
  id: number;
  size: number;
  sync: (el: HTMLDivElement) => void;
}) {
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
  }, []);
  const columns = Math.max(1, Math.floor(layout.width / size));
  const step = Math.round(size * 1.4) + 30;
  const first =
    Math.max(0, Math.floor((layout.top - layout.height) / step)) * columns;
  const count = edition?.pageCount ?? 0;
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
        sync(el);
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
                    src={pageUrl(id, index, edition.rev)}
                  />
                );
              })}
          </div>
        </div>
      )}
    </div>
  );
}

export function Comparison({
  members,
  header,
  back,
}: {
  members: DuplicateMember[];
  header: (m: DuplicateMember) => ReactNode;
  back: () => void;
}) {
  const [size, setSize] = useUiPref("duplicates.size");
  const [linked, link] = useState(true);
  const columns = useRef<HTMLDivElement>(null);
  const positions = useRef(new WeakMap<Element, number>());
  function sync(el: HTMLDivElement) {
    const expected = positions.current.get(el);
    positions.current.delete(el);
    const range = el.scrollHeight - el.clientHeight;
    if (!linked || expected === el.scrollTop || range <= 0) return;
    const ratio = el.scrollTop / range;
    columns.current
      ?.querySelectorAll<HTMLElement>(".comparison-pages")
      .forEach((other) => {
        if (other === el) return;
        other.scrollTop =
          ratio * Math.max(0, other.scrollHeight - other.clientHeight);
        positions.current.set(other, other.scrollTop);
      });
  }
  return (
    <section className="comparison" aria-label="版本对比">
      <div className="duplicate-actions">
        <button className="comparison-back" type="button" onClick={back}>
          ← 返回
        </button>
        <span>缩略图大小</span>
        {(["small", "medium", "large"] as const).map((key, i) => (
          <button
            type="button"
            aria-pressed={size === key}
            key={key}
            onClick={() => setSize(key)}
          >
            {["小", "中", "大"][i]}
          </button>
        ))}
        <label>
          <input
            type="checkbox"
            checked={linked}
            onChange={(e) => link(e.target.checked)}
          />
          同步滚动
        </label>
      </div>
      <div className="comparison-columns" ref={columns}>
        {members.map((m) => (
          <section key={m.editionId} className="comparison-column">
            {header(m)}
            <Pages id={m.editionId} size={sizes[size]} sync={sync} />
          </section>
        ))}
      </div>
    </section>
  );
}
