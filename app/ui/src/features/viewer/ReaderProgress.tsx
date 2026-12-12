import { useEffect, useEffectEvent, useRef, useState } from "react";

export function ReaderProgress({
  label,
  onDragStart,
  onDragEnd,
  page,
  count,
  rtl,
  go,
}: {
  label: (index: number) => string;
  onDragStart: () => void;
  onDragEnd: () => void;
  page: number;
  count: number;
  rtl: boolean;
  go: (index: number) => void;
}) {
  const drag = useRef<{ id: number; index: number }>(null);
  const [preview, setPreview] = useState<number>();
  const [hover, setHover] = useState<number>();
  const finish = useEffectEvent((event?: PointerEvent) => {
    const pending = drag.current;
    if (!pending || (event && event.pointerId !== pending.id)) return;
    drag.current = null;
    setPreview(undefined);
    setHover(undefined);
    if (event?.type === "pointerup") go(pending.index);
    onDragEnd();
  });

  useEffect(() => {
    const release = (event: PointerEvent) => finish(event);
    const blur = () => finish();
    window.addEventListener("pointerup", release, true);
    window.addEventListener("pointercancel", release, true);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("pointerup", release, true);
      window.removeEventListener("pointercancel", release, true);
      window.removeEventListener("blur", blur);
    };
  }, []);

  const value = preview ?? hover ?? page;
  const ratio = count === 1 ? 0 : value / (count - 1);
  return (
    <div className="viewer-range">
      <input
        type="range"
        aria-label="阅读进度"
        aria-valuetext={label(preview ?? page)}
        dir={rtl ? "rtl" : "ltr"}
        min={1}
        max={count}
        value={(preview ?? page) + 1}
        onMouseLeave={() => setHover(undefined)}
        onMouseMove={(event) => {
          const box = event.currentTarget.getBoundingClientRect();
          if (!box.width) return;
          const x = Math.min(
            1,
            Math.max(0, (event.clientX - box.left) / box.width),
          );
          setHover(Math.round((rtl ? 1 - x : x) * (count - 1)));
        }}
        onPointerDown={(event) => {
          if (event.button !== 0 || drag.current) return;
          drag.current = { id: event.pointerId, index: page };
          setPreview(page);
          onDragStart();
        }}
        onChange={(event) => {
          const index = event.currentTarget.valueAsNumber - 1;
          if (drag.current) {
            drag.current.index = index;
            setPreview(index);
          } else {
            go(index);
          }
        }}
      />
      {(preview !== undefined || hover !== undefined) && (
        <output
          aria-label="跳转预览"
          style={{ left: (rtl ? 1 - ratio : ratio) * 100 + "%" }}
        >
          {label(value)}
        </output>
      )}
    </div>
  );
}
