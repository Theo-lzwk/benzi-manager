import { cleanWorkTitle } from "../../components/cleanTitle";
import { Icon } from "../../components/Icon";
import {
  useEffect,
  useLayoutEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type GalleryCandidate,
  type WorkCard,
  type WorkDetail,
  type MetadataCandidateDto,
  type WorkId,
  type MetadataPreviewDto,
  type MetadataSearchResult,
  type PluginSourceDto,
  type WorkOnlineRefDto,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import "./lookup.css";

function stripRoundEdge(title: string, fromEnd = false) {
  const [open, close] = fromEnd ? [")）", "(（"] : ["(（", ")）"];
  let depth = 0;
  let consumed = 0;
  for (let offset = 0; offset < title.length; offset++) {
    const index = fromEnd ? title.length - 1 - offset : offset;
    const char = title.charAt(index);
    if (open.includes(char)) {
      depth++;
    } else if (depth > 0 && close.includes(char)) {
      depth--;
      if (depth === 0) consumed = offset + 1;
    } else if (depth === 0 && char.trim()) {
      break;
    }
  }
  return (
    fromEnd ? title.slice(0, title.length - consumed) : title.slice(consumed)
  ).trim();
}

function clean(title: string) {
  const stripped = title
    .replace(/\[[^\]]*\]|【[^】]*】|［[^］]*］/gu, " ")
    .replace(/\s+/gu, " ")
    .trim();
  const core = stripRoundEdge(stripRoundEdge(stripped), true);
  return core || stripped || title.trim();
}

// 用相邻字符对的 Dice 系数衡量标题相似度。
function similarity(a: string, b: string) {
  const key = (s: string) =>
    clean(s)
      .normalize("NFKC")
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]/gu, "");
  const x = key(a),
    y = key(b);
  if (!x || !y) return 0;
  if (x === y) return 1;
  if (x.length < 2 || y.length < 2) return 0;
  const pairs = new Map<string, number>();
  for (let i = 1; i < x.length; i++) {
    const pair = x.slice(i - 1, i + 1);
    pairs.set(pair, (pairs.get(pair) ?? 0) + 1);
  }
  let common = 0;
  for (let i = 1; i < y.length; i++) {
    const pair = y.slice(i - 1, i + 1),
      n = pairs.get(pair) ?? 0;
    if (n) {
      common++;
      pairs.set(pair, n - 1);
    }
  }
  return (2 * common) / (x.length + y.length - 2);
}

export function rank(
  candidates: GalleryCandidate[],
  card: Pick<WorkCard, "title" | "pageCount">,
) {
  return candidates
    .map((item) => {
      const delta = Math.abs(item.pages - card.pageCount);
      return {
        item,
        tier:
          card.pageCount > 0 && delta === 0
            ? 0
            : card.pageCount > 0 && delta <= 2
              ? 1
              : 2,
        score: similarity(card.title, item.title),
      };
    })
    .sort((a, b) => a.tier - b.tier || b.score - a.score);
}

type Props = { ids: WorkId[]; batch?: boolean; changed?: () => void };

async function availability() {
  const settings = await commands.onlineSettingsGet();
  if (settings.enabled) return "online";
  const packs = await commands.offlinePacksList();
  if (!packs?.some((p) => p.installed)) return null;
  const state = await commands.pluginsList();
  return state.plugins.some(
    (p) =>
      p.enabled &&
      p.offline &&
      packs.some((pack) => pack.id === p.id && pack.installed),
  )
    ? "offline"
    : null;
}
async function batchAvailability() {
  return (await commands.onlineSettingsGet()).enabled ? "online" : null;
}
export function OnlineLookup({
  ids,
  batch,
  changed,
  onOpenChange,
}: Props & { onOpenChange?: (open: boolean) => void }) {
  const settings = useResource(batch ? batchAvailability : availability);
  const [queue, setQueue] = useState<WorkId[]>();
  if (!settings.value) return null;
  const Dialog = batch ? LookupDialog : SingleLookup;
  return (
    <>
      <button
        aria-label={batch ? "在线查找 Tag" : undefined}
        type="button"
        onClick={() => {
          onOpenChange?.(true);
          setQueue([...ids]);
        }}
      >
        {batch ? (
          <>
            <Icon name="onlineLookup" />
            在线查找
          </>
        ) : settings.value === "offline" ? (
          "离线查找"
        ) : (
          "在线查找"
        )}
      </button>
      {queue && (
        <Dialog
          ids={queue}
          batch={batch}
          changed={changed}
          close={() => {
            onOpenChange?.(false);
            setQueue(undefined);
          }}
        />
      )}
    </>
  );
}

