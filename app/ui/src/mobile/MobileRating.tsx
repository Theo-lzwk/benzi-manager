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
  const start = useRef<number | undefined>(undefined);
  const dragged = useRef(false);
  const latest = useRef<number | undefined>(undefined);
  const [preview, set] = useState<number>();
  return (
    <div
      className="dragRating"
      onPointerDown={(e) => {
        dragged.current = false;
        latest.current = undefined;
        const hearts = (e.target as Element).closest(".hearts");
        if (props.disabled || !hearts) return;
        (e.target as Element)
          .closest("button")
          ?.setPointerCapture?.(e.pointerId);
        start.current = e.clientX;
      }}
      onPointerMove={(e) => {
        if (
          start.current == null ||
          (!dragged.current && Math.abs(start.current - e.clientX) < 6)
        )
          return;
        dragged.current = true;

        const rect = e.currentTarget
          .querySelector(".hearts")
          ?.getBoundingClientRect();
        if (!rect?.width) return;
        latest.current = Math.max(
          1,
          Math.min(10, Math.ceil(((e.clientX - rect.left) * 10) / rect.width)),
        );
        set(latest.current);
      }}
      onPointerUp={() => {
        if (latest.current != null && !props.disabled)
          props.onChange(latest.current);
        start.current = undefined;
        latest.current = undefined;
        set(undefined);
      }}
      onPointerCancel={() => {
        start.current = undefined;
        latest.current = undefined;
        set(undefined);
      }}
      onClickCapture={(e) => {
        if (dragged.current && e.detail) {
          e.stopPropagation();
          dragged.current = false;
        }
      }}
    >
      <Rating
        {...props}
        disabled={props.disabled || preview != null}
        value={preview ?? props.value}
      />
    </div>
  );
}
