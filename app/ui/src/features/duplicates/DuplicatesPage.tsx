import { useState } from "react";
import type { PreviewCover } from "../../components/Cover";
import {
  displayDate,
  displayPath,
  displaySize,
  formatLabels,
} from "../../components/displays";
import { EmptyState, errorMessage } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  coverUrl,
  type DuplicateGroup,
  type DuplicateKind,
  type EditionId,
  type WorkId,
  type IpcError,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import "./duplicates.css";

const labels = {
  exact: "完全相同",
  versions: "同一作品的多个版本",
  suspected: "疑似重复",
} satisfies Record<DuplicateKind, string>;
const kinds = Object.keys(labels) as DuplicateKind[];

export function DuplicatesPage({
  groups,
  error,
  reload,
  openViewer,
  openDetail,
  preview,
}: {
  groups?: DuplicateGroup[];
  error?: IpcError;
  reload: () => void;
  openViewer: (id: EditionId, title: string) => void;
  openDetail: (id: WorkId) => void;
  preview?: PreviewCover;
}) {
  const { report } = useFeedback();
  const [selected, select] = useState<DuplicateKind>();
  const [busy, setBusy] = useState(false);
  const pending = groups?.filter((g) => !g.ignored) ?? [];
  const ignored = groups?.filter((g) => g.ignored) ?? [];
  const current = selected ?? pending[0]?.kind ?? "exact";
  const visible = pending.filter((g) => g.kind === current);
  async function toggle({ kind, key, memberIds, ignored }: DuplicateGroup) {
    setBusy(true);
    try {
      if (ignored) await commands.duplicatesUnignore({ kind, key });
      else
        await commands.duplicatesIgnore({
          kind,
          key,
          members: memberIds,
        });
      reload();
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  function card(group: DuplicateGroup) {
    return (
      <article
        className="duplicate-group"
        key={group.kind + ":" + group.key + ":" + group.memberIds[0]}
      >
        <header>
          <strong>
            {labels[group.kind]} · {group.memberIds.length} 个版本
            {group.memberIds.length > group.members.length &&
              "（仅显示最相似的 20 个）"}
          </strong>
          <button
            type="button"
            disabled={busy}
            onClick={() => void toggle(group)}
          >
            {group.ignored ? "撤销忽略" : "不是重复"}
          </button>
        </header>
        {group.members.map((m) => (
          <div key={m.editionId} className="duplicate-member">
            <div className="suggestion-cover">
              <Icon name="file" />
              <img
                alt=""
                loading="lazy"
                decoding="async"
                key={m.coverRev}
                src={(preview ?? coverUrl)(m.editionId, m.coverRev)}
                onError={(event) => {
                  event.currentTarget.hidden = true;
                }}
              />
            </div>
            <div>
              <h3>
                {m.title}{" "}
                {group.suggested === m.editionId && <span>建议保留</span>}
              </h3>
              <p>
                {[
                  formatLabels[m.format],
                  m.pageCount + " 页",
                  displaySize(m.sizeBytes),
                  ...m.languages,
                  ...m.attributes,
                ].join(" · ")}
              </p>
              <p>
                {m.rootName} / {displayPath(m.relPath)}
              </p>
              <p>
                加入于 {displayDate(m.addedAt)} ·{" "}
                {m.rating === null ? "未评分" : m.rating + " 分"}
              </p>
              <div className="duplicate-actions">
                <button
                  type="button"
                  onClick={() =>
                    void commands
                      .editionReveal({ editionId: m.editionId })
                      .catch(report)
                  }
                >
                  在资源管理器中显示
                </button>
                <button
                  type="button"
                  onClick={() => openViewer(m.editionId, m.title)}
                >
                  阅读
                </button>
                <button type="button" onClick={() => openDetail(m.workId)}>
                  详情
                </button>
              </div>
            </div>
          </div>
        ))}
      </article>
    );
  }
  return (
    <section className="content-page duplicates-page">
      <div className="page-heading">
        <h2>重复作品</h2>
        <button type="button" onClick={reload}>
          刷新
        </button>
      </div>
      <div className="duplicate-actions" role="tablist" aria-label="重复类别">
        {kinds.map((kind) => (
          <button
            type="button"
            role="tab"
            key={kind}
            aria-selected={current === kind}
            onClick={() => select(kind)}
          >
            {labels[kind]}（{pending.filter((g) => g.kind === kind).length}）
          </button>
        ))}
      </div>
      {error ? (
        <p role="alert">{errorMessage(error)}</p>
      ) : !groups ? (
        <p role="status">正在查找重复作品…</p>
      ) : visible.length ? (
        visible.map(card)
      ) : (
        <EmptyState
          title={pending.length ? "此分类暂无重复作品" : "暂无重复作品"}
        />
      )}
      {ignored.length > 0 && (
        <details>
          <summary>已忽略（{ignored.length}）</summary>
          {ignored.map(card)}
        </details>
      )}
    </section>
  );
}
