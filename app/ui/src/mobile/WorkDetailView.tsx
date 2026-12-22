import { flushSync } from "react-dom";
import { useEffect, useState, useRef } from "react";
import type { Card, Detail } from "./api";
import { More, useBackLayer, Title, Resource, useMobile } from "./shared";
import { Rating } from "../components/Rating";
import { Glyph, IconButton } from "./Icon";
import { groupTags } from "./tags";
import { AuthorView, Batch } from "./LibraryView";
type Props = {
  revision?: number;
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
    if (main) {
      main.scrollTop = 0;
      main.style.removeProperty("--raised");
      main.removeAttribute("data-collapsed");
    }
  }, [page]);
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
          author={(a) => push([...stack, a])}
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
            <IconButton icon="返回" label="返回书架" onClick={props.back} />
          )
        }
      >
        {(work) => (
          <Details
            back={props.back}
            author={props.author}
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
  series: Props["series"];
  tag: Props["tag"];
}) {
  const { api, open, identity } = useMobile();
  const admin = identity?.role === "admin" && !previewing;
  const [action, manage] = useState("");
  const [edited, update] = useState<Detail>();
  const w = edited ?? original;
  const [pendingTag, waitTag] = useState(false);
  async function decide(t: Author, accept: boolean) {
    waitTag(true);
    report("");
    try {
      await (accept ? api.acceptTag : api.ignoreTag)(w.workId, t.id);
      const next = {
        ...w,
        tags:
          accept && !w.tags.some((tag) => tag.id === t.id)
            ? [...w.tags, t]
            : w.tags,
        suggestions: w.suggestions?.filter((item) => item.id !== t.id),
      };
      update(next);
    } catch {
      report("标签更新失败，请重试");
    } finally {
      waitTag(false);
    }
  }
  const [versionId, select] = useState<number>();
  const version =
    w.editions.find((v) => v.id === versionId) ??
    w.editions.find((v) => v.available) ??
    w.editions[0];
  const [editedRating, rate] = useState<number | null>();
  const rating = editedRating === undefined ? w.rating : editedRating;
  const [saving, setSaving] = useState(false);
  const [error, report] = useState("");
  const [editedNotes, edit] = useState<string>();
  const notes = editedNotes ?? w.notes ?? "";
  const [status, show] = useState("");
  const draft = useRef(w.notes ?? "");
  const queued = useRef<string | null>(notes);
  const pending = useRef<Promise<unknown> | null>(null);
  useEffect(() => {
    draft.current = queued.current = w.notes ?? "";
  }, [w.notes]);
  useEffect(() => {
    sync?.({ ...w, rating });
  }, [w, sync, rating]);
  function save(value: string) {
    if (value === queued.current) {
      if (!pending.current) show("已保存");
      return;
    }
    queued.current = value;
    show("保存中…");
    const request = api.setWorkNotes(w.workId, value.trim() ? value : null);
    pending.current = request;
    request.then(
      () => {
        if (pending.current !== request) return;
        pending.current = null;
        if (draft.current === value) show("已保存");
      },
      () => {
        if (pending.current !== request) return;
        pending.current = null;
        queued.current = null;
        show("保存失败，请重试");
      },
    );
  }
  async function saveRating(score: number | null) {
    setSaving(true);
    report("");
    try {
      const result = await api.setWorkRating(
        w.workId,
        score === null ? null : score * 2,
      );
      rate(result.rating);
    } catch {
      report("评分失败，请重试");
    } finally {
      setSaving(false);
    }
  }
  const progress = version?.progress;
  const [writing, expand] = useState(false);
  const note = useRef<HTMLTextAreaElement>(null);
  const groups = groupTags(w.tags);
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
          <img alt="" src={api.comicCoverUrl(version.id, version.coverRev)} />
        </div>
      )}
      <header className="line detailBar">
        <IconButton icon="返回" label="返回书架" onClick={back} />
        <More>
          {admin && (
            <>
              <button onClick={() => manage("归入系列")}>
                {w.series.length ? "切换系列" : "归入系列"}
              </button>
              <button className="danger" onClick={() => manage("移入回收站")}>
                删除作品
              </button>
            </>
          )}
        </More>
      </header>
      {action && (
        <Batch
          initialAction={action}
          chosen={[w]}
          cancel={() => manage("")}
          assigned={(result) => {
            update({
              ...w,
              series: [
                { id: result.seriesId, name: result.name, ordinal: null },
              ],
            });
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
                src={api.comicCoverUrl(version.id, version.coverRev)}
              />
            )}
            <div>
              <h1 className="workTitle">
                <Title text={w.title} />
              </h1>
              <div className="scores">
                <MobileRating
                  value={rating === null ? null : rating / 2}
                  disabled={previewing || saving}
                  onChange={saveRating}
                />
                <IconButton
                  icon="重置"
                  label="清除评分"
                  disabled={previewing || saving || rating === null}
                  onClick={() => saveRating(null)}
                />
              </div>
            </div>
          </div>
          {error && <p role="alert">{error}</p>}

          <section className="metadata">
            {(["author", "circle"] as const).map((ns) => {
              const tags = w.tags.filter((t) => t.namespace === ns);
              return (
                tags.length > 0 && (
                  <div className="credit" key={ns}>
                    <small>{ns === "author" ? "作者" : "社团"}</small>
                    {tags.map((t) => (
                      <button
                        key={t.id}
                        onClick={() => (ns === "author" ? author(t) : tag(t))}
                      >
                        {t.name}
                      </button>
                    ))}
                  </div>
                )
              );
            })}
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
            {(version || w.addedAt != null) && (
              <dl className="facts">
                {version && version.pageCount > 0 && (
                  <>
                    <dt>页数</dt>
                    <dd>{version.pageCount} 页</dd>
                  </>
                )}
                {version?.format && (
                  <>
                    <dt>格式</dt>
                    <dd>{version.format}</dd>
                  </>
                )}
                {version && version.sizeBytes > 0 && (
                  <>
                    <dt>大小</dt>
                    <dd>{(version.sizeBytes / 1048576).toFixed(2)} MB</dd>
                  </>
                )}
                {w.addedAt != null && (
                  <>
                    <dt>入库时间</dt>
                    <dd>{new Date(w.addedAt).toLocaleString()}</dd>
                  </>
                )}
              </dl>
            )}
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
          <h3>
            标签{!groups.length && !w.suggestions?.length && " · 暂无标签"}
          </h3>
          {groups.map(([name, tags]) => (
            <div className="tags" key={name}>
              <small>{name}</small>
              <div>
                {tags.map((t) => (
                  <button className="chip" key={t.id} onClick={() => tag(t)}>
                    {t.name}
                  </button>
                ))}
              </div>
            </div>
          ))}
          {!!w.suggestions?.length && (
            <div className="suggestions">
              {w.suggestions.map((t) => (
                <span key={t.id} className="suggestion">
                  {t.name}
                  {admin && (
                    <>
                      <IconButton
                        icon="勾选"
                        label={"采纳 " + t.name}
                        disabled={pendingTag}
                        onClick={() => void decide(t, true)}
                      />
                      <IconButton
                        icon="关闭"
                        label={"忽略 " + t.name}
                        disabled={pendingTag}
                        onClick={() => void decide(t, false)}
                      />
                    </>
                  )}
                </span>
              ))}
            </div>
          )}
          <button
            disabled={previewing}
            className="thought"
            aria-expanded={writing}
            onClick={() => {
              flushSync(() => expand(!writing));
              note.current?.focus();
            }}
          >
            {notes.trim() || "添加你的想法"}
          </button>
          {writing && (
            <>
              <textarea
                ref={note}
                aria-label="感想与笔记"
                maxLength={20000}
                rows={6}
                value={notes}
                onChange={(e) => {
                  draft.current = e.target.value;
                  edit(e.target.value);
                  show("未保存");
                }}
                onBlur={() => save(notes)}
              />
              <div className="line">
                <IconButton icon="保存" onClick={() => save(notes)} />
                <IconButton
                  icon="清空"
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
                onClick={() => series?.(w.series[0].id, w.series[0].name)}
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
  if (settings.hideAds && version.adPages == null)
    return (
      <Resource load={() => api.comicPages(version.id, true)}>
        {(manifest) => (
          <Thumbnails
            workId={workId}
            version={{
              ...version,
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
              src={api.comicThumbUrl(version.id, page, version.coverRev, 192)}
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

function MobileRating(props: React.ComponentProps<typeof Rating>) {
  const start = useRef<number | undefined>(undefined);
  const dragged = useRef(false);
  const latest = useRef<number | undefined>(undefined);
  const [preview, set] = useState<number>();
  return (
    <div
      className="dragRating"
      onPointerDown={(e) => {
        dragged.current = false;
        latest.current = undefined;
        const hearts = (e.target as Element).closest(".hearts");
        if (props.disabled || !hearts) return;
        (e.target as Element)
          .closest("button")
          ?.setPointerCapture?.(e.pointerId);
        start.current = e.clientX;
      }}
      onPointerMove={(e) => {
        if (
          start.current == null ||
          (!dragged.current && Math.abs(start.current - e.clientX) < 6)
        )
          return;
        dragged.current = true;

        const rect = e.currentTarget
          .querySelector(".hearts")
          ?.getBoundingClientRect();
        if (!rect?.width) return;
        latest.current = Math.max(
          1,
          Math.min(10, Math.ceil(((e.clientX - rect.left) * 10) / rect.width)),
        );
        set(latest.current);
      }}
      onPointerUp={() => {
        if (latest.current != null && !props.disabled)
          props.onChange(latest.current);
        start.current = undefined;
        latest.current = undefined;
        set(undefined);
      }}
      onPointerCancel={() => {
        start.current = undefined;
        latest.current = undefined;
        set(undefined);
      }}
      onClickCapture={(e) => {
        if (dragged.current && e.detail) {
          e.stopPropagation();
          dragged.current = false;
        }
      }}
    >
      <Rating
        {...props}
        disabled={props.disabled || preview != null}
        value={preview ?? props.value}
      />
    </div>
  );
}