function LookupDialog({
  ids,
  batch,
  changed,
  close,
}: Props & { close: () => void }) {
  const stopped = useRef(false);
  const skipAll = useRef(false);
  const [index, setIndex] = useState(0);
  const [card, setCard] = useState<WorkCard>();
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(0);
  const [error, setError] = useState("");
  const [link, setLink] = useState("");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<ReturnType<typeof rank>>();
  const [selected, setSelected] = useState<GalleryCandidate>();
  const [manual, setManual] = useState(false);
  const [searchMode, setSearchMode] = useState(false);
  const cancel = () => {
    stopped.current = true;
    close();
  };
  const complete = index === ids.length;

  async function advance(from: number) {
    setBusy(true);
    setError("");
    setManual(false);
    try {
      for (let i = from; i < ids.length && !stopped.current; i++) {
        setIndex(i);
        setCard(undefined);
        setLink("");
        setResults(undefined);
        setSelected(undefined);
        setSearchMode(false);
        const workId = ids[i];
        const current = (await commands.workGet({ workId })).card;
        if (stopped.current) return;
        setCard(current);
        setQuery(clean(current.title));
        if (await commands.galleryFetch({ workId, link: null })) {
          if (stopped.current) return;
          changed?.();
          setDone((v) => v + 1);
        } else if (!skipAll.current) {
          setManual(true);
          return;
        }
      }
      setIndex(ids.length);
    } catch (e) {
      setError(toIpcError(e).message);
      setManual(true);
    } finally {
      setBusy(false);
    }
  }
  const begin = useEffectEvent(() => void advance(0));
  useEffect(() => {
    stopped.current = false;
    // 延后到本次挂载稳定，避免严格模式重复发起查询。
    const start = setTimeout(() => begin(), 0);
    return () => {
      clearTimeout(start);
      stopped.current = true;
    };
  }, []);

  async function search() {
    if (!card) return;
    setBusy(true);
    setError("");
    setSelected(undefined);
    setResults(undefined);
    try {
      const list = rank(
        await commands.gallerySearch({ query: query.trim() }),
        card,
      );
      setResults(list);
      if (list.length === 1 && list[0].tier === 0 && list[0].score >= 0.9)
        setSelected(list[0].item);
    } catch (e) {
      const err = toIpcError(e);
      setError(
        err.code === "region_blocked"
          ? "E-Hentai 在你所在的地区不可用（HTTP 451）。可以改用粘贴画廊链接。"
          : (err.code === "parse_failed" ? "" : err.message + "。") +
              "搜索失败，可以改为粘贴画廊链接",
      );
    } finally {
      setBusy(false);
    }
  }
  async function applyGallery() {
    if (!card) return;
    const url =
      searchMode && selected
        ? "https://e-hentai.org/g/" + selected.gid + "/" + selected.token + "/"
        : link.trim();
    setBusy(true);
    setError("");
    try {
      await commands.galleryFetch({ workId: card.id, link: url });
      if (stopped.current) return;
      changed?.();
      setDone((v) => v + 1);
      await advance(index + 1);
    } catch (e) {
      const err = toIpcError(e);
      setError(
        err.code === "invalid_argument"
          ? "画廊链接无效，请检查后重试"
          : err.message,
      );
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="在线查找 Tag" className="gallery-lookup" onClose={cancel}>
      <h2>在线查找 Tag</h2>
      {batch && (
        <>
          <progress value={index} max={ids.length} />
          <span>
            已处理 {index} / {ids.length}
          </span>
        </>
      )}
      {complete ? (
        <>
          <p role="status">
            已查找 {done} 本，跳过 {ids.length - done} 本
          </p>
          {!batch && (
            <button
              onClick={() => {
                setIndex(0);
                setDone(0);
                setManual(true);
                setLink("");
                setResults(undefined);
                setSelected(undefined);
                setSearchMode(false);
              }}
            >
              换一个画廊
            </button>
          )}
          <div className="dialog-actions">
            <button onClick={cancel}>完成</button>
          </div>
        </>
      ) : (
        <>
          {card && (
            <div className="metadata-local">
              <LocalTitle title={card.title} pages={card.pageCount} />
            </div>
          )}
          {busy && <p role="status">正在查找…</p>}
          {error && <p role="alert">{error}</p>}
          {manual && card && (
            <fieldset disabled={busy}>
              <p>
                仅向
                E-Hentai（e-hentai.org、api.e-hentai.org）发送已确认的搜索词或画廊编号和令牌。
              </p>
              <div>
                {["粘贴链接", "按标题搜索"].map((label, i) => (
                  <button
                    key={label}
                    aria-pressed={searchMode === !!i}
                    onClick={() => {
                      setSearchMode(!!i);
                      setError("");
                    }}
                  >
                    {label}
                  </button>
                ))}
              </div>
              {searchMode ? (
                <>
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      void search();
                    }}
                  >
                    <input
                      aria-label="搜索词"
                      value={query}
                      onChange={(e) => {
                        setQuery(e.target.value);
                        setResults(undefined);
                        setSelected(undefined);
                      }}
                    />
                    <button disabled={!query.trim()}>搜索</button>
                  </form>
                  {results?.length === 0 && <p>没有找到画廊</p>}
                  {results?.map(({ item, tier }) => (
                    <label key={item.gid}>
                      <input
                        type="radio"
                        name="gallery"
                        checked={selected === item}
                        onChange={() => setSelected(item)}
                      />
                      <span title={item.title}>
                        {item.title}
                        <br />
                        <small>
                          {item.pages} 页 {item.language} {item.uploaded}
                        </small>{" "}
                        {tier === 0 && <strong>页数一致</strong>}
                      </span>
                    </label>
                  ))}
                </>
              ) : (
                <input
                  aria-label="画廊链接"
                  placeholder="https://e-hentai.org/g/…"
                  value={link}
                  onChange={(e) => setLink(e.target.value)}
                />
              )}
              <button
                disabled={searchMode ? !selected : !link.trim()}
                onClick={() => void applyGallery()}
              >
                使用
              </button>
            </fieldset>
          )}
          <div className="dialog-actions">
            {batch && !busy && (
              <>
                <button onClick={() => void advance(index + 1)}>跳过</button>
                <button
                  onClick={() => {
                    skipAll.current = true;
                    void advance(index + 1);
                  }}
                >
                  全部跳过需要选择的
                </button>
              </>
            )}
            <button onClick={cancel}>取消</button>
          </div>
        </>
      )}
    </Modal>
  );
}

