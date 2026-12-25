import { useEffect, useRef, useState } from "react";
import { Heart, heartScore } from "../../components/Rating";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import { CountedOption } from "../../components/WorkCount";
import type { LibraryFacets } from "../../ipc";

export function RatingFilter({
  value,
  onChange,
  counts,
}: {
  value: number | null;
  onChange: (value: number | null) => void;
  counts?: LibraryFacets["ratings"];
}) {
  return (
    <ToolbarPopover
      label="评分下限"
      className="rating-filter-trigger"
      trigger={value === null ? "评分不限" : "≥ " + value}
    >
      {(close) => (
        <RatingOptions
          value={value}
          counts={counts}
          onChange={onChange}
          close={close}
        />
      )}
    </ToolbarPopover>
  );
}

function RatingOptions({
  value,
  onChange,
  close,
  counts,
}: {
  value: number | null;
  onChange: (value: number | null) => void;
  close: () => void;
  counts?: LibraryFacets["ratings"];
}) {
  const [draft, setDraft] = useState(value);
  const [hover, setHover] = useState<number | null>(null);
  const [confirmed, setConfirmed] = useState<number>();
  const closeTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const shown = hover ?? draft;
  useEffect(() => () => clearTimeout(closeTimer.current), []);

  function confirm(next: number | null, heart?: number) {
    if (closeTimer.current !== undefined) return;
    onChange(next);
    if (
      heart === undefined ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      close();
      return;
    }
    setDraft(next);
    setHover(null);
    setConfirmed(heart);
    closeTimer.current = setTimeout(close, 180);
  }

  function countAt(minimum: number | null) {
    return counts?.reduce(
      (total, { bucket, count }) =>
        total +
        (minimum === null || (bucket !== null && bucket >= minimum)
          ? count
          : 0),
      0,
    );
  }

  return (
    <>
      <div
        className="rating-filter-hearts"
        role="slider"
        tabIndex={0}
        data-popover-focus
        aria-label="最低评分"
        aria-valuemin={0}
        aria-valuemax={10}
        aria-valuenow={draft ?? 0}
        aria-valuetext={draft === null ? "不限" : String(draft)}
        onMouseDown={(event) => event.preventDefault()}
        onMouseLeave={() => setHover(null)}
        onKeyDown={(event) => {
          if (confirmed !== undefined) return;
          const current = draft ?? 0;
          switch (event.key) {
            case "ArrowLeft":
            case "ArrowDown":
              setDraft(current <= 1 ? null : current - 1);
              break;
            case "ArrowRight":
            case "ArrowUp":
              setDraft(Math.min(10, current + 1));
              break;
            case "Home":
              setDraft(1);
              break;
            case "Delete":
            case "Backspace":
              setDraft(null);
              break;
            case "End":
              setDraft(10);
              break;
            case "Enter":
              confirm(draft);
              break;
            default:
              return;
          }
          setHover(null);
          event.preventDefault();
        }}
      >
        {Array.from({ length: 5 }, (_, index) => {
          const fill = Math.max(0, Math.min(1, (shown ?? 0) / 2 - index));
          return (
            <span
              key={index}
              onMouseMove={
                confirmed === undefined
                  ? (event) => setHover(heartScore(event, index))
                  : undefined
              }
              onMouseLeave={() => setHover(null)}
              onClick={(event) => confirm(heartScore(event, index), index)}
            >
              <Heart
                fill={fill}
                preview={hover !== null}
                hovered={hover !== null && Math.ceil(hover / 2) === index + 1}
                bounce={confirmed === index}
              />
            </span>
          );
        })}
      </div>
      <output>{shown === null ? "评分不限" : "≥ " + shown}</output>
      <div className="rating-filter-shortcuts">
        {[null, 6, 7, 8, 9].map((next) => (
          <button
            type="button"
            key={next ?? "all"}
            onClick={() => confirm(next)}
          >
            <CountedOption
              label={next === null ? "不限" : "≥ " + next}
              count={countAt(next)}
              selected={next === value}
            />
          </button>
        ))}
      </div>
    </>
  );
}
