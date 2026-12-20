import { useState, useRef } from "react";
import type { Detail } from "./api";
import { Title, Resource, useMobile } from "./shared";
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
        {w.tags.map((t) => (
          <button className="chip" key={t.id} onClick={() => tag(t)}>
            {t.name}
          </button>
        ))}
        {w.series.map((s) => (
          <p key={s.id}>
            系列 · {s.name} {s.ordinal}
          </p>
        ))}
        <h3>评分 · {rating == null ? "未评分" : rating / 2}</h3>
        <div className="scores">
          {[...Array.from({ length: 21 }, (_, i) => i), null].map((n) => (
            <button
              key={String(n)}
              disabled={saving}
              aria-pressed={rating === n}
              onClick={async () => {
                setSaving(true);
                report("");
                try {
                  rate((await api.setWorkRating(w.workId, n)).rating);
                } catch {
                  report("评分失败，请重试");
                } finally {
                  setSaving(false);
                }
              }}
            >
              {n === null ? "清除" : n / 2}
            </button>
          ))}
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
    </section>
  );
}
