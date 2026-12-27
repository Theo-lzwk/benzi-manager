import { useMemo, useEffect, useState } from "react";
import { commands, type LibraryQuery, type TagDto } from "../../ipc";
import {
  defaultLibraryQuery,
  readLibraryQuery,
  readLibraryTagLabels,
  writeLibraryQuery,
  useUiPref,
} from "../../state/uiPrefs";

const tagPageSize = 500;
type TagMode = "include" | "exclude";
type State = {
  collectionId?: number;
  aliasOverride?: boolean;
  query: LibraryQuery;
  tags: TagDto[];
  seriesName?: string;
  ready: boolean;
};

export type TagChange = { from: TagDto; to: TagDto };

/** 当前筛选与前进、后退快照共用，避免恢复旧标签或已合并的编号。 */
export function syncFilterTag(state: State, { from, to }: TagChange): State {
  const { query, tags } = state;
  const affected = (id: number) => id === from.id || id === to.id;
  if (
    !query.includeTags.some(affected) &&
    !query.excludeTags.some(affected) &&
    !tags.some((tag) => affected(tag.id))
  )
    return state;
  const resolve = (id: number) => (id === from.id ? to.id : id);
  const included = new Set(query.includeTags.map(resolve));
  // 与 readLibraryQuery 保持一致，合并后包含和排除发生冲突时优先包含。
  const excluded = new Set(query.excludeTags.map(resolve));
  if (included.has(to.id)) excluded.delete(to.id);
  return {
    ...state,
    query: { ...query, includeTags: [...included], excludeTags: [...excluded] },
    tags: [...tags.filter((tag) => !affected(tag.id)), to],
  };
}

async function restoreTags(ids: number[], labels: TagDto[]) {
  const known = new Map(labels.map((tag) => [tag.id, tag]));
  const missingLabel = ids.some((id) => !known.has(id));
  const catalog = missingLabel
    ? await commands.tagsList({
        namespace: null,
        prefix: null,
        limit: tagPageSize,
      })
    : [];
  const catalogById = new Map(catalog.map((tag) => [tag.id, tag]));
  return Promise.all(
    ids.map(async (id) => {
      const hint = known.get(id);
      try {
        const tag = hint
          ? (
              await commands.tagsList({
                namespace: hint.namespace,
                prefix: hint.name,
                limit: tagPageSize,
              })
            ).find((match) => match.id === id)
          : catalogById.get(id);
        if (tag) return { id, tag, valid: true };
        if (!hint && catalog.length < tagPageSize) return { id, valid: false };
        // 标签目录没有按 ID 查询的接口。用作品确认可能排在目录页后的标签。
        const result = await commands.libraryQuery({
          ...defaultLibraryQuery,
          includeTags: [id],
        });
        const first = result.ids[0];
        if (first === undefined) return { id, valid: false };
        const work = await commands.workGet({ workId: first });
        return {
          id,
          tag: work.tags.find((entry) => entry.tag.id === id)?.tag ?? hint,
          valid: true,
        };
      } catch {
        return { id, tag: hint, valid: true };
      }
    }),
  );
}

async function restoreSeries(seriesId: number) {
  // 计数只返回前 30 个系列，用精确的系列条件查找作品，再读取系列名。
  const { ids } = await commands.libraryQuery({
    ...defaultLibraryQuery,
    seriesId,
  });
  const first = ids[0];
  if (first === undefined) return null;
  const work = await commands.workGet({ workId: first });
  return work.series.find((series) => series.seriesId === seriesId)?.name;
}

async function restore(query: LibraryQuery, labels: TagDto[]): Promise<State> {
  const ids = [...query.includeTags, ...query.excludeTags];
  const [tags, roots, series] = await Promise.allSettled([
    ids.length ? restoreTags(ids, labels) : [],
    query.rootId !== null ? commands.rootsList() : undefined,
    query.seriesId !== null ? restoreSeries(query.seriesId) : undefined,
  ]);
  const invalid = new Set(
    tags.status === "fulfilled"
      ? tags.value.filter((item) => !item.valid).map((item) => item.id)
      : [],
  );
  return {
    query: {
      ...query,
      includeTags: query.includeTags.filter((id) => !invalid.has(id)),
      excludeTags: query.excludeTags.filter((id) => !invalid.has(id)),
      rootId:
        roots.status === "fulfilled" &&
        roots.value?.every(({ id }) => id !== query.rootId)
          ? null
          : query.rootId,
      seriesId:
        series.status === "fulfilled" && series.value === null
          ? null
          : query.seriesId,
    },
    tags:
      tags.status === "fulfilled"
        ? tags.value.flatMap(({ tag, valid }) => (valid && tag ? [tag] : []))
        : labels,
    seriesName:
      series.status === "fulfilled" ? (series.value ?? undefined) : undefined,
    ready: true,
  };
}

