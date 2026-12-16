import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import { CountedOption } from "../../components/WorkCount";
import { normalizeTag } from "../detail/tagNames";
type Choice = { id: number; name: string; count?: number };

export function FacetPicker({
  label,
  value,
  selectedName,
  options,
  onChange,
}: {
  label: string;
  value: number | null;
  selectedName?: string;
  options: Choice[];
  onChange: (id: number | null, name?: string) => void;
}) {
  return (
    <ToolbarPopover
      label={label}
      className="facet-picker-trigger"
      fitViewport
      trigger={value === null ? "不限" : (selectedName ?? String(value))}
    >
      {(close) => (
        <SearchableOptions
          label={label}
          value={value}
          options={options}
          choose={(choice) => {
            onChange(choice?.id ?? null, choice?.name);
            close();
          }}
        />
      )}
    </ToolbarPopover>
  );
}

function SearchableOptions({
  label,
  value,
  options,
  choose,
}: {
  label: string;
  value: number | null;
  options: Choice[];
  choose: (choice: Choice | null) => void;
}) {
  const [text, setText] = useState("");
  const filtered = options.filter(({ name }) =>
    normalizeTag(name).includes(normalizeTag(text)),
  );
  const selectedIndex = filtered.findIndex(({ id }) => id === value);
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const container = list.current;
    const selected =
      container?.children[value === null ? 0 : selectedIndex + 1];
    if (!container || !selected || (value !== null && selectedIndex < 0))
      return;
    const keepSelectedVisible = () => {
      const row = selected.getBoundingClientRect();
      const bounds = container.getBoundingClientRect();
      if (row.top < bounds.top) container.scrollTop += row.top - bounds.top;
      else if (row.bottom > bounds.bottom)
        container.scrollTop += row.bottom - bounds.bottom;
    };
    keepSelectedVisible();
    const observer =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(keepSelectedVisible);
    observer?.observe(container);
    return () => observer?.disconnect();
  }, [selectedIndex, value]);
  function move(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    if (event.nativeEvent.isComposing) return;
    const items = Array.from(
      event.currentTarget.querySelectorAll<HTMLElement>("input, button"),
    );
    const current = items.findIndex((item) => item === event.target);
    const next =
      (current + (event.key === "ArrowDown" ? 1 : items.length - 1)) %
      items.length;
    items[next]?.focus();
    event.preventDefault();
  }
  return (
    <div className="facet-picker" onKeyDown={move}>
      <input
        type="search"
        data-popover-focus
        aria-label={"搜索" + label}
        placeholder={"搜索" + label}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            !event.nativeEvent.isComposing &&
            filtered[0]
          )
            choose(filtered[0]);
        }}
      />
      <div
        ref={list}
        className="facet-picker-options"
        role="group"
        aria-label={label + "选项"}
      >
        <button
          type="button"
          aria-pressed={value === null}
          title="不限"
          onClick={() => choose(null)}
        >
          不限
        </button>
        {filtered.map((choice) => (
          <button
            type="button"
            key={choice.id}
            aria-pressed={value === choice.id}
            title={choice.name}
            onClick={() => choose(choice)}
          >
            <CountedOption
              label={choice.name}
              count={choice.count}
              selected={value === choice.id}
              truncate
            />
          </button>
        ))}
        {!filtered.length && <p className="muted">无匹配选项</p>}
      </div>
    </div>
  );
}
