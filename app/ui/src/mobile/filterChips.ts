import type { Filters } from "./api";
import { mediaName } from "./tags";

export type MobileFilterChipKind = "include" | "exclude" | "condition";

export type MobileFilterChip = {
  key: string;
  kind: MobileFilterChipKind;
  label: string;
  removeLabel: string;
  remove: (filters: Filters) => Filters;
};

const statusLabels = {
  all: "全部",
  missing: "失效",
} as const;

export function buildMobileFilterChips(
  filters: Filters,
  tagNames: ReadonlyMap<number, string> = new Map(),
): MobileFilterChip[] {
  const chips: MobileFilterChip[] = [];

  if (filters.kind) {
    const label = `类型：${mediaName(filters.kind)}`;
    chips.push({
      key: `kind:${filters.kind}`,
      kind: "condition",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => ({ ...current, kind: undefined }),
    });
  }

  if (filters.status && filters.status !== "ok") {
    const label = `状态：${statusLabels[filters.status] ?? filters.status}`;
    chips.push({
      key: `status:${filters.status}`,
      kind: "condition",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => ({ ...current, status: undefined }),
    });
  }

  if (filters.unrated) {
    const label = "未评分";
    chips.push({
      key: "unrated",
      kind: "condition",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => ({ ...current, unrated: undefined }),
    });
  }

  if (filters.ratingMin != null) {
    const label = `评分 ≥ ${filters.ratingMin}`;
    chips.push({
      key: "ratingMin",
      kind: "condition",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => ({ ...current, ratingMin: undefined }),
    });
  }

  if (filters.ratingMax != null) {
    const label = `评分 ≤ ${filters.ratingMax}`;
    chips.push({
      key: "ratingMax",
      kind: "condition",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => ({ ...current, ratingMax: undefined }),
    });
  }

  for (const id of new Set(filters.includeTags ?? [])) {
    const name = tagNames.get(id) ?? `Tag #${id}`;
    const label = `包含：${name}`;
    chips.push({
      key: `include:${id}`,
      kind: "include",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => {
        const next = (current.includeTags ?? []).filter((item) => item !== id);
        return {
          ...current,
          includeTags: next.length ? next : undefined,
        };
      },
    });
  }

  for (const id of new Set(filters.excludeTags ?? [])) {
    const name = tagNames.get(id) ?? `Tag #${id}`;
    const label = `排除：${name}`;
    chips.push({
      key: `exclude:${id}`,
      kind: "exclude",
      label,
      removeLabel: `移除条件 ${label}`,
      remove: (current) => {
        const next = (current.excludeTags ?? []).filter((item) => item !== id);
        return {
          ...current,
          excludeTags: next.length ? next : undefined,
        };
      },
    });
  }

  return chips;
}

export function clearMobileFilters(
  filters: Filters,
  fallbackQuery?: string,
): Filters {
  return {
    q: filters.q ?? fallbackQuery,
    sort: filters.sort,
    desc: filters.desc,
    randomSeed: filters.randomSeed,
    seriesId: filters.seriesId,
    collectionId: filters.collectionId,
    expandAliases: filters.expandAliases,
  };
}
