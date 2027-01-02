import { useState, useRef, useEffect } from "react";
import { Rating } from "../components/Rating";
import { ApiError, type Api } from "./api";

export function useWorkRating(
  api: Api,
  workId: number,
  initial: number | null | undefined,
  report: (message: string) => void,
) {
  const [edited, setEdited] = useState<number | null>();
  const [saving, setSaving] = useState(false);
  const sequence = useRef(0);
  const confirmed = useRef(0);
  useEffect(() => {
    let active = true;
    const controller = new AbortController();
    const request = confirmed.current;
    if (
      initial === undefined &&
      workId &&
      typeof api.getWorkDetail === "function"
    ) {
      void api
        .getWorkDetail(workId, controller.signal)
        .then((work) => {
          if (active && request === confirmed.current) setEdited(work.rating);
        })
        .catch(() => {});
    }
    return () => {
      active = false;
      controller.abort();
    };
  }, [api, workId, initial]);

  async function saveRating(score: number | null) {
    if (!api.isCurrent() || !api.canWrite()) return;
    const request = ++sequence.current;
    setSaving(true);
    report("");
    try {
      const result = await api.setWorkRating(workId, score);
      if (request > confirmed.current) {
        confirmed.current = request;
        setEdited(result.rating);
      }
    } catch (error) {
      if (request === sequence.current)
        report(
          error instanceof ApiError && error.code === "rating_version"
            ? error.message
            : "评分失败，请重试",
        );
    } finally {
      if (request === sequence.current) setSaving(false);
    }
  }
  return {
    rating: edited === undefined ? (initial ?? null) : edited,
    saving,
    saveRating,
  };
}

export function MobileRating(props: React.ComponentProps<typeof Rating>) {
  const active = useRef<{
    id: number;
    left: number;
    width: number;
    initial: number;
    moved: boolean;
  } | null>(null);
  const suppressClick = useRef(false);
  const [preview, setPreview] = useState<number | null>(null);

  function score(x: number, { left, width }: { left: number; width: number }) {
    return Math.max(1, Math.min(10, Math.floor(((x - left) * 10) / width) + 1));
  }

  function cancel(id: number) {
    if (active.current?.id !== id) return;
    active.current = null;
    setPreview(null);
  }

  return (
    <div
      className="dragRating"
      onPointerDown={(e) => {
        if (active.current || e.button !== 0) return;
        const hearts = (e.target as Element).closest(".hearts");
        // 禁用时按下、保存完成后才松手，浏览器仍可能合成一次点击。
        suppressClick.current = !!hearts;
        if (!hearts || props.disabled) return;
        const rect = hearts.getBoundingClientRect();
        if (!rect.width) return;
        hearts.setPointerCapture?.(e.pointerId);
        const initial = score(e.clientX, rect);
        active.current = {
          id: e.pointerId,
          left: rect.left,
          width: rect.width,
          initial,
          moved: false,
        };
        setPreview(initial);
      }}
      onPointerMove={(e) => {
        const drag = active.current;
        if (!drag || drag.id !== e.pointerId) return;
        const next = score(e.clientX, drag);
        if (next !== drag.initial) drag.moved = true;
        setPreview(next);
      }}
      onPointerUp={(e) => {
        const drag = active.current;
        if (!drag || drag.id !== e.pointerId) return;
        cancel(e.pointerId);
        if (props.disabled) return;
        const next = score(e.clientX, drag);
        const tap = !drag.moved && next === drag.initial;
        props.onChange(tap && next === props.value ? null : next);
      }}
      onPointerCancel={(e) => cancel(e.pointerId)}
      onLostPointerCapture={(e) => cancel(e.pointerId)}
      onClickCapture={(e) => {
        if (
          suppressClick.current &&
          e.detail &&
          (e.target as Element).closest(".hearts")
        ) {
          e.stopPropagation();
          suppressClick.current = false;
        }
      }}
    >
      <Rating {...props} dragPreview={preview} />
    </div>
  );
}
