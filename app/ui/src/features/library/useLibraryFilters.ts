import { useLayoutEffect, useMemo, useEffect, useState, useRef } from "react";

import { readScene } from "../../state/departure";
import { commands, type LibraryQuery, type TagDto } from "../../ipc";
import {
  defaultLibraryQuery,
  readLibraryQuery,
  readLibraryTagLabels,
  writeLibraryQuery,
  stageTagRemoval,
  useUiPref,
} from "../../state/uiPrefs";

const tagPageSize = 500;
type TagMode = "include" | "exclude";
export type SearchBase = { text: string; aliasOverride?: boolean };
type State = {
  collectionId?: number;
  aliasOverride?: boolean;
  query: LibraryQuery;
  tags: TagDto[];
  seriesName?: string;
  ready: boolean;
};

type RemovalResult = "rejected" | "deleted" | "unknown";
export type PrepareRemoval = (tag: TagDto) => {
  finish: (result: RemovalResult) => boolean;
  release: () => void;
};

export type TagChange = { from: TagDto; to: TagDto | null };

// 在补全行直接选包含或排除时，末词只是查找用，不能再叠加一层文字过滤。
function beforeTag(state: State, base: SearchBase) {
  const text = base.text || null;
  if (state.query.text === text && state.aliasOverride === base.aliasOverride)
    return state;
  return {
    ...state,
    query: { ...state.query, text },
    aliasOverride: base.aliasOverride,
  };
}

function withDraft(state: State, draft: string | undefined): State {
  if (draft === undefined) return state;
  const text = draft.trim() ? draft : null;
  if (text === state.query.text) return state;
  return {
    ...state,
    query: { ...state.query, text },
    aliasOverride: undefined,
  };
}