export function providerName(id: string) {
  return (
    (
      {
        offline_eh: "离线数据包 (E-Hentai)",
        local: "本地元数据",
        eh: "E-Hentai",
        chaika: "Chaika",
        hitomi: "Hitomi",
      } as Record<string, string>
    )[id] ?? id
  );
}

const statusLabels = {
  new: "新增",
  existing: "已有",
  pending: "已在待确认",
  rejected: "已拒绝/忽略",
  skipped: "不导入",
};
type Reference = Pick<
  WorkOnlineRefDto,
  "provider" | "externalId" | "extraJson"
>;
function referenceLabel(ref: Reference) {
  if (ref.provider === "eh" && ref.extraJson) {
    try {
      const extra: unknown = JSON.parse(ref.extraJson);
      if (
        extra &&
        typeof extra === "object" &&
        "token" in extra &&
        typeof extra.token === "string"
      )
        return "#" + ref.externalId + " / " + extra.token;
    } catch {
      return "#" + ref.externalId + "（令牌无效）";
    }
  }
  return "#" + ref.externalId;
}
function LocalTitle({ title, pages }: { title: string; pages?: number }) {
  const cleaned = cleanWorkTitle(title);
  return (
    <>
      <strong>{cleaned}</strong>
      {pages !== undefined && <span> · {pageCountLabel(pages)}</span>}
      {cleaned !== title && (
        <details>
          <summary>完整标题</summary>
          {title}
        </details>
      )}
    </>
  );
}

