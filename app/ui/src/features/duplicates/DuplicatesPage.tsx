import { Icon } from "../../components/Icon";
import { Comparison } from "./Comparison";
import { useUiPref } from "../../state/uiPrefs";
import { ConfirmDialog } from "../../components/Feedback";
import { useEffect, useRef, useLayoutEffect, useMemo, useState } from "react";
import { CoverPicture, type PreviewCover } from "../../components/Cover";
import type { LibraryStore } from "../../state/libraryStore";
import {
  displayDate,
  displayPath,
  displaySize,
  formatLabels,
} from "../../components/displays";
import { EmptyState, errorMessage } from "../../components/Feedback";
import {
  commands,
  type DuplicateMember,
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

function memberPath(member: DuplicateMember) {
  return member.rootName + " / " + displayPath(member.relPath);
}

function DeletePath({ path }: { path: string }) {
  // 让浏览器按可用宽度省略前半段，保留文件名末尾。
  const chars = Array.from(path);
  return (
    <small className="delete-path" title={path}>
      <span>{chars.slice(0, -14).join("")}</span>
      {chars.slice(-14).join("")}
    </small>
  );
}

export function DuplicatesPage({
  groups,
  store,
  error,
  reload,
  onTrashed,
  openViewer,
  openDetail,
  preview,
}: {
  groups?: DuplicateGroup[];
  store: LibraryStore;
  error?: IpcError;
  reload: () => void;
  onTrashed: (id: WorkId) => void;
  openViewer: (id: EditionId, title: string) => void;
  openDetail: (id: WorkId) => void;
  preview?: PreviewCover;
}) {
  const { report, notify } = useFeedback();
  const [confirm, setConfirm] = useUiPref("duplicates.confirmDelete");
  const [selected, select] = useState<DuplicateKind>();
  const [busy, setBusy] = useState(false);
  const [target, ask] = useState<DuplicateMember>();
  const [skip, setSkip] = useState(false);
  const [comparison, compare] = useState<DuplicateGroup>();
  const [removed, setRemoved] = useState<EditionId[]>([]);
  const list = useRef<HTMLElement>(null);
  const scroll = useRef(0);
  const remaining = useMemo(() => {
    if (!removed.length) return groups;
    const deleted = new Set(removed);
    return groups
      ?.map((g) => ({
        ...g,
        members: g.members.filter((m) => !deleted.has(m.editionId)),
        memberIds: g.memberIds.filter((id) => !deleted.has(id)),
      }))
      .filter((g) => g.memberIds.length > 1);
  }, [groups, removed]);
  const active = useMemo(() => {
    if (!comparison) return;
    const original = new Set(comparison.memberIds);
    return remaining?.find(
      (g) =>
        g.kind === comparison.kind &&
        g.memberIds.filter((id) => original.has(id)).length >= 2,
    );
  }, [comparison, remaining]);
  if (comparison && !active) compare(undefined);
  function enter(group: DuplicateGroup) {
    scroll.current = list.current?.scrollTop ?? 0;
    compare(group);
  }
  useLayoutEffect(() => {
    if (!active) {
      if (list.current) list.current.scrollTop = scroll.current;
    }
  }, [active]);
  function back() {
    compare(undefined);
  }
  useEffect(() => {
    if (!active || target) return;
    function escape(event: KeyboardEvent) {
      if (
        event.key === "Escape" &&
        !event.defaultPrevented &&
        !document.querySelector("dialog[open], .viewer")
      ) {
        event.preventDefault();
        back();
      }
    }
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [active, target]);
  async function trash(m: DuplicateMember) {
    setBusy(true);
    try {
      await commands.editionTrash({ editionId: m.editionId });
      if (target && skip) setConfirm("false");
      setRemoved((ids) => [...ids, m.editionId]);
      onTrashed(m.workId);
      notify("已移到回收站");
      reload();
    } catch (e) {
      report(e);
    } finally {
      ask(undefined);
      setBusy(false);
    }
  }
  const pending = remaining?.filter((g) => !g.ignored) ?? [];
  const ignored = remaining?.filter((g) => g.ignored) ?? [];
  const current = selected ?? pending[0]?.kind ?? "exact";
  const visible = pending.filter((g) => g.kind === current);
  async function toggle({ kind, key, memberIds, ignored }: DuplicateGroup) {
    setBusy(true);
    try {
      if (ignored)
        await commands.duplicatesUnignore({ kind, key, members: memberIds });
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
  function member(group: DuplicateGroup, m: DuplicateMember) {
    return (
      <div key={m.editionId} className="duplicate-member">
        <div className="duplicate-cover">
          <CoverPicture
            key={m.coverRev}
            id={m.editionId}
            rev={m.coverRev}
            title={m.title}
            format={m.format}
            store={store}
            preview={preview}
          />
        </div>
        <div>
          <h3>
            {m.title} {group.suggested === m.editionId && <span>建议保留</span>}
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
          <p className="member-path" title={memberPath(m)}>
            {memberPath(m)}
          </p>
          <p>
            加入于 {displayDate(m.addedAt)} ·{" "}
            {m.rating === null ? "未评分" : m.rating + " 分"}
          </p>
          <div className="duplicate-actions">
            <button
              className="icon-action"
              aria-label="在资源管理器中显示"
              title="在资源管理器中显示"
              type="button"
              onClick={() =>
                void commands
                  .editionReveal({ editionId: m.editionId })
                  .catch(report)
              }
            >
              <Icon name="folder" />
            </button>
            <button
              type="button"
              onClick={() => openViewer(m.editionId, m.title)}
            >
              阅读
            </button>
            {!active && (
              <button type="button" onClick={() => openDetail(m.workId)}>
                详情
              </button>
            )}
            <button
              className="icon-action danger"
              aria-label="删除"
              title="删除"
              type="button"
              disabled={busy}
              onClick={() => {
                if (confirm === "true") {
                  setSkip(false);
                  ask(m);
                } else void trash(m);
              }}
            >
              <Icon name="trash" />
            </button>
          </div>
        </div>
      </div>
    );
  }
  function card(group: DuplicateGroup) {
    return (
      <article
        className="duplicate-group"
        onClick={(e) => {
          if (
            !(e.target as HTMLElement).closest("button") &&
            !window.getSelection()?.toString()
          )
            enter(group);
        }}
        key={group.kind + ":" + group.key + ":" + group.memberIds[0]}
      >
        <header>
          <strong>
            {labels[group.kind]} · {group.memberIds.length} 个版本
            {group.memberIds.length > group.members.length &&
              "（仅显示最相似的 20 个）"}
          </strong>
          <button type="button" onClick={() => enter(group)}>
            对比
          </button>
          <button
            className="icon-action"
            aria-label={group.ignored ? "撤销忽略" : "不是重复"}
            title={group.ignored ? "撤销忽略" : "不是重复"}
            type="button"
            disabled={busy}
            onClick={() => void toggle(group)}
          >
            <Icon name={group.ignored ? "rotate" : "close"} />
          </button>
        </header>
        {group.members.map((m) => member(group, m))}
      </article>
    );
  }
  return (
    <>
      {target && (
        <ConfirmDialog
          title="删除重复作品"
          action="移到回收站"
          busy={busy}
          onCancel={() => ask(undefined)}
          onConfirm={() => void trash(target)}
          message={
            <>
              <strong className="delete-title">{target.title}</strong>
              <DeletePath path={memberPath(target)} />
              <div>
                {displaySize(target.sizeBytes)} · {target.pageCount} 页
              </div>
              <p>文件会移到 Windows 回收站，可以在回收站里还原。</p>
              <label>
                <input
                  type="checkbox"
                  checked={skip}
                  disabled={busy}
                  onChange={(e) => setSkip(e.target.checked)}
                />
                以后不再询问
              </label>
            </>
          }
        />
      )}
      {active && (
        <Comparison
          members={active.members}
          header={(m) => member(active, m)}
          back={back}
        />
      )}
      <section
        ref={list}
        hidden={!!active}
        className="content-page duplicates-page"
      >
        <div className="page-heading">
          <h2>重复作品</h2>
          <button
            className="icon-action"
            aria-label="刷新"
            title="刷新"
            type="button"
            onClick={reload}
          >
            <Icon name="refresh" />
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
    </>
  );
}
