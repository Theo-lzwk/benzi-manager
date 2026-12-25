import { useId, useState, type KeyboardEvent, type MouseEvent } from "react";

import { Icon } from "./Icon";
import { materialIconPaths } from "./materialIcons";

export function heartScore(event: MouseEvent<HTMLElement>, index: number) {
  const { left, width } = event.currentTarget.getBoundingClientRect();
  return index * 2 + (event.clientX < left + width / 2 ? 1 : 2);
}

export function Heart({
  fill,
  preview,
  hovered,
  bounce,
}: {
  fill: number;
  preview?: boolean;
  hovered?: boolean;
  bounce?: boolean;
}) {
  const mask = useId();
  return (
    <svg
      aria-hidden="true"
      className="heart"
      data-hovered={hovered || undefined}
      data-bounce={bounce || undefined}
      width="24"
      height="24"
      viewBox="0 0 24 24"
    >
      <defs>
        <clipPath id={mask}>
          <rect width={fill * 24} height="24" />
        </clipPath>
      </defs>
      <path d={materialIconPaths.heart} fill="currentColor" opacity=".68" />
      {fill > 0 && (
        <path
          d={materialIconPaths.heartFilled}
          fill="var(--heart)"
          opacity={preview ? 0.6 : undefined}
          clipPath={"url(#" + mask + ")"}
        />
      )}
    </svg>
  );
}

export function Rating({
  value,
  fromFolder,
  disabled,
  hideReset,
  onChange,
}: {
  value: number | null;
  fromFolder?: boolean;
  disabled?: boolean;
  hideReset?: boolean;
  onChange: (value: number | null) => void;
}) {
  const [hover, setHover] = useState<number | null>(null);
  const [bounce, setBounce] = useState<{ index: number; sequence: number }>();
  const preview = disabled ? null : hover;
  const shown = preview ?? value;

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    const current = value ?? 0;
    switch (event.key) {
      case "ArrowRight":
      case "ArrowUp":
        toggleOrSet(Math.min(10, current + 1));
        break;
      case "ArrowLeft":
      case "ArrowDown":
        toggleOrSet(Math.max(1, current - 1));
        break;
      case "Home":
        toggleOrSet(1);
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
    setHover(null);
    event.preventDefault();
  }

  function toggleOrSet(next: number) {
    if (value !== next) onChange(next);
  }

  function clickHalf(event: MouseEvent<HTMLButtonElement>, index: number) {
    const next = event.detail ? heartScore(event, index) : (index + 1) * 2;
    setHover(null);
    setBounce((previous) => ({
      index,
      sequence: (previous?.sequence ?? 0) + 1,
    }));
    onChange(value === next ? null : next);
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
            title={`左半 ${index * 2 + 1} 分，右半 ${index * 2 + 2} 分`}
            aria-label={index + 1 + " 颗心"}
            onMouseMove={
              disabled
                ? undefined
                : (event) => setHover(heartScore(event, index))
            }
            onMouseLeave={() => setHover(null)}
            onClick={(event) => {
              if (!disabled) clickHalf(event, index);
            }}
          >
            <Heart
              key={bounce?.index === index ? bounce.sequence : 0}
              fill={Math.max(0, Math.min(1, (shown ?? 0) / 2 - index))}
              preview={preview !== null}
              hovered={preview !== null && Math.ceil(preview / 2) === index + 1}
              bounce={!disabled && bounce?.index === index}
            />
          </button>
        ))}
      </div>
      <output aria-label="当前评分">
        {shown === null ? "未评分" : shown + " / 10"}
      </output>
      {!hideReset && value !== null && !disabled && (
        <button
          type="button"
          className="icon-action rating-reset"
          title="重置评分"
          aria-label="重置评分"
          onClick={() => {
            setHover(null);
            onChange(null);
          }}
        >
          <Icon name="reset" width={15} height={15} />
        </button>
      )}
      {fromFolder && <span className="muted">来自文件夹</span>}
    </div>
  );
}
