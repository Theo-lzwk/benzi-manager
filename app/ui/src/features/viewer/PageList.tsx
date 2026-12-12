import { useCallback, useLayoutEffect, useState, useRef } from "react";
import { pageUrl, type OpenEditionResult } from "../../ipc";
const step = 132;
function Thumbnail({ src }: { src: string }) {
  const ref = useRef<HTMLImageElement>(null);
  useLayoutEffect(() => {
    const image = ref.current!;
    image.src = src;
    return () => image.removeAttribute("src");
  }, [src]);
  return <img ref={ref} alt="" draggable={false} />;
}

export function PageList({
  edition,
  page,
  ads,
  jump,
  select,
}: {
  edition: OpenEditionResult;
  page: number;
  ads: ReadonlySet<number>;
  jump: string;
  select: (page: number) => void;
}) {
  const strip = useRef<HTMLDivElement>(null);
  const [range, setRange] = useState([0, 0]);
  const count = edition.pageCount;
  const update = useCallback(
    (el: HTMLDivElement) => {
      const width = el.clientWidth || step;
      setRange([
        Math.max(0, Math.floor(el.scrollLeft / step) - 10),
        Math.min(count, Math.ceil((el.scrollLeft + width) / step) + 10),
      ]);
    },
    [count],
  );
  useLayoutEffect(() => {
    const el = strip.current!;
    const center = () => {
      el.scrollLeft = Math.max(
        0,
        (page + 0.5) * step - (el.clientWidth || step) / 2,
      );
      update(el);
    };
    center();
    window.addEventListener("resize", center);
    return () => window.removeEventListener("resize", center);
  }, [page, update]);
  return (
    <section className="viewer-list viewer-glass" aria-label="页面缩略图">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const value = Number(new FormData(e.currentTarget).get("page"));
          if (Number.isInteger(value) && value > 0 && value <= count)
            select(value - 1);
        }}
      >
        跳到第{" "}
        <input
          autoFocus
          type="number"
          name="page"
          aria-label="跳转页码"
          min={1}
          max={count}
          required
          defaultValue={jump}
        />{" "}
        页 <button>跳转</button>
      </form>
      <div
        className="viewer-strip"
        ref={strip}
        onScroll={(e) => update(e.currentTarget)}
        onWheel={(e) => {
          if (!e.deltaX) e.currentTarget.scrollLeft += e.deltaY;
        }}
      >
        <div style={{ width: count * step }}>
          {Array.from(
            { length: Math.max(0, range[1] - range[0]) },
            (_, i) => range[0] + i,
          ).map((index) => (
            <button
              key={index}
              type="button"
              style={{
                left: step * index,
                width: step,
                opacity: ads.has(index) ? 0.55 : 1,
              }}
              aria-current={index === page ? "page" : undefined}
              onClick={() => select(index)}
            >
              <Thumbnail src={pageUrl(edition.editionId, index, edition.rev)} />
              {ads.has(index) && <b>广告</b>}
              {index + 1}
            </button>
          ))}
        </div>
      </div>
    </section>
  );
}
