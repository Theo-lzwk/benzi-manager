import { useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import {
  bindScrollMemory,
  usePageState,
  usePageMemory,
} from "../state/pageMemory";
import { Icon } from "./Icon";
import { useUiPref } from "../state/uiPrefs";
import type { useVirtualWindow } from "./useVirtualWindow";

const sizes = [
  ["small", "小", "gridSmall"],
  ["medium", "中", "gridMedium"],
  ["large", "大", "gridLarge"],
] as const;
export type CollageScale = (typeof sizes)[number][0];

export function CollageScaleSwitch({
  value,
  onChange,
  subject = "卡片",
}: {
  value: CollageScale;
  onChange: (next: CollageScale) => void;
  subject?: string;
}) {
  return (
    <div
      className="collage-scale-switch"
      role="group"
      aria-label={subject + "大小"}
    >
      {sizes.map(([size, label, icon]) => (
        <button
          type="button"
          key={size}
          title={label + subject}
          aria-label={label + subject}
          aria-pressed={value === size}
          data-popover-focus={value === size || undefined}
          onClick={() => onChange(size)}
        >
          <Icon name={icon} />
        </button>
      ))}
    </div>
  );
}

function useWheelStep(
  node: HTMLElement | null,
  step: (direction: number) => void,
) {
  const move = useEffectEvent(step);
  useLayoutEffect(() => {
    if (!node) return;
    function wheel(event: WheelEvent) {
      if (!event.ctrlKey || !event.deltaY || event.defaultPrevented) return;
      event.preventDefault();
      move(event.deltaY < 0 ? 1 : -1);
    }
    node.addEventListener("wheel", wheel, { passive: false });
    return () => node.removeEventListener("wheel", wheel);
  }, [node]);
}

export function useCardScale(enabled = true) {
  const [scale, setScale] = usePageState("scale", "medium");
  const [wall, attach] = useState<HTMLElement | null>(null);
  const memory = usePageMemory();
  useLayoutEffect(() => {
    if (!wall || !memory) return;
    return bindScrollMemory(memory, wall);
  }, [memory, wall]);
  const pending = useRef<{ item: HTMLElement; top: number } | null>(null);
  function change(next: CollageScale) {
    if (scale === next) return;
    if (wall) {
      const edge = wall.getBoundingClientRect().top;
      const item = Array.from(
        wall.querySelectorAll<HTMLElement>(".series-book,.favorite-card"),
      ).find((el) => el.getBoundingClientRect().bottom > edge);
      if (item)
        pending.current = { item, top: item.getBoundingClientRect().top };
    }
    setScale(next);
  }
  useWheelStep(wall, (dir) => {
    if (!enabled) return;
    const next = sizes[sizes.findIndex(([size]) => size === scale) + dir];
    if (next) change(next[0]);
  });
  useLayoutEffect(() => {
    const anchor = pending.current;
    if (wall && anchor && wall.contains(anchor.item))
      wall.scrollBy(0, anchor.item.getBoundingClientRect().top - anchor.top);
    pending.current = null;
  }, [wall, scale]);
  return { scale, setScale: change, attach };
}

export function useGridZoom(
  grid: ReturnType<typeof useVirtualWindow>,
  ids: readonly number[],
  enabled: boolean,
  remember = false,
) {
  const memory = usePageMemory();
  const [restore] = useState(() => (remember ? memory?.anchor : undefined));
  const restored = useRef(false);
  useLayoutEffect(() => {
    if (!remember || !memory || !grid.node || !ids.length) return;
    if (restore && !restored.current) {
      restored.current = true;
      const index = ids.indexOf(restore.id);
      if (index >= 0) {
        grid.setTop(
          grid.rowTop(Math.floor(index / grid.columns)) + restore.offset,
        );
        return;
      }
    }
    const id = ids[grid.visibleStart];
    if (id !== undefined)
      Object.assign(memory, {
        anchor: {
          id,
          offset: grid.top - grid.rowTop(grid.visibleStart / grid.columns),
        },
      });
  }, [memory, grid, ids, restore, remember]);
  const pending = useRef<{ id: number; offset: number } | null>(null);
  const density = useDensityZoom(
    grid.node,
    grid.columns,
    () => {
      const top = grid.node?.scrollTop ?? grid.top;
      const row = grid.rowAt(top);
      const id = ids[row * grid.columns];
      if (id !== undefined)
        pending.current = { id, offset: top - grid.rowTop(row) };
    },
    enabled,
  );
  useLayoutEffect(() => {
    const anchor = pending.current;
    if (!anchor) return;
    pending.current = null;
    const index = ids.indexOf(anchor.id);
    if (index >= 0) {
      const row = Math.floor(index / grid.columns);
      const offset = Math.min(
        anchor.offset,
        grid.rowTop(row + 1) - grid.rowTop(row) - 1,
      );
      grid.setTop(grid.rowTop(row) + Math.max(0, offset));
    }
  }, [density, grid, ids]);
}
export function useDensityZoom(
  node: HTMLElement | null,
  columns: number,
  beforeChange?: () => void,
  enabled = true,
) {
  const [density, setDensity] = useUiPref("gridDensity");
  useWheelStep(node, (dir) => {
    if (!enabled) return;
    const current = density === "auto" ? columns : Number(density);
    const next = (
      dir > 0 ? (["8", "6", "5"] as const) : (["5", "6", "8"] as const)
    ).find((n) => (dir > 0 ? Number(n) < current : Number(n) > current));
    if (!next) return;
    beforeChange?.();
    setDensity(next);
  });
  return density;
}