function LocalReference({ detail }: { detail: WorkDetail }) {
  const labels = {
    author: "作者",
    circle: "社团",
    ip: "原作",
    language: "语言",
  };
  return (
    <section className="metadata-local" aria-label="本地参考">
      <LocalTitle title={detail.card.title} />
      <div className="metadata-row">
        <b>本地参考 · {pageCountLabel(detail.card.pageCount)}</b>
        {Object.entries(labels).map(([namespace, label]) => {
          const names = detail.tags
            .filter(({ tag }) => tag.namespace === namespace)
            .map(({ tag }) => tag.name);
          return names.length ? (
            <span key={namespace}>
              {label} {names.join("、")}
            </span>
          ) : null;
        })}
      </div>
    </section>
  );
}

function pageCountLabel(pages: number | null, local = 0) {
  if (pages === null || pages === 0) return "未知页数";
  if (local === 0) return `${pages} 页`;
  const difference = Math.abs(pages - local);
  return `${pages} 页 · ${difference ? `差 ${difference} 页` : "页数一致"}`;
}

function CandidateSummary({
  candidate: c,
  localPages,
}: {
  candidate: MetadataCandidateDto;
  localPages: number;
}) {
  const japanese = c.titleJpn?.trim();
  const priority = (tag: string) =>
    Number(/^(artist|group|parody|character|language):/i.test(tag));
  const tags = [...new Set(c.tagsPreview)]
    .sort((a, b) => priority(b) - priority(a))
    .slice(0, 8);
  return (
    <>
      <span className="metadata-row">
        <b className="metadata-source">{providerName(c.provider)}</b>
        <b>{pageCountLabel(c.pageCount, localPages)}</b>
        {c.language && <span>{c.language}</span>}
        {c.category && <span>{c.category}</span>}
        {c.relatedProviders.length > 0 && (
          <span>
            关联来源 {c.relatedProviders.map(providerName).join("、")}
          </span>
        )}
      </span>
      <strong>{c.title}</strong>
      {japanese && japanese !== c.title.trim() && <span>{japanese}</span>}
      {tags.length > 0 && (
        <span className="metadata-row metadata-badges">
          {tags.map((tag) => (
            <span key={tag}>{tag}</span>
          ))}
        </span>
      )}
    </>
  );
}

type PreviewTag = MetadataPreviewDto["tags"][number];

function splitTag(rawTag: string) {
  const i = rawTag.indexOf(":");
  return i < 0
    ? { namespace: "temp", raw: rawTag.trim() }
    : { namespace: rawTag.slice(0, i).trim(), raw: rawTag.slice(i + 1).trim() };
}

type CachedSearch = {
  query: string;
  providers: string[];
  result: MetadataSearchResult;
  at: number;
};
const searches = new Map<WorkId, CachedSearch>();

export function clearLookupCacheForTests() {
  searches.clear();
}

function rememberSearch(workId: WorkId, search: CachedSearch) {
  searches.delete(workId);
  searches.set(workId, search);
  if (searches.size > 50) {
    const oldest = searches.keys().next();
    if (!oldest.done) searches.delete(oldest.value);
  }
}

