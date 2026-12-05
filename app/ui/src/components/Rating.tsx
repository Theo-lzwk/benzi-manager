import { useId, type KeyboardEvent, type MouseEvent } from "react";

const heartPath =
  "M12 20.5 4.2 13C-1 8 5.7 1.6 10 5.9l2 2 2-2C18.3 1.6 25 8 19.8 13Z";

export function Heart({ fill }: { fill: number }) {
  const mask = useId();
  return (
    <svg aria-hidden="true" width="24" height="24" viewBox="0 0 24 24">
      <defs>
        <clipPath id={mask}>
          <rect width={fill * 24} height="24" />
        </clipPath>
      </defs>
      <path d={heartPath} fill="var(--border)" />
      <path
        d={heartPath}
        fill="var(--accent)"
        clipPath={"url(#" + mask + ")"}
      />
    </svg>
  );
}

export function Rating({
  value,
  fromFolder,
  disabled,
  onChange,
}: {
  value: number | null;
  fromFolder?: boolean;
  disabled?: boolean;
  onChange: (value: number | null) => void;
}) {
  const toggle = (next: number) => onChange(value === next ? null : next);

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    const current = value ?? 0;
    switch (event.key) {
      case "ArrowRight":
      case "ArrowUp":
        toggleOrSet(Math.min(10, current + 0.5));
        break;
      case "ArrowLeft":
      case "ArrowDown":
        toggleOrSet(Math.max(0, current - 0.5));
        break;
      case "Home":
        toggleOrSet(0);
        break;
      case "End":
        toggleOrSet(10);
        break;
      case "Delete":
      case "Backspace":
        onChange(null);
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  function toggleOrSet(next: number) {
    if (value !== next) onChange(next);
  }

  function clickHalf(event: MouseEvent<HTMLButtonElement>, index: number) {
    const bounds = event.currentTarget.getBoundingClientRect();
    const left =
      event.detail !== 0 && event.clientX < bounds.left + bounds.width / 2;
    toggle(index * 2 + (left ? 1 : 2));
  }

  return (
    <div className="rating">
      <div
        className="hearts"
        role="group"
        aria-label="评分"
        onKeyDown={disabled ? undefined : keyDown}
      >
        {Array.from({ length: 5 }, (_, index) => (
          <button
            type="button"
            key={index}
            data-popover-focus={index === 0 ? true : undefined}
            aria-disabled={disabled}
            aria-label={index + 1 + " 颗心"}
            onClick={(event) => {
              if (!disabled) clickHalf(event, index);
            }}
          >
            <Heart fill={Math.max(0, Math.min(1, (value ?? 0) / 2 - index))} />
          </button>
        ))}
      </div>
      <output aria-label="当前评分">
        {value === null ? "未评分" : value + " / 10"}
      </output>
      {fromFolder && <span className="muted">来自文件夹</span>}
    </div>
  );
}
