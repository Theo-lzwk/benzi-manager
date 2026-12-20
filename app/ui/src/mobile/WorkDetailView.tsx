import { useState, useRef } from "react";
import type { Detail } from "./api";
import { Title, Resource, useMobile } from "./shared";
import { Rating } from "../components/Rating";
import { IconButton } from "./Icon";
import { groupTags } from "./tags";
type Props = {
  id: number;
  back: () => void;
  tag: (t: Detail["tags"][number]) => void;
};
export function WorkDetailView(props: Props) {
  const { api } = useMobile();
  return (
    <>
      <button onClick={props.back}>‹ 返回书架</button>
      <Resource load={() => api.getWorkDetail(props.id)}>
        {(work) => <Details work={work} tag={props.tag} />}
      </Resource>
    </>
  );
}
function Details({ work: w, tag }: { work: Detail; tag: Props["tag"] }) {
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
  return (
    <section className="detail">
      <div className="options">
        {version?.available && w.kind === "comic" && (
          <img
            className="poster"
            alt="封面"
            src={api.comicCoverUrl(version.id, version.coverRev)}
          />
        )}
        <button
          className="primary"
          disabled={w.kind === "comic" && !version?.available}
          onClick={() => open({ workId: w.workId, editionId: version?.id })}
        >
          {progress
            ? `继续阅读（第 ${progress.page + 1}/${progress.pageCount} 页）`
            : "开始阅读"}
        </button>
      </div>
      <div>
        <h2>
          <Title text={w.title} />
        </h2>
        {groupTags(w.tags).map(([name, tags]) => (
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
        {w.series.map((s) => (
          <p key={s.id}>
            系列 · {s.name} {s.ordinal}
          </p>
        ))}
        <h3>评分</h3>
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
        <h3>感想与笔记</h3>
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
          <button onClick={() => save(notes)}>保存</button>
          <button
            onClick={() => {
              draft.current = "";
              edit("");
              save("");
            }}
          >
            清空
          </button>
          <small role="status">{status}</small>
        </div>
        <h3>版本</h3>
        {w.editions.map((v) => (
          <button
            key={v.id}
            aria-pressed={version === v}
            onClick={() => select(v)}
          >
            {v.name} · {v.format}{" "}
            {v.available
              ? v.pageCount + " 页"
              : v.unavailableReason || "不可用"}
          </button>
        ))}
      </div>
      {version?.available && w.kind === "comic" && version.pageCount > 0 && (
        <Preview key={version.id} workId={w.workId} version={version} />
      )}
    </section>
  );
}

function Preview({
  version,
  workId,
}: {
  version: Detail["editions"][number];
  workId: number;
}) {
  const { api, open } = useMobile();
  const [expanded, expand] = useState(false);
  return (
    <section className="previewBlock">
      <h3>页面预览 · {version.pageCount}</h3>
      <div className="preview">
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
              {page + 1}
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
