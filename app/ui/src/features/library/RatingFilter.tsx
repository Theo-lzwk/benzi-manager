import { useState, type MouseEvent } from "react";
import { Icon } from "../../components/Icon";
import { ToolbarPopover } from "../../components/ToolbarPopover";

export function RatingFilter({
  value,
  onChange,
}: {
  value: number | null;
  onChange: (value: number | null) => void;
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
}: {
  value: number | null;
  confirm: (value: number | null) => void;
}) {
  const [draft, setDraft] = useState(value);
  const [hover, setHover] = useState<number | null>(null);
  const shown = hover ?? draft;

  function halfStar(event: MouseEvent<HTMLElement>, index: number) {
    const bounds = event.currentTarget.getBoundingClientRect();
    const whole = (index + 1) * 2;
    // 筛选的半星比整星下限低 0.5 分。
    return event.clientX < bounds.left + bounds.width / 2 ? whole - 0.5 : whole;
  }

  return (
    <>
      <div
        className="rating-filter-stars"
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
              onMouseMove={(event) => setHover(halfStar(event, index))}
              onClick={(event) => confirm(halfStar(event, index))}
            >
              <Icon name="star" />
              <Icon
                name="star"
                className="rating-filter-fill"
                style={{ clipPath: "inset(0 " + (1 - fill) * 100 + "% 0 0)" }}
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
            {next === null ? "不限" : "≥ " + next}
          </button>
        ))}
      </div>
    </>
  );
}
