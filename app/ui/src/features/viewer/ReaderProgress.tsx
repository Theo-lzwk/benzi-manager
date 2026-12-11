import { useEffect, useEffectEvent, useRef, useState, type Ref } from "react";

export function ReaderProgress({
  ref,
  hidden,
  onFocus,
  onBlur,
  onDragStart,
  onDragEnd,
  page,
  count,
  rtl,
  go,
}: {
  ref: Ref<HTMLElement>;
  hidden: boolean;
  onFocus: () => void;
  onBlur: () => void;
  onDragStart: () => void;
  onDragEnd: () => void;
  page: number;
  count: number;
  rtl: boolean;
  go: (index: number) => void;
}) {
  const drag = useRef<{ id: number; index: number }>(null);
  const [preview, setPreview] = useState<number>();
  const finish = useEffectEvent((event?: PointerEvent) => {
    const pending = drag.current;
    if (!pending || (event && event.pointerId !== pending.id)) return;
    drag.current = null;
    setPreview(undefined);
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

  const value = preview ?? page;
  return (
    <footer
      className="viewer-progress"
      ref={ref}
      data-hidden={hidden}
      onFocus={onFocus}
      onBlur={onBlur}
    >
      <input
        type="range"
        aria-label="阅读进度"
        aria-valuetext={`${value + 1} / ${count}`}
        dir={rtl ? "rtl" : "ltr"}
        min={1}
        max={count}
        value={value + 1}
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
      {preview !== undefined && (
        <output aria-label="跳转预览">
          {preview + 1} / {count}
        </output>
      )}
    </footer>
  );
}
