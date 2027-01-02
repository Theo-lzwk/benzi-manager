import {
  Fragment,
  useCallback,
  useState,
  useMemo,
  useLayoutEffect,
  useRef,
  type ReactNode,
} from "react";
import { TagWorkCount } from "./TagWorkCount";
import { Icon } from "../../components/Icon";
import {
  commands,
  type LocalTerm,
  type TagDto,
  type ReadingSettings,
  type TagCandidate,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import { usePageMemory, usePageState } from "../../state/pageMemory";
import {
  displayTagName,
  namespaces,
  normalizeTag,
  tagNames,
} from "../detail/tagNames";
import {
  scheduleRuleRead,
  ReadingControls,
  useReadingSettings,
  type Controls,
} from "./ReadingBlockActions";
import { NameToggle, Separated, Sources } from "./CandidateNames";
import "./readingManagement.css";

export type BlockView = { changed: () => void };
export type RawBlocks = {
  onFilterTag: (tag: TagDto) => void;
  rows: LocalTerm[];
  busy: boolean;
  direct: boolean;
  ready: boolean;
  clear: (terms: LocalTerm[]) => void;
};
type RawProps = { raw: RawBlocks; rawIssue: ReactNode; rawFailed: boolean };
type Block = ReadingSettings["blocks"][number];
type Row = {
  id: string;
  verified?: TagDto;
  name: string;
  namespace: string;
  sourceKey: boolean;
  terms: LocalTerm[];
  originals: string[];
  tags: Block[];
  aliases: string[];
  otherNames: string[];
};
const emptyTerms: LocalTerm[] = [];
const pageSize = 32;
function label(block: ReadingSettings["blocks"][number]) {
  const ns = namespaces.find((key) => key === block.namespace);
  return (ns ? tagNames[ns] : block.namespace || "未分类") + " · " + block.key;
}

export function BlockManagement({
  changed,
  revision,
  ...props
}: BlockView & RawProps & { revision: number }) {
  const reading = useReadingSettings(revision);
  const memory = usePageMemory();
  const [term, setTerm] = usePageState(
    "readingBlockedTerm",
    memory?.values.blockedTerms?.query ?? "",
  );
  const [limit, setLimit] = usePageState("readingBlockedLimit", pageSize);
  const focus = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    if (!memory?.top && document.activeElement === document.body)
      focus.current?.focus({ preventScroll: true });
  }, [memory]);
  const group = (controls?: Controls) => (
    <CombinedList
      {...props}
      controls={controls}
      reading={reading}
      focus={focus}
      term={term}
      limit={limit}
      setTerm={setTerm}
      setLimit={setLimit}
    />
  );
  return (
    <ReadingControls source={reading} changed={changed} fallback={group()}>
      {group}
    </ReadingControls>
  );
}

// 原词状态会覆盖歧义等信息。仅凭对照表的 target 不能认定屏蔽词已可靠挂接。
// 合用正式列表的批量凭据页，找到所需 ID 即停，超出三页仍独立展示，不向每行发请求。
function useLinkedTerms(
  blocks: Block[] | undefined,
  terms: LocalTerm[],
  complete: boolean,
) {
  const ids = useMemo(() => {
    const requested = new Set<number>();
    if (!complete) return requested;
    for (const block of blocks ?? [])
      if (block.tag !== null) requested.add(block.tag);
    for (const term of terms)
      if (term.status === "blocked" && term.target)
        requested.add(term.target.id);
    return requested;
  }, [blocks, terms, complete]);
  const active = useRef<AbortController>(null);
  const [start, setStart] = useState<{
    ids: Set<number>;
    matches: Map<number, TagCandidate>;
    cursor: number | null;
  }>();
  useLayoutEffect(
    () => () => {
      active.current?.abort();
    },
    [ids, start],
  );
  const load = useCallback(async () => {
    const request = new AbortController();
    active.current?.abort();
    active.current = request;
    const base = start?.ids === ids ? start : undefined;
    const matches = new Map<number, TagCandidate>(base?.matches);
    let cursor: number | null = base?.cursor ?? null;
    for (let page = 0; page < 3 && matches.size < ids.size; page++) {
      const result: Awaited<ReturnType<typeof commands.tagsCandidates>> =
        await commands.tagsCandidates({
          namespace: null,
          query: null,
          cursor,
          limit: 200,
        });
      if (request.signal.aborted) break;
      for (const candidate of result.items) {
        const { tag } = candidate.usage;
        if (ids.has(tag.id)) matches.set(tag.id, candidate);
      }
      cursor = result.next;
      if (cursor === null) break;
    }
    return {
      ids,
      matches,
      cursor: matches.size < ids.size ? cursor : null,
      terms,
      blocks,
    };
  }, [ids, start, terms, blocks]);
  const index = useResource(load, 0, scheduleRuleRead);
  const page = index.value?.ids === ids ? index.value : undefined;
  return {
    page: page ?? (index.error || !ids.size ? undefined : index.value),
    error: index.error,
    reload: () => {
      // 续页冲突时游标和此前的关联凭据同时失效。首批失败时也要触发重新加载。
      setStart(undefined);
      index.reload();
    },
    verifying: !!ids.size && !page && !index.error,
    more: page?.cursor != null ? () => setStart(page) : undefined,
    busy: !!page && page === start,
  };
}