function restoreSearch(workId: WorkId, enabled: string[]) {
  const cached = searches.get(workId);
  if (!cached) return;
  if (Date.now() - cached.at >= 15 * 60_000) {
    searches.delete(workId);
    return;
  }
  const providers = cached.providers.filter((id) => enabled.includes(id));
  if (!providers.length) return;
  const allowed = (item: { provider: string }) =>
    providers.includes(item.provider);
  return {
    query: cached.query,
    providers,
    result: {
      ...cached.result,
      candidates: cached.result.candidates.filter(allowed),
      errors: cached.result.errors.filter(allowed),
    },
  };
}

function SingleLookup({ ids, changed, close }: Props & { close: () => void }) {
  const workId = ids[0];
  const [detail, setDetail] = useState<WorkDetail>();
  const [plugins, setPlugins] = useState<PluginSourceDto[]>([]);
  const [refs, setRefs] = useState<WorkOnlineRefDto[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [direct, setDirect] = useState(false);
  const [source, setSource] = useState("");
  const [input, setInput] = useState("");
  const [query, setQuery] = useState("");
  const [result, setResult] = useState<MetadataSearchResult>();
  const [preview, setPreview] = useState<MetadataPreviewDto>();
  const fieldset = useRef<HTMLFieldSetElement>(null);
  const listScroll = useRef(0);
  const showingPreview = !!preview;
  useLayoutEffect(() => {
    const dialog = fieldset.current?.closest("dialog");
    if (dialog) dialog.scrollTop = showingPreview ? 0 : listScroll.current;
  }, [showingPreview]);
  const snapshots = useRef(new Map<string, PreviewTag>());
  const [checked, setChecked] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void Promise.all([
      commands.workGet({ workId }),
      commands.pluginsList(),
      commands.metadataRefsList({ workId }),
    ])
      .then(async ([work, state, links]) => {
        const packs = state.plugins.some((p) => p.offline && p.enabled)
          ? await commands.offlinePacksList().catch(() => [])
          : [];
        if (!active) return;
        const enabled = state.plugins.filter(
          (p) =>
            p.enabled &&
            (p.offline
              ? packs.some((pack) => pack.id === p.id && pack.installed)
              : state.onlineEnabled),
        );
        setPlugins(enabled);
        setRefs(links);
        setDetail(work);
        const searchable = enabled
          .filter((p) => p.supportsSearch)
          .map((p) => p.id);
        const cached = restoreSearch(workId, searchable);
        setQuery(cached?.query ?? clean(work.card.title));
        setSelected(cached?.providers ?? searchable);
        setResult(cached?.result);
        setSource(enabled.find((p) => p.supportsDirectLookup)?.id ?? "");
        setDirect(!enabled.some((p) => p.supportsSearch));
      })
      .catch((e) => {
        if (active) setError(toIpcError(e).message);
      });
    return () => {
      active = false;
    };
  }, [workId]);
  const lookup = plugins.filter((p) => p.supportsDirectLookup);
  function destination(id: string) {
    const p = plugins.find((p) => p.id === id);
    return p
      ? p.name +
          "（" +
          (p.offline ? "本地，不联网" : p.allowedHosts.join("、")) +
          "）"
      : providerName(id);
  }
  function toggle(values: string[], id: string) {
    return values.includes(id)
      ? values.filter((x) => x !== id)
      : [...values, id];
  }
  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (e) {
      const err = toIpcError(e);
      setError(
        err.code === "region_blocked" ? "地区限制（HTTP 451）" : err.message,
      );
    } finally {
      setBusy(false);
    }
  }
  function inspect(ref?: Reference) {
    void run(async () => {
      const data = await commands.metadataPreview({
        workId,
        provider: ref?.provider ?? source,
        externalId: ref?.externalId ?? null,
        extraJson: ref?.extraJson ?? null,
        directInput: ref ? null : input.trim(),
      });
      snapshots.current.clear();
      listScroll.current = fieldset.current?.closest("dialog")?.scrollTop ?? 0;
      setPreview(data);
      setChecked(
        data.tags.filter((t) => t.defaultSelected).map((t) => t.rawTag),
      );
    });
  }
  function changeBlock(
    data: MetadataPreviewDto,
    tag: PreviewTag,
    clear: boolean,
  ) {
    void run(async () => {
      const { rawTag } = tag;
      await commands.onlineTagsMapSet({
        ...splitTag(rawTag),
        action: clear ? "clear" : "skip",
        target: null,
        namespaceOverride: null,
      });
      let next: PreviewTag;
      if (clear) {
        next = snapshots.current.get(rawTag) ?? {
          ...tag,
          status: "new",
          reason: "",
          defaultSelected: false,
        };
        snapshots.current.delete(rawTag);
      } else {
        snapshots.current.set(rawTag, tag);
        next = {
          ...tag,
          status: "skipped",
          reason: "不导入",
          defaultSelected: false,
        };
      }
      setChecked((values) => {
        const others = values.filter((value) => value !== rawTag);
        return next.defaultSelected ? [...others, rawTag] : others;
      });
      setPreview({
        ...data,
        tags: data.tags.map((t) => (t === tag ? next : t)),
      });
    });
  }
  function confirmImport(data: MetadataPreviewDto) {
    void run(async () => {
      await commands.metadataApply({
        workId,
        provider: data.provider,
        externalId: data.externalId,
        extraJson: data.extraJson,
        tags: checked.map((rawTag) => ({ rawTag })),
      });
      changed?.();
      close();
    });
  }
  const importing = busy && preview !== undefined;
  return (
    <Modal
      title="查找 Tag"
      className="gallery-lookup single-lookup"
      onClose={() => {
        if (importing) return;
        if (preview) setPreview(undefined);
        else close();
      }}
    >
      <h2>查找 Tag</h2>
      {detail && <LocalReference detail={detail} />}
      {error && <p role="alert">{error}</p>}
      {busy && <p role="status">处理中…</p>}
      {detail && (
        <fieldset ref={fieldset} disabled={busy}>
          {preview ? (
            <>
              <h3>Tag 差异预览</h3>
              <p>
                {preview.title} · {preview.pageCount ?? "未知"} 页 ·{" "}
                {providerName(preview.provider)} #{preview.externalId}
              </p>
              {preview.titleJpn && <p>{preview.titleJpn}</p>}
              {!preview.tags.length && <p>没有 Tag，可仅保存关联。</p>}
              {preview.tags.map((t) => {
                const blocked = t.status === "skipped" && t.reason === "不导入";
                const action = blocked ? "取消屏蔽" : "屏蔽";
                return (
                  <div className="metadata-tag" key={t.rawTag}>
                    <label>
                      <input
                        type="checkbox"
                        aria-label={t.name}
                        disabled={t.status !== "new"}
                        checked={checked.includes(t.rawTag)}
                        onChange={() => setChecked(toggle(checked, t.rawTag))}
                      />
                      <span>
                        {t.name} · <strong>{statusLabels[t.status]}</strong>
                        <small>
                          {t.rawTag} · 来自 {providerName(t.provider)}
                          {!blocked && t.reason && " · " + t.reason}
                        </small>
                      </span>
                    </label>
                    {(blocked || t.status !== "skipped") && (
                      <button
                        type="button"
                        aria-label={action + " " + t.name}
                        title={
                          blocked
                            ? "恢复该 Tag 的导入"
                            : "永久屏蔽，以后补标不再导入"
                        }
                        onClick={() => changeBlock(preview, t, blocked)}
                      >
                        {action}
                      </button>
                    )}
                  </div>
                );
              })}
              <button
                className="lookup-back"
                aria-label="返回"
                title="返回"
                onClick={() => setPreview(undefined)}
              >
                <Icon name="previous" />
              </button>
              <button onClick={() => confirmImport(preview)}>确认导入</button>
            </>
          ) : (
            <>
              {refs.length > 0 && <h3>已关联来源</h3>}
              {refs.map((ref) => (
                <div key={ref.provider + ":" + ref.externalId}>
                  {destination(ref.provider)} {referenceLabel(ref)}{" "}
                  <button
                    disabled={!lookup.some((p) => p.id === ref.provider)}
                    onClick={() => inspect(ref)}
                  >
                    重新预览
                  </button>
                </div>
              ))}
              {[false, true].map((mode) => (
                <button
                  key={String(mode)}
                  aria-pressed={direct === mode}
                  onClick={() => {
                    setDirect(mode);
                    setError("");
                  }}
                >
                  {mode ? "按编号/链接直查" : "按标题搜索"}
                </button>
              ))}
              {direct ? (
                <div>
                  <select
                    aria-label="直查来源"
                    value={source}
                    onChange={(e) => {
                      setSource(e.target.value);
                      setInput("");
                    }}
                  >
                    {lookup.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                  <input
                    aria-label="编号或链接"
                    value={input}
                    placeholder={
                      source === "eh" ? "完整画廊链接" : "编号或链接"
                    }
                    onChange={(e) => setInput(e.target.value)}
                  />
                  <p className="metadata-query">
                    {plugins.find((p) => p.id === source)?.offline
                      ? "本地查询"
                      : "将发送至"}{" "}
                    {destination(source) || "未选择来源"} · 编号或链接「
                    {input.trim()}」
                  </p>
                  <button
                    disabled={!source || !input.trim()}
                    onClick={() => inspect()}
                  >
                    直查
                  </button>
                </div>
              ) : (
                <>
                  <div className="metadata-row">
                    {plugins
                      .filter((p) => p.supportsSearch)
                      .map((p) => (
                        <label key={p.id}>
                          <input
                            type="checkbox"
                            checked={selected.includes(p.id)}
                            onChange={() => {
                              setSelected(toggle(selected, p.id));
                              setResult(undefined);
                            }}
                          />
                          {p.name}
                        </label>
                      ))}
                  </div>
                  <input
                    aria-label="搜索词"
                    value={query}
                    onChange={(e) => {
                      setQuery(e.target.value);
                      setResult(undefined);
                    }}
                  />
                  <p className="metadata-query">
                    {selected.some(
                      (id) => plugins.find((p) => p.id === id)?.offline,
                    )
                      ? "查询来源"
                      : "将发送至"}{" "}
                    {selected.map(destination).join("、") || "未选择来源"} ·
                    搜索词「{query.trim()}」
                  </p>
                  <button
                    disabled={!selected.length || !query.trim()}
                    onClick={() =>
                      void run(async () => {
                        setResult(undefined);
                        const search = {
                          workId,
                          query: query.trim(),
                          providers: selected,
                        };
                        const result = await commands.metadataSearch(search);
                        rememberSearch(workId, {
                          query: search.query,
                          providers: selected,
                          result,
                          at: Date.now(),
                        });
                        setResult(result);
                      })
                    }
                  >
                    搜索
                  </button>
                  {result?.errors.map((e) => (
                    <p key={e.provider} role="alert">
                      {providerName(e.provider)} ·{" "}
                      {e.code === "region_blocked"
                        ? "地区限制（HTTP 451）"
                        : e.message}
                    </p>
                  ))}
                  {result && !result.candidates.length && (
                    <p>没有候选，可精简搜索词、切换其他来源或改用直查。</p>
                  )}
                  {result?.candidates.map((c) => (
                    <button
                      className="metadata-candidate"
                      key={c.provider + ":" + c.externalId}
                      onClick={() => inspect(c)}
                    >
                      <CandidateSummary
                        candidate={c}
                        localPages={detail.card.pageCount}
                      />
                      <small>
                        预览 · {destination(c.provider)} {referenceLabel(c)}
                      </small>
                    </button>
                  ))}
                </>
              )}
            </>
          )}
        </fieldset>
      )}
      <button disabled={importing} onClick={close}>
        取消
      </button>
    </Modal>
  );
}
