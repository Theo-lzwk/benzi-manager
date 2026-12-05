import { useState, type MouseEvent } from "react";
import { Heart } from "../../components/Rating";
import { ToolbarPopover } from "../../components/ToolbarPopover";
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
          confirm={(next) => {
            onChange(next);
            close();
          }}
        />
      )}
    </ToolbarPopover>
  );
}

function RatingOptions({
  value,
  confirm,
  counts,
}: {
  value: number | null;
  confirm: (value: number | null) => void;
  counts?: LibraryFacets["ratings"];
}) {
  const [draft, setDraft] = useState(value);
  const [hover, setHover] = useState<number | null>(null);
  const shown = hover ?? draft;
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

  function scoreAtPointer(event: MouseEvent<HTMLElement>, index: number) {
    const bounds = event.currentTarget.getBoundingClientRect();
    const left = event.clientX < bounds.left + bounds.width / 2;
    return index * 2 + (left ? 1 : 2);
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
          const current = draft ?? 0;
          switch (event.key) {
            case "ArrowLeft":
            case "ArrowDown":
              setDraft(Math.max(0, current - 0.5));
              break;
            case "ArrowRight":
            case "ArrowUp":
              setDraft(Math.min(10, current + 0.5));
              break;
            case "Home":
              setDraft(0);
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
              onMouseMove={(event) => setHover(scoreAtPointer(event, index))}
              onClick={(event) => confirm(scoreAtPointer(event, index))}
            >
              <Heart fill={fill} />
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
            {next === null ? "不限" : "≥ " + next}
            {counts && " · " + countAt(next)}
          </button>
        ))}
      </div>
      {counts && (
        <div className="rating-buckets" aria-label="各评分档位的作品数">
          {Array.from({ length: 11 }, (_, bucket) => (
            <span key={bucket}>
              {bucket} 分 ·{" "}
              {counts.find((item) => item.bucket === bucket)?.count ?? 0}
            </span>
          ))}
        </div>
      )}
    </>
  );
}