function collect(
  blocks: Block[],
  targets: ReadingSettings["targets"],
  terms: LocalTerm[],
  matches?: Map<number, TagCandidate>,
) {
  const known = new Map(
    targets.map((t) => [t.tag, { name: t.name, namespace: t.namespace }]),
  );

  const grouped = new Map<string, Row>();
  function get(
    id: string,
    name: string,
    namespace: string,
    sourceKey: boolean,
    candidate?: TagCandidate,
  ) {
    let row = grouped.get(id);
    if (!row) {
      const patterns = new Set(candidate?.usage.aliases.map((a) => a.pattern));
      row = {
        id,
        name,
        namespace,
        sourceKey,
        tags: [],
        terms: [],
        verified: candidate?.usage.tag,
        originals: candidate?.rawTags ?? [],
        aliases: [...patterns],
        otherNames: [...new Set(candidate?.usage.otherNames)].filter(
          (word) => !patterns.has(word),
        ),
      };
      grouped.set(id, row);
    }
    return row;
  }
  for (const block of blocks) {
    const candidate = block.tag !== null ? matches?.get(block.tag) : undefined;
    const target =
      candidate?.usage.tag ??
      (block.tag !== null ? known.get(block.tag) : undefined);
    const id = block.tag !== null ? "tag-" + block.tag : "block-" + block.id;
    get(
      id,
      target?.name ?? block.key,
      target?.namespace ?? block.namespace,
      !target,
      candidate,
    ).tags.push(block);
  }
  for (const term of terms) {
    if (term.status !== "blocked") continue;
    const { target } = term;
    const candidate = target ? matches?.get(target.id) : undefined;
    const tag = candidate?.usage.tag;
    if (
      candidate &&
      target &&
      tag &&
      target.namespace === tag.namespace &&
      target.name === tag.name &&
      candidate.rawTags.includes(term.rawTag)
    ) {
      get(
        "tag-" + tag.id,
        tag.name,
        tag.namespace,
        false,
        candidate,
      ).terms.push(term);
    } else {
      const row = get(
        "raw-" + term.rawTag,
        term.name || term.rawTag,
        term.namespace ?? "",
        !term.name,
      );
      row.originals.push(term.rawTag);
      row.terms.push(term);
    }
  }
  return [...grouped.values()];
}

// 来源是原词身份的一部分。未挂接时名称也可能直接回退到带前缀的原词。
function spelling(namespace: string, raw: string) {
  const colon = raw.indexOf(":");
  const start = colon > 0 ? colon + 1 : 0;
  return raw.slice(0, start) + displayTagName(namespace, raw.slice(start));
}

function category(namespace: string) {
  const ns = namespaces.find((key) => key === namespace);
  return ns ? tagNames[ns] : namespace || "未分类";
}

