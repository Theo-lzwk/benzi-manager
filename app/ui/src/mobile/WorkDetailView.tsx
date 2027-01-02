import { FormalTags, ReadingCandidates, useTagChips } from "./ReadingTagsPanel";
import { useReadingTags } from "./readingTags";
import { LibraryRecovery, LibraryMenu } from "./MobileLibraries";
import {
  clearDraft,
  restoredDraft,
  registerLeave,
  guardLeave,
  writable,
  leaving,
} from "./media/leave";
import { BackButton, PageHeader } from "./MobileParts";
import { usePageValue } from "./navigation";
import { flushSync } from "react-dom";
import {
  useContext,
  useLayoutEffect,
  useEffect,
  useState,
  useRef,
} from "react";
import type { Card, Detail } from "./api";
import { cleanWorkTitle } from "../components/cleanTitle";
import {
  MenuRow,
  More,
  useBackLayer,
  Title,
  Resource,
  useMobile,
} from "./shared";
import { MobileRating, useWorkRating } from "./MobileRating";
import { Glyph, IconButton } from "./Icon";
import { AuthorView, Batch } from "./LibraryView";
type Props = {
  navigateAuthor?: (a: Author) => void;
  revision?: number;
  readerOpen?: boolean;
  detailEntry?: object | null;
  deleted?: (message?: string) => void;
  id: number;
  card?: Card;
  sync?: (work: Detail) => void;
  back: () => void;
  series?: (id: number, name: string) => void;
  tag: (t: Detail["tags"][number]) => void;
};
type Author = Detail["tags"][number];
export function WorkDetailView(root: Props) {
  const [stack, push] = useState<(Author | number)[]>([]);
  const page = stack.at(-1);
  const container = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const main = container.current?.closest("main");
    if (main && !root.navigateAuthor) {
      main.scrollTop = 0;
      main.style.removeProperty("--raised");
      main.removeAttribute("data-collapsed");
      main.removeAttribute("data-scrolled");
    }
  }, [page, root.navigateAuthor]);
  const back = () => (stack.length ? push(stack.slice(0, -1)) : root.back());
  useBackLayer("work", stack.length ? back : undefined);
  return (
    <div ref={container} className="workRoute">
      {typeof page === "object" ? (
        <AuthorView
          id={page.id}
          name={page.name}
          back={back}
          detail={(id) => push([...stack, id])}
        />
      ) : (
        <Work
          key={(page ?? root.id) + ":" + root.revision}
          {...root}
          {...(page == null
            ? {}
            : { id: page, card: undefined, sync: undefined })}
          back={back}
          author={root.navigateAuthor ?? ((a) => push([...stack, a]))}
        />
      )}
    </div>
  );
}
function Work(props: Props & { author: (a: Author) => void }) {
  const { api } = useMobile();
  return (
    <>
      <Resource
        recovery={!props.readerOpen && <LibraryRecovery />}
        missing={
          props.deleted
            ? () => {
                clearDraft(api, "note");
                props.deleted?.();
              }
            : undefined
        }
        load={(signal) => api.getWorkDetail(props.id, signal)}
        fallback={
          props.card ? (
            <Details
              back={props.back}
              author={props.author}
              previewing
              work={{
                ...props.card,
                notes: null,
                notesUpdatedAt: null,
                ratingSource: null,
                acquiredAt: null,
                series: [],
                editions: [
                  {
                    ...props.card,
                    id: props.card.editionId,
                    name: "",
                    sizeBytes: 0,
                    unavailableReason: null,
                  },
                ],
              }}
              tag={props.tag}
              series={props.series}
            />
          ) : (
            <BackButton label="返回书架" onClick={props.back} />
          )
        }
      >
        {(work) => (
          <Details
            back={props.back}
            author={props.author}
            readerOpen={props.readerOpen}
            detailEntry={props.detailEntry}
            deleted={props.deleted}
            sync={props.sync}
            work={work}
            tag={props.tag}
            series={props.series}
          />
        )}
      </Resource>
    </>
  );
}
function Details({
  work: original,
  back,
  author,
  deleted,
  previewing,
  readerOpen,
  detailEntry,
  sync,
  tag,
  series,
}: {
  work: Detail;
  back: () => void;
  author: (a: Author) => void;
  deleted?: Props["deleted"];
  sync?: Props["sync"];
  previewing?: boolean;
  readerOpen?: boolean;
  detailEntry?: object | null;
  series: Props["series"];
  tag: Props["tag"];
}) {
  const { api, open, identity, clean } = useMobile();
  const libraryMenu = useContext(LibraryMenu);
  const admin = writable(api, identity) && !previewing;
  const [error, report] = useState("");
  const [action, manage] = useState("");
  const [edited, update] = useState<Detail>();
  const reading = useReadingTags(
    edited ?? original,
    !previewing && !readerOpen,
    detailEntry,
  );
  const w = reading.displayed;
  const [pendingTag, waitTag] = useState(false);
  const [retryRead, setRetryRead] = useState(false);
  async function decide(t?: Author, action?: "accept" | "ignore" | "remove") {
    if (!admin || !writable(api, identity)) return;
    if (reading.supported) {
      if (t && action) reading.decide(action, t.id);
      return;
    }
    waitTag(true);
    report("");
    let reloading = !t;
    try {
      if (t && action === "accept") {
        await api.acceptTag(w.workId, t.id);
        reloading = true;
      } else if (t && action === "ignore") {
        await api.ignoreTag(w.workId, t.id);
        update((prev) => ({
          ...(prev ?? original),
          suggestions: (prev ?? original).suggestions?.filter(
            (item) => item.id !== t.id,
          ),
        }));
        return;
      } else if (t && action === "remove") {
        await api.removeTag(w.workId, t.id);
        update((prev) => ({
          ...(prev ?? original),
          tags: (prev ?? original).tags.filter((item) => item.id !== t.id),
        }));
        return;
      }
      // 建议编号与正式 Tag 编号独立，只回填这两列，保留笔记、评分与系列。
      const { tags, suggestions } = await api.getWorkDetail(w.workId);
      update((prev) => ({ ...(prev ?? original), tags, suggestions }));
      setRetryRead(false);
    } catch {
      if (reloading) setRetryRead(true);
      else report("Tag 更新失败，请重试");
    } finally {
      waitTag(false);
    }
  }
  const chips = useTagChips(
    admin,
    pendingTag || retryRead || (reading.supported && reading.locked),
    decide,
  );
  function confirmedTag(t: Author, credit = false) {
    return chips.confirmed(
      t,
      () =>
        guardLeave(api, () =>
          credit && t.namespace === "author" ? author(t) : tag(t),
        ),
      credit,
    );
  }
  const pendingSuggestion = chips.suggested;
  const [versionId, select] = usePageValue<"version", number | undefined>(
    "version",
    undefined,
  );
  const version =
    w.editions.find((v) => v.id === versionId) ??
    w.editions.find((v) => v.available) ??
    w.editions[0];
  const { rating, saving, saveRating } = useWorkRating(
    api,
    w.workId,
    w.rating,
    report,
  );
  const [recovered] = useState(() => {
    const note = admin ? restoredDraft(api)?.note : undefined;
    if (!note || note.workId !== w.workId || note.editionId !== version?.id)
      return;
    return note;
  });
  const [editedNotes, edit] = useState<string | undefined>(recovered?.value);
  const notes = editedNotes ?? w.notes ?? "";
  const [status, show] = useState(
    !recovered
      ? ""
      : recovered.value === (w.notes ?? "")
        ? "已保存"
        : recovered.attempted
          ? "保存未确认，请重试"
          : "已恢复未保存的笔记",
  );
  const draft = useRef(notes);
  const attempted = useRef(recovered?.attempted ?? false);
  const manual = useRef(!!recovered);
  const saved = useRef(w.notes ?? "");
  const pending = useRef<{ value: string; request: Promise<boolean> } | null>(
    null,
  );
  useEffect(() => {
    if (!readerOpen && (!reading.supported || reading.snapshot))
      sync?.({ ...w, rating });
  }, [w, sync, rating, readerOpen, reading.supported, reading.snapshot]);
  function save(value: string): Promise<boolean> {
    if (!admin || !writable(api, identity)) return Promise.resolve(false);
    if (pending.current?.value === value) return pending.current.request;
    if (!pending.current && saved.current === value) {
      show("已保存");
      return Promise.resolve(true);
    }
    attempted.current = true;
    show("保存中…");
    const request = api
      .setWorkNotes(w.workId, value.trim() ? value : null)
      .then(
        () => {
          saved.current = value;
          if (pending.current?.request !== request) return false;
          pending.current = null;
          if (draft.current === value) {
            manual.current = false;
            attempted.current = false;
            show("已保存");
          }
          return draft.current === value;
        },
        () => {
          if (pending.current?.request !== request) return false;
          pending.current = null;
          show("保存失败，请重试");
          return false;
        },
      );
    pending.current = { value, request };
    return request;
  }
  useLayoutEffect(() => {
    if (!admin) return;
    return registerLeave(api, {
      kind: "笔记",
      dirty: () => !!pending.current || draft.current !== saved.current,
      snapshot: () =>
        pending.current || draft.current !== saved.current
          ? {
              note: {
                workId: w.workId,
                editionId: version?.id,
                value: draft.current,
                attempted: attempted.current,
              },
            }
          : {},
      confirm: () => pending.current?.value !== draft.current,
      save: () => save(draft.current),
      discard() {
        manual.current = false;
        attempted.current = false;
        draft.current = saved.current;
        edit(saved.current);
        show("");
      },
    });
  });
  const progress = version?.progress;
  const [writing, expand] = useState(!!recovered);
  const note = useRef<HTMLTextAreaElement>(null);
  const openingLibraries = useRef(false);
  useEffect(() => {
    if (!writing) return;
    // Android 触摸按钮时失焦事件的 relatedTarget 可能为空。
    function pressed(e: PointerEvent) {
      openingLibraries.current =
        e.target instanceof Element &&
        !!e.target.closest("[data-library-trigger]");
    }
    function reset() {
      openingLibraries.current = false;
    }
    document.addEventListener("pointerdown", pressed, true);
    document.addEventListener("pointercancel", reset, true);
    document.addEventListener("click", reset, true);
    return () => {
      reset();
      document.removeEventListener("pointerdown", pressed, true);
      document.removeEventListener("pointercancel", reset, true);
      document.removeEventListener("click", reset, true);
    };
  }, [writing]);
  // 作者和社团保留在上方资料行，正式标签数只统计本区。
  const otherTags = w.tags.filter(
    (t) => t.namespace !== "author" && t.namespace !== "circle",
  );
  const otherSuggestions = (w.suggestions ?? []).filter(
    (t) => t.namespace !== "author" && t.namespace !== "circle",
  );
  const displayedTitle = clean ? cleanWorkTitle(w.title) : w.title;
  const titleLen = Array.from(displayedTitle).length;
  const titleSize = titleLen > 54 ? "xs" : titleLen > 28 ? "sm" : "md";
  const percent =
    progress && progress.pageCount > 0
      ? Math.min(
          100,
          Math.round(((progress.page + 1) * 100) / progress.pageCount),
        )
      : 0;

  return (
    <>
      {version?.available && w.kind === "comic" && (
        <div className="coverBlur" aria-hidden>
          <img
            alt=""
            src={api.comicCoverUrl(version.id, version.coverRev) || undefined}
          />
        </div>
      )}
      <PageHeader className="line detailBar" label="返回书架" onClick={back}>
        <More>
          {admin && (
            <>
              <MenuRow icon="归入系列" onClick={() => manage("归入系列")}>
                {w.series.length ? "切换系列" : "归入系列"}
              </MenuRow>
              <MenuRow
                icon="清空"
                className="danger"
                onClick={() => manage("移入回收站")}
              >
                删除作品
              </MenuRow>
            </>
          )}
        </More>
      </PageHeader>
      {action && (
        <Batch
          initialAction={action}
          chosen={[w]}
          cancel={() => manage("")}
          assigned={(result) => {
            update((prev) => ({
              ...(prev ?? original),
              series: [
                { id: result.seriesId, name: result.name, ordinal: null },
              ],
            }));
            manage("");
          }}
          trashed={deleted ?? back}
          reload={(msg) => {
            if (deleted) deleted(msg);
            else {
              manage("");
              report(msg);
            }
          }}
        />
      )}
      <section className="detail">
        <div className="options">
          <div className="hero">
            {version?.available && w.kind === "comic" && (
              <img
                className="poster"
                alt="封面"
                src={
                  api.comicCoverUrl(version.id, version.coverRev) || undefined
                }
              />
            )}
            <div>
              <h1 className="workTitle" data-title-size={titleSize}>
                <Title text={w.title} />
              </h1>
              <div className="scores">
                <MobileRating
                  value={rating}
                  disabled={!admin || saving}
                  hideReset
                  onChange={saveRating}
                />
                <IconButton
                  icon="重置"
                  label="清除评分"
                  className="icon ratingReset"
                  disabled={!admin || saving || rating === null}
                  onClick={() => saveRating(null)}
                />
              </div>
            </div>
          </div>
          {error && <p role="alert">{error}</p>}

          <section className="metadata">
            {w.editions.length > 1 && (
              <select
                aria-label="切换版本"
                value={version.id}
                onChange={(e) =>
                  select(w.editions[e.currentTarget.selectedIndex].id)
                }
              >
                {w.editions.map((v) => (
                  <option key={v.id} value={v.id}>
                    {v.name} ·{" "}
                    {v.available ? v.format : v.unavailableReason || "不可用"}
                  </option>
                ))}
              </select>
            )}
            <dl className="facts">
              {(["author", "circle"] as const).map((ns) => {
                const confirmed = w.tags.filter((t) => t.namespace === ns);
                const suggested = (w.suggestions ?? []).filter(
                  (t) => t.namespace === ns,
                );
                return (
                  <div className="factRow" key={ns}>
                    <dt>{ns === "author" ? "作者" : "社团"}</dt>
                    <dd className="factValues">
                      {confirmed.map((t) => confirmedTag(t, true))}
                      {suggested.map(pendingSuggestion)}
                      {confirmed.length === 0 && suggested.length === 0 && (
                        <span className="muted">—</span>
                      )}
                    </dd>
                  </div>
                );
              })}
              {version && version.pageCount > 0 && (
                <div className="factRow">
                  <dt>页数</dt>
                  <dd>{version.pageCount} 页</dd>
                </div>
              )}
              {version?.format && (
                <div className="factRow">
                  <dt>格式</dt>
                  <dd>{version.format}</dd>
                </div>
              )}
              {version && version.sizeBytes > 0 && (
                <div className="factRow">
                  <dt>大小</dt>
                  <dd>{(version.sizeBytes / 1048576).toFixed(2)} MB</dd>
                </div>
              )}
              {w.addedAt != null && (
                <div className="factRow">
                  <dt>入库时间</dt>
                  <dd>{new Date(w.addedAt).toLocaleString()}</dd>
                </div>
              )}
            </dl>
            {version && (
              <>
                <span>阅读进度 · {percent}%</span>
                <progress max={100} value={percent} />
              </>
            )}
            {w.series.map((s) => (
              <button
                className="chip"
                key={s.id}
                onClick={() => series?.(s.id, s.name)}
              >
                系列 · {s.name} {s.ordinal}
              </button>
            ))}
          </section>
          {retryRead && (
            <p role="alert">
              已采纳，Tag 刷新失败
              <button disabled={pendingTag} onClick={() => void decide()}>
                重新加载 Tag
              </button>
            </p>
          )}
          <FormalTags
            tags={otherTags}
            suggestions={otherSuggestions}
            confirmed={confirmedTag}
            suggested={pendingSuggestion}
          />
          <ReadingCandidates reading={reading} />
          <button
            disabled={!admin}
            className="thought"
            aria-expanded={writing}
            onClick={() => {
              flushSync(() => expand(!writing));
              note.current?.focus();
            }}
          >
            {notes.trim() || (admin ? "添加你的想法" : "暂无笔记")}
          </button>
          {admin && writing && (
            <>
              <textarea
                ref={note}
                aria-label="感想与笔记"
                maxLength={20000}
                rows={6}
                value={notes}
                onChange={(e) => {
                  manual.current = false;
                  attempted.current = false;
                  draft.current = e.target.value;
                  edit(e.target.value);
                  show("未保存");
                }}
                onBlur={(e) => {
                  if (
                    document.hidden ||
                    e.currentTarget.closest("[inert]") ||
                    manual.current ||
                    openingLibraries.current ||
                    leaving(api) ||
                    libraryMenu?.open ||
                    (e.relatedTarget instanceof Element &&
                      e.relatedTarget.closest("[data-library-trigger]"))
                  )
                    return;
                  void save(notes);
                }}
              />
              <div className="line">
                <IconButton icon="保存" onClick={() => save(notes)} />
                <IconButton
                  icon="清除"
                  label="清空"
                  onClick={() => {
                    draft.current = "";
                    edit("");
                    save("");
                  }}
                />
                <small role="status">{status}</small>
              </div>
            </>
          )}
          {!writing && status && status !== "已保存" && (
            <small role="status">{status}</small>
          )}
        </div>
        <div className="previewPane">
          <div className="line readingActions">
            {w.series[0] && (
              <button
                onClick={() =>
                  guardLeave(api, () =>
                    series?.(w.series[0].id, w.series[0].name),
                  )
                }
              >
                打开系列
              </button>
            )}
            <button
              className="primary"
              disabled={w.kind === "comic" && !version?.available}
              onClick={() => open({ workId: w.workId, editionId: version?.id })}
            >
              <Glyph icon="阅读" />
              {progress ? `继续 · 第 ${progress.page + 1} 页` : "开始阅读"}
            </button>
          </div>
          {!previewing &&
            version?.available &&
            w.kind === "comic" &&
            version.pageCount > 0 && (
              <Preview key={version.id} workId={w.workId} version={version} />
            )}
        </div>
      </section>
    </>
  );
}