/** 当前筛选与前进、后退快照共用，避免恢复旧标签或已合并的编号。 */
export function syncFilterTag(state: State, { from, to }: TagChange): State {
  const { query, tags } = state;
  const affected = (id: number) => id === from.id || id === to?.id;
  if (
    !query.includeTags.some(affected) &&
    !query.excludeTags.some(affected) &&
    !tags.some((tag) => affected(tag.id))
  )
    return state;
  if (!to) {
    // 同号已换成别的名称或分类时，不让旧删除清掉新选择。
    if (
      tags.some(
        (tag) =>
          tag.id === from.id &&
          (tag.name !== from.name || tag.namespace !== from.namespace),
      )
    )
      return state;
    return {
      ...state,
      query: {
        ...query,
        includeTags: query.includeTags.filter((id) => !affected(id)),
        excludeTags: query.excludeTags.filter((id) => !affected(id)),
      },
      tags: tags.filter((tag) => !affected(tag.id)),
    };
  }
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

// 同一文档只绑定一个库。只合并同一轮 effect 内恢复和合集页面的读取，
// 后续增删、重排或刷新即使旧请求还没完成也要重新读取。
let loadingCollections: ReturnType<typeof commands.collectionsList> | undefined;
export function readCollections() {
  if (!loadingCollections) {
    loadingCollections = commands.collectionsList();
    queueMicrotask(() => {
      loadingCollections = undefined;
    });
  }
  return loadingCollections;
}

async function restore(
  query: LibraryQuery,
  labels: TagDto[],
  collectionId?: number,
): Promise<State> {
  const ids = [...query.includeTags, ...query.excludeTags];
  const [tags, roots, series, collections] = await Promise.allSettled([
    ids.length ? restoreTags(ids, labels) : [],
    query.rootId !== null ? commands.rootsList() : undefined,
    query.seriesId !== null ? restoreSeries(query.seriesId) : undefined,
    collectionId !== undefined ? readCollections() : undefined,
  ]);
  const invalid = new Set(
    tags.status === "fulfilled"
      ? tags.value.filter((item) => !item.valid).map((item) => item.id)
      : [],
  );
  return {
    collectionId:
      collections.status === "fulfilled" &&
      collections.value?.some((row) => row.id === collectionId)
        ? collectionId
        : undefined,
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

export function useLibraryFilters(notify?: (message: string) => void) {
  const [state, setState] = useState<State>(() => {
    const query = readLibraryQuery();
    const scene = readScene(query);
    // 这些字段只属于本库本代次的查询现场，不随偏好备份传播。
    if (query.sort === "random") query.randomSeed = scene.randomSeed ?? null;
    return {
      query,
      aliasOverride: scene.aliasOverride,
      collectionId: scene.collectionId,
      tags: readLibraryTagLabels(),
      ready:
        scene.collectionId === undefined &&
        query.rootId === null &&
        query.seriesId === null &&
        query.includeTags.length === 0 &&
        query.excludeTags.length === 0,
    };
  });
  const [removing, setRemoving] = useState(false);
  const locked = useRef(false);
  const uncertain = useRef(new Set<{ tag: TagDto }>());
  useLayoutEffect(
    () => () => {
      locked.current = false;
    },
    [],
  );
  // 仅本库当前窗口。超时不表示宿主撤销了命令；同号不同词仍可正常选择。
  function allowFilter(tag: TagDto) {
    if (locked.current) return false;
    for (const item of uncertain.current) {
      if (
        item.tag.id === tag.id &&
        item.tag.namespace === tag.namespace &&
        item.tag.name === tag.name
      ) {
        notify?.(
          "「" +
            tag.name +
            "」的删除结果仍未明确，暂时不能用于筛选。请重启应用后核对。",
        );
        return false;
      }
    }
    return true;
  }
  const { query, tags, seriesName, ready, collectionId } = state;
  // 草稿跨页保留，防抖到期或点击条件时才提交给列表。
  const [draft, setDraft] = useState<string>();
  const [hideMissing] = useUiPref("hideMissing");
  const [expand] = useUiPref("search.expandIp");
  const expandAliases = state.aliasOverride ?? expand === "true";
  const effective = useMemo(
    () => ({ ...query, expandAliases }),
    [query, expandAliases],
  );

  useEffect(() => {
    if (locked.current) return;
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
    void restore(query, tags, collectionId).then((restored) => {
      if (current)
        setState((prev) =>
          prev.query === query &&
          prev.tags === tags &&
          !prev.ready &&
          prev.collectionId === collectionId
            ? { ...prev, ...restored }
            : prev,
        );
    });
    return () => {
      current = false;
    };
  }, [query, tags, ready, collectionId]);

  // 输入与本次操作在同一步生效，避免先用旧词查一次，再被计时器补交。
  function commit(change?: (current: State) => State) {
    setDraft(undefined);
    setState((current) => {
      const next = withDraft(current, draft);
      return change ? change(next) : next;
    });
  }

  function update(fields: Partial<LibraryQuery>) {
    commit((state) => ({
      ...state,
      query: { ...state.query, ...fields },
      aliasOverride:
        fields.text === null
          ? undefined
          : "expandAliases" in fields
            ? fields.expandAliases
            : "text" in fields && fields.text !== state.query.text
              ? undefined
              : state.aliasOverride,
      seriesName: fields.seriesId === null ? undefined : state.seriesName,
    }));
  }

  // 点击时可能尚未提交输入。新词没有可复用的临时覆盖和已核验的合集现场。
  function historySnapshot(base?: SearchBase): State {
    if (base) return beforeTag(state, base);
    const next = withDraft(state, draft);
    return next === state ? state : { ...next, collectionId: undefined };
  }

  function setTag(tag: TagDto, mode: TagMode, base?: SearchBase) {
    commit((current) => {
      const state = base ? beforeTag(current, base) : current;
      if (
        (mode === "include"
          ? state.query.includeTags
          : state.query.excludeTags
        ).includes(tag.id)
      )
        return state;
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
    commit((state) => ({
      ...state,
      seriesName: name,
      query: { ...state.query, seriesId },
    }));
  }

  function showOnly(target: TagDto | { seriesId: number; name: string }) {
    if (!("seriesId" in target)) {
      setTag(target, "include");
      return;
    }
    setDraft(undefined);
    const { sort, descending, randomSeed } = query;
    setState({
      query: {
        ...defaultLibraryQuery,
        sort,
        descending,
        randomSeed,
        seriesId: target.seriesId,
      },
      seriesName: target.name,
      tags: [],
      ready: true,
    });
  }

  function reset(): State {
    const initial: State = {
      query: defaultLibraryQuery,
      tags: [],
      ready: true,
    };
    setDraft(undefined);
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
    historySnapshot,
    search: draft ?? query.text ?? "",
    setSearch: setDraft,
    commitSearch: () => commit(),
    defaultExpand: expand === "true",
    // 原生切换会捕获当前筛选。确认等待期间暂停旧快照的持久化与离库重写。
    removing,
    allowFilter,
    prepareTagRemoval(tag: TagDto) {
      if (locked.current) throw new Error("已有删除操作处理中");
      if (!ready) throw new Error("筛选未就绪");
      const restoreSaved = stageTagRemoval(query, tags, tag);
      locked.current = true;
      setRemoving(true);
      const operation = { tag };
      return {
        release: () => {
          uncertain.current.delete(operation);
        },
        finish(result: RemovalResult) {
          if (!locked.current) return false;
          locked.current = false;
          setRemoving(false);
          // 仅在确定拒绝时回滚本次临时修改，不能用旧查询覆盖等待期间的其他选择。
          if (result === "unknown") uncertain.current.add(operation);
          if (result === "rejected") restoreSaved();
          // 若防抖在锁内到期，解锁后补写最新现场。成功/未知的移除在同一事件内同步。
          setState((current) =>
            current === state
              ? current
              : { ...current, query: { ...current.query } },
          );
          return true;
        },
      };
    },
    syncTag(change: TagChange) {
      setState((current) => syncFilterTag(current, change));
    },
    request,
    restoreSnapshot(snapshot: State) {
      setDraft(undefined);
      // 默认对象是重置偏好的哨兵，历史恢复也需要持久化空筛选。
      setState({ ...snapshot, query: { ...snapshot.query } });
    },
    query: effective,
    forgetCollection(id: number) {
      setState((current) =>
        current.collectionId === id
          ? { ...current, collectionId: undefined }
          : current,
      );
    },
    associate(collectionId: number) {
      // 写入期间可能已经通过侧栏或历史切换到另一份筛选。
      setState((current) =>
        current === state ? { ...current, collectionId } : current,
      );
    },
    tags,
    seriesName,
    ready: ready && !removing,
    update,
    setTag,
    setSeries,
    showOnly,
    reset,
  };
}

export type LibraryFilters = ReturnType<typeof useLibraryFilters>;
