import { useState, useRef } from "react";
import type { Detail } from "./api";
import { Title, Resource, useMobile } from "./shared";
import { Rating } from "../components/Rating";
import { IconButton } from "./Icon";
import { groupTags } from "./tags";
type Props = {
  id: number;
  back: () => void;
  series?: (id: number, name: string) => void;
  tag: (t: Detail["tags"][number]) => void;
};
export function WorkDetailView(props: Props) {
  const { api } = useMobile();
  return (
    <>
      <IconButton icon="返回" label="返回书架" onClick={props.back} />
      <Resource load={() => api.getWorkDetail(props.id)}>
        {(work) => (
          <Details work={work} tag={props.tag} series={props.series} />
        )}
      </Resource>
    </>
  );
}
function Details({
  work: w,
  tag,
  series,
}: {
  work: Detail;
  series: Props["series"];
  tag: Props["tag"];
}) {
  const { api, open } = useMobile();
  const [version, select] = useState(
    w.editions.find((v) => v.available) ?? w.editions[0],
  );
  const [rating, rate] = useState(w.rating);
  const [saving, setSaving] = useState(false);
  const [error, report] = useState("");
  const [notes, edit] = useState(w.notes ?? "");
  const [status, show] = useState("");
  const draft = useRef(w.notes ?? "");
  const queued = useRef<string | null>(notes);
  const pending = useRef<Promise<unknown> | null>(null);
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
      rate(
        (await api.setWorkRating(w.workId, score === null ? null : score * 2))
          .rating,
      );
    } catch {
      report("评分失败，请重试");
    } finally {
      setSaving(false);
    }
  }
  const progress = version?.progress;
  const [writing, expand] = useState(false);
  const [list, layout] = useState(false);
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
          <strong className="shortTitle">
            {w.title.split(/[（(【]/)[0].trim() ||
              Array.from(w.title).slice(0, 24).join("")}
          </strong>
          <div className="scores">
            <Rating
              value={rating === null ? null : rating / 2}
              disabled={saving}
              onChange={saveRating}
            />
            <IconButton
              icon="清除"
              label="清除评分"
              disabled={saving || rating === null}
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
                  select(w.editions[e.currentTarget.selectedIndex])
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
          <button
            className="thought"
            aria-expanded={writing}
            onClick={() => expand(!writing)}
          >
            {notes.trim() || "添加你的想法"}
          </button>
          {writing && (
            <>
              <textarea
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
            {version?.available && w.kind === "comic" && (
              <IconButton
                icon={list ? "宫格" : "列表"}
                onClick={() => layout(!list)}
              />
            )}{" "}
            <button
              className="primary"
              disabled={w.kind === "comic" && !version?.available}
              onClick={() => open({ workId: w.workId, editionId: version?.id })}
            >
              {progress ? `继续 · 第 ${progress.page + 1} 页` : "开始阅读"}
            </button>
          </div>
          {version?.available &&
            w.kind === "comic" &&
            version.pageCount > 0 && (
              <Preview
                list={list}
                key={version.id}
                workId={w.workId}
                version={version}
              />
            )}
        </div>
      </section>
    </>
  );
}

function Preview({
  list,
  version,
  workId,
}: {
  list: boolean;
  version: Detail["editions"][number];
  workId: number;
}) {
  const { api, open } = useMobile();
  const [expanded, expand] = useState(false);
  return (
    <section className="previewBlock">
      <h3>页面预览 · {version.pageCount}</h3>
      <div className={list ? "preview linear" : "preview"}>
        {Array.from(
          {
            length: expanded
              ? version.pageCount
              : Math.min(18, version.pageCount),
          },
          (_, page) => (
            <button
              key={page}
              onClick={() => open({ workId, editionId: version.id, page })}
            >
              <img
                loading="lazy"
                alt={"第 " + (page + 1) + " 页"}
                src={api.comicThumbUrl(version.id, page, version.coverRev, 192)}
              />
              <span className="pageBadge">{page + 1}</span>
            </button>
          ),
        )}
      </div>
      {!expanded && version.pageCount > 18 && (
        <button onClick={() => expand(true)}>展开全部页面</button>
      )}
    </section>
  );
}