function Preview({
  version,
  workId,
}: {
  version: Detail["editions"][number];
  workId: number;
}) {
  const { api, settings } = useMobile();
  // 旧服务端版本详情没有广告索引，只取预览清单，不启动阅读会话。
  if (
    (settings.hideAds && version.adPages == null) ||
    (api.isMultiLibrary() &&
      (!version.coverRev || version.adPages?.includes(0) || !version.adPages))
  )
    return (
      <Resource load={() => api.comicPages(version.id, true)}>
        {(manifest) => (
          <Thumbnails
            workId={workId}
            version={{
              ...version,
              coverRev: manifest.rev,
              adPages: manifest.adPages,
              pageCount: manifest.pageCount,
            }}
          />
        )}
      </Resource>
    );
  return <Thumbnails workId={workId} version={version} />;
}
function Thumbnails({
  version,
  workId,
}: {
  version: Detail["editions"][number];
  workId: number;
}) {
  const { api, open, settings } = useMobile();
  const ads = new Set(version.adPages);
  const pages = Array.from({ length: version.pageCount }, (_, i) => i).filter(
    (i) => !settings.hideAds || !ads.has(i),
  );
  const [expanded, expand] = useState(false);
  return (
    <section className="previewBlock">
      <h3>缩略图 · {pages.length}</h3>
      <div className="preview">
        {pages.slice(0, expanded ? pages.length : 18).map((page, i) => (
          <button
            key={page}
            onClick={() => open({ workId, editionId: version.id, page })}
          >
            <img
              loading="lazy"
              alt={"第 " + (i + 1) + " 页"}
              src={
                api.comicThumbUrl(version.id, page, version.coverRev, 192) ||
                undefined
              }
            />
            <span className="pageBadge">{i + 1}</span>
          </button>
        ))}
      </div>
      {!expanded && pages.length > 18 && (
        <button onClick={() => expand(true)}>展开全部页面</button>
      )}
    </section>
  );
}
