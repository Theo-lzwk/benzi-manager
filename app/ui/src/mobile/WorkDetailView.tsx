import { flushSync } from "react-dom";
import { useEffect, useState, useRef } from "react";
import type { Card, Detail } from "./api";
import { Title, Resource, useMobile } from "./shared";
import { Rating } from "../components/Rating";
import { IconButton } from "./Icon";
import { groupTags } from "./tags";
import { cleanWorkTitle } from "../components/cleanTitle";
type Props = {
  id: number;
  card?: Card;
  sync?: (work: Detail) => void;
  back: () => void;
  series?: (id: number, name: string) => void;
  tag: (t: Detail["tags"][number]) => void;
};
export function WorkDetailView(props: Props) {
  const { api } = useMobile();
  return (
    <>
      <IconButton icon="返回" label="返回书架" onClick={props.back} />
      <Resource
        load={(signal) => api.getWorkDetail(props.id, signal)}
        fallback={
          props.card && (
            <Details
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
          )
        }
      >
        {(work) => (
          <Details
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
  work: w,
  previewing,
  sync,
  tag,
  series,
}: {
  work: Detail;
  sync?: Props["sync"];
  previewing?: boolean;
  series: Props["series"];
  tag: Props["tag"];
}) {
  const { api, open } = useMobile();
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
    sync?.(w);
  }, [w, sync]);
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
      sync?.({ ...w, rating: result.rating });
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
      <h1 className="workTitle">
        <Title text={w.title} />
      </h1>
      <section className="detail">
        <div className="options">
          {version?.available && w.kind === "comic" && (
            <img
              className="poster"
              alt="封面"
              src={api.comicCoverUrl(version.id, version.coverRev)}
            />
          )}
          <strong className="shortTitle">{cleanWorkTitle(w.title)}</strong>
          <div className="scores">
            <Rating
              value={rating === null ? null : rating / 2}
              disabled={previewing || saving}
              onChange={saveRating}
            />
            <IconButton
              icon="清除"
              label="清除评分"
              disabled={previewing || saving || rating === null}
              onClick={() => saveRating(null)}
            />
          </div>
          {error}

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
            {version && (
              <p>
                {[
                  version.format,
                  version.pageCount > 0 && version.pageCount + " 页",
                  version.sizeBytes > 0 &&
                    (version.sizeBytes / 1048576).toFixed(2) + " MB",
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </p>
            )}
            {w.addedAt != null && (
              <p>入库时间 · {new Date(w.addedAt).toLocaleDateString()}</p>
            )}
            {progress && (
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
          <h3>标签{!groups.length && " · 暂无标签"}</h3>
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
            <section>
              <h3>推荐标签</h3>
              {w.suggestions.map((t) => (
                <button key={t.id} className="chip" onClick={() => tag(t)}>
                  {t.name}
                </button>
              ))}
            </section>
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
            <button
              className="primary"
              disabled={w.kind === "comic" && !version?.available}
              onClick={() => open({ workId: w.workId, editionId: version?.id })}
            >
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