export function useLibraryFilters() {
  const [state, setState] = useState<State>(() => {
    const query = readLibraryQuery();
    return {
      query,
      tags: readLibraryTagLabels(),
      ready:
        query.rootId === null &&
        query.seriesId === null &&
        query.includeTags.length === 0 &&
        query.excludeTags.length === 0,
    };
  });
  const { query, tags, seriesName, ready } = state;
  const [hideMissing] = useUiPref("hideMissing");
  const [expand] = useUiPref("search.expandIp");
  const expandAliases = state.aliasOverride ?? expand === "true";
  const effective = useMemo(
    () => ({ ...query, expandAliases }),
    [query, expandAliases],
  );

  useEffect(() => {
    if (ready) {
      if (query === defaultLibraryQuery) return;
      const selected = new Set([...query.includeTags, ...query.excludeTags]);
      writeLibraryQuery(
        query,
        tags.filter(({ id }) => selected.has(id)),
      );
      return;
    }
    let current = true;
    void restore(query, tags).then((restored) => {
      if (current) setState(restored);
    });
    return () => {
      current = false;
    };
  }, [query, tags, ready]);

  function update(fields: Partial<LibraryQuery>) {
    setState((state) => ({
      ...state,
      query: { ...state.query, ...fields },
      aliasOverride:
        fields.expandAliases ??
        ("text" in fields ? undefined : state.aliasOverride),
      seriesName: fields.seriesId === null ? undefined : state.seriesName,
    }));
  }

  function setTag(tag: TagDto, mode: TagMode) {
    setState((state) => {
      const includeTags = state.query.includeTags.filter((id) => id !== tag.id);
      const excludeTags = state.query.excludeTags.filter((id) => id !== tag.id);
      (mode === "include" ? includeTags : excludeTags).push(tag.id);
      return {
        ...state,
        tags: [...state.tags.filter(({ id }) => id !== tag.id), tag],
        query: { ...state.query, includeTags, excludeTags },
      };
    });
  }

  function setSeries(seriesId: number | null, name?: string) {
    setState((state) => ({
      ...state,
      seriesName: name,
      query: { ...state.query, seriesId },
    }));
  }

  function showOnly(target: TagDto | { seriesId: number; name: string }) {
    const { sort, descending, randomSeed } = query;
    const base = { ...defaultLibraryQuery, sort, descending, randomSeed };
    setState(
      "seriesId" in target
        ? {
            query: { ...base, seriesId: target.seriesId },
            seriesName: target.name,
            tags: [],
            ready: true,
          }
        : {
            query: { ...base, includeTags: [target.id] },
            tags: [target],
            ready: true,
          },
    );
  }

  function reset(): State {
    const initial: State = {
      query: defaultLibraryQuery,
      tags: [],
      ready: true,
    };
    setState(initial);
    return initial;
  }

  const request = useMemo<LibraryQuery>(
    () =>
      hideMissing === "true" && effective.status === "all"
        ? { ...effective, status: "ok" }
        : effective,
    [hideMissing, effective],
  );

  return {
    snapshot: state,
    syncTag(change: TagChange) {
      setState((current) => syncFilterTag(current, change));
    },
    request,
    restoreSnapshot(snapshot: State) {
      // 默认对象是重置偏好的哨兵，历史恢复也需要持久化空筛选。
      setState({ ...snapshot, query: { ...snapshot.query } });
    },
    query: effective,
    associate(collectionId: number) {
      // 写入期间可能已经通过侧栏或历史切换到另一份筛选。
      setState((current) =>
        current === state ? { ...current, collectionId } : current,
      );
    },
    tags,
    seriesName,
    ready,
    update,
    setTag,
    setSeries,
    showOnly,
    reset,
  };
}

export type LibraryFilters = ReturnType<typeof useLibraryFilters>;