function CombinedList({
  controls,
  raw,
  rawIssue,
  rawFailed,
  reading,
  focus,
  term,
  setTerm,
  limit,
  setLimit,
}: RawProps & {
  term: string;
  setTerm: (term: string) => void;
  limit: number;
  setLimit: (n: number) => void;
  controls?: Controls;
  reading: ReturnType<typeof useReadingSettings>;
  focus: React.RefObject<HTMLInputElement | null>;
}) {
  const [expanded, setExpanded] = useState<string>();
  const query = normalizeTag(term);
  const settings = controls?.settings;
  const blocks = settings?.blocks;
  const hasTerms = !rawIssue && (!!controls || reading.readError);
  const terms = hasTerms ? raw.rows : emptyTerms;
  const lookup = useLinkedTerms(blocks, terms, !!settings && !rawIssue);
  // 批量核对时保留上次完整行，禁用写入；不能拿旧别名去拼新规则或重放旧确认。
  const staged = lookup.verifying ? lookup.page : undefined;
  const displayTerms = staged?.terms ?? terms;
  const displayBlocks = staged?.blocks ?? blocks;
  const matches = lookup.page?.matches;
  const rows = useMemo(
    () =>
      collect(
        displayBlocks ?? [],
        settings?.targets ?? [],
        displayTerms,
        matches,
      ),
    [displayBlocks, settings?.targets, displayTerms, matches],
  );
  const initialRead = lookup.verifying && !lookup.page;
  const visible = useMemo(
    () =>
      query
        ? rows.filter((row) =>
            [
              row.name,
              row.namespace,
              category(row.namespace),
              ...row.aliases,
              ...row.otherNames,
              ...row.originals,
              ...row.tags.map(label),
              ...row.terms.flatMap((item) => [
                item.rawTag,
                item.name,
                item.translation ?? "",
                ...item.candidates.map((t) => t.name),
              ]),
            ].some((word) => normalizeTag(word).includes(query)),
          )
        : rows,
    [rows, query],
  );
  const blocked = raw.rows.filter((t) => t.status === "blocked");
  function count(value: number | undefined) {
    return value === undefined ? "读取中" : value + " 条";
  }
  const rawCount =
    raw.ready && !lookup.verifying
      ? count(blocked.length)
      : rawFailed
        ? "读取失败"
        : "读取中";
  const tagCount = reading.readError
    ? "读取失败"
    : count(reading.loading || lookup.verifying ? undefined : blocks?.length);
  // 批量恢复沿用原词逐项匹配，命中同组别名不能默认选择未匹配的原词。
  const subset = visible
    .flatMap((row) => row.terms)
    .filter(
      (item) =>
        !query ||
        [
          item.rawTag,
          item.name,
          item.target?.name,
          item.translation,
          ...item.candidates.map((t) => t.name),
        ].some((value) => value && normalizeTag(value).includes(query)),
    );
  const busy = !!controls?.busy;
  const ready =
    raw.ready &&
    !!controls &&
    !reading.loading &&
    !lookup.verifying &&
    !reading.readError;
  return (
    <div aria-label="本库屏蔽名单" className="tag-list-panel combined-blocks">
      <div className="tag-settings-filters">
        <input
          ref={focus}
          type="search"
          aria-label="查找屏蔽记录"
          placeholder="搜索标签、原词、分类或模糊关键词"
          value={term}
          onChange={(event) => {
            setTerm(event.currentTarget.value);
            setLimit(pageSize);
          }}
        />
        <small className="tag-settings-hint">
          <span role="status" aria-label="标签屏蔽">
            {tagCount}
          </span>{" "}
          标签 ·{" "}
          <span role="status" aria-label="原词屏蔽">
            {rawCount}
          </span>{" "}
          原词
        </small>
        {ready && subset.length > 1 && (
          <button disabled={raw.busy || busy} onClick={() => raw.clear(subset)}>
            恢复筛选出的原词（{subset.length}）
          </button>
        )}
      </div>
      {lookup.verifying && <p role="status">核对正式标签写法…</p>}
      {lookup.more && (
        <button disabled={lookup.busy} onClick={lookup.more}>
          {lookup.busy ? "正在继续核对…" : "继续核对写法"}
        </button>
      )}
      {lookup.error && (
        <button onClick={lookup.reload}>重试读取正式标签写法</button>
      )}
      {rawIssue}
      {!visible.length && ready && (
        <p role="status">
          {query ? "没有符合条件的屏蔽记录。" : "暂无屏蔽记录。"}
        </p>
      )}
      {!initialRead && visible.length > 0 && (
        <table aria-label="屏蔽名单" className="tag-table existing-tags">
          <thead>
            <tr>
              <th>分类</th>
              <th>显示名称</th>
              <th>屏蔽对象与操作</th>
            </tr>
          </thead>
          <tbody>
            {visible.slice(0, limit).map((row) => {
              const open = expanded === row.id;
              const originals = row.originals;
              const displayName = row.sourceKey
                ? spelling(row.namespace, row.name)
                : displayTagName(row.namespace, row.name);
              const formatOther = (word: string) =>
                displayTagName(row.namespace, word);
              // 按原值去重后再格式化。来源写法优先，展开时仍按各栏原值展示。
              const sources = new Set([
                ...originals,
                ...row.tags.map((t) => t.key),
              ]);
              const aliases = new Set(row.aliases);
              const summary = new Set([
                ...sources,
                ...aliases,
                ...row.otherNames,
              ]);
              summary.delete(row.name);

              return (
                <Fragment key={row.id}>
                  <tr data-scroll-anchor={"blocked-" + row.id}>
                    <td>
                      {category(row.namespace)}
                      {row.verified && row.verified.workCount > 0 && (
                        <div>
                          <TagWorkCount
                            tag={row.verified}
                            onFilterTag={raw.onFilterTag}
                            disabled={busy || raw.busy || lookup.verifying}
                          />
                        </div>
                      )}
                    </td>
                    <td className="formal-cell">
                      <NameToggle
                        name={displayName}
                        label={
                          category(row.namespace) +
                          "：" +
                          displayName +
                          " 的写法"
                        }
                        expanded={open}
                        toggle={() => setExpanded(open ? undefined : row.id)}
                        summary={[...summary]
                          .map((word) =>
                            sources.has(word)
                              ? spelling(row.namespace, word)
                              : aliases.has(word)
                                ? word
                                : formatOther(word),
                          )
                          .join(" | ")}
                      />
                    </td>
                    <td>
                      {row.tags.map((block) => {
                        const name = label(block);
                        return (
                          <div className="restore-item" key={"tag-" + block.id}>
                            <span id={"blocked-name-" + block.id}>
                              标签 · {name}
                            </span>
                            <button
                              disabled={
                                busy || reading.loading || lookup.verifying
                              }
                              aria-label={"解除屏蔽 " + block.key}
                              aria-describedby={"blocked-name-" + block.id}
                              onClick={() =>
                                controls?.prepare(
                                  { kind: "unblock", id: block.id },
                                  "解除本库屏蔽",
                                  "确认解除",
                                  <>
                                    <p>{name}</p>
                                    <p>
                                      只解除这条标签屏蔽，后续按本库规则重新判断。不会批量添加、改动已有标签或解除本作忽略和移除记录。
                                    </p>
                                    <p>不影响按原词设置的屏蔽。</p>
                                  </>,
                                )
                              }
                            >
                              <Icon name="reset" />
                              解除屏蔽
                            </button>
                          </div>
                        );
                      })}
                      {row.terms.map((item) => (
                        <div
                          className="restore-item"
                          key={"raw-" + item.rawTag}
                        >
                          <span title={item.rawTag}>原词 · {item.rawTag}</span>
                          <button
                            disabled={raw.busy || busy}
                            data-tag-direct-write={raw.direct || undefined}
                            aria-label={"取消屏蔽 " + item.rawTag}
                            onClick={() => {
                              if (!lookup.verifying) raw.clear([item]);
                            }}
                          >
                            <Icon name="eye" />
                            取消屏蔽
                          </button>
                        </div>
                      ))}
                    </td>
                  </tr>
                  {open && (
                    <tr className="formal-detail">
                      <td colSpan={3}>
                        <dl className="tag-spellings">
                          <dt>次级 Tag</dt>
                          <dd>
                            <Sources
                              preserveSource
                              words={originals}
                              render={(_, word) =>
                                displayTagName(row.namespace, word)
                              }
                            />

                            {!originals.length && (
                              <Separated
                                words={row.tags.map((t) => t.key)}
                                render={(word) => spelling(row.namespace, word)}
                              />
                            )}
                          </dd>
                          {!!row.otherNames.length && (
                            <>
                              <dt>其他名字</dt>
                              <dd>
                                <Separated
                                  words={row.otherNames}
                                  render={formatOther}
                                />
                              </dd>
                            </>
                          )}
                          <dt>模糊关键词</dt>
                          <dd>
                            {row.aliases.length ? (
                              <Separated words={row.aliases} />
                            ) : (
                              "—"
                            )}
                          </dd>
                        </dl>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      )}
      {!!visible.length && (
        <p role="status">
          显示 {Math.min(limit, visible.length)} / {visible.length} 项
        </p>
      )}
      {visible.length > limit && (
        <button onClick={() => setLimit(limit + pageSize)}>
          加载更多屏蔽记录
        </button>
      )}
    </div>
  );
}
