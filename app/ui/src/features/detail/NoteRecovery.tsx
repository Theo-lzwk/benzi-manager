import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { Modal } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import { commands, type WorkId, type WorkNotesDto } from "../../ipc";
import { boundLibrary, documentClosed, isFrozen } from "../../ipc/desktop";
import { departing, useNoteRecovery } from "../../state/departure";
import { useFeedback } from "../../state/feedback";
import { trackWrite } from "../../state/pendingWrites";
import { useCurrentLibrary } from "../libraries/LibraryMenu";

type Draft = { workId: WorkId; title: string; text: string };
type NotesQueue = {
  task?: Promise<void>;
  target?: string;
  confirmed?: WorkNotesDto;
  receive?: (saved?: WorkNotesDto, failed?: string) => void;
};

// 原生 maxLength 按 UTF-16 单元计数，需与 Rust 的字符上限一致。
export function limitNote(raw: string) {
  return raw.length > 20_000 ? Array.from(raw).slice(0, 20_000).join("") : raw;
}

// React 的 autoFocus 在 showModal 之前执行。让原生对话框打开时把焦点交给取消，
// 避免继续按 Enter 触发保存，尤其是失败的清空操作。
export function focusNoteCancel(button: HTMLButtonElement | null) {
  if (button) button.autofocus = true;
}

// 队列和失败稿只属于当前工作区，均不进入页面历史、持久化偏好或日志。
export function createNoteSession() {
  const context = boundLibrary();
  const current = () => !documentClosed.aborted && context === boundLibrary();
  const empty: Draft[] = [];
  let drafts = empty;
  const listeners = new Set<() => void>();
  function publish(next: Draft[]) {
    drafts = next;
    listeners.forEach((listener) => listener());
  }
  return {
    current,
    saves: new Map<WorkId, NotesQueue>(),
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    drafts: () => (current() ? drafts : empty),
    keep(draft: Draft) {
      if (!current()) return;
      const prior = drafts.find((item) => item.workId === draft.workId);
      publish(
        prior
          ? drafts.map((item) => (item === prior ? draft : item))
          : [...drafts, draft],
      );
    },
    take(workId: WorkId) {
      if (!current()) return;
      const found = drafts.find((item) => item.workId === workId);
      if (found) publish(drafts.filter((item) => item !== found));
      return found?.text;
    },
  };
}

export type NoteSession = ReturnType<typeof createNoteSession>;

// 详情加载与草稿重试也可能交错。两个入口共用原来的每作队列，
// 只有队尾仍未成功时才交还失败稿，较新的写入始终排在前一请求之后。
export async function writeNote(
  session: NoteSession,
  draft: Draft,
  submit?: (send: (text: string) => Promise<void>) => Promise<void>,
) {
  const { workId } = draft;
  const queue = session.saves.get(workId) ?? {};
  session.saves.set(workId, queue);
  queue.target = draft.text;
  const previous = queue.task;
  async function send(text: string) {
    if (!session.current()) return;
    const result = await commands.workSetNotes({
      workId,
      notes: text === "" ? null : text,
    });
    if (!session.current()) return;
    queue.confirmed = result;
    queue.receive?.(result);
  }
  async function run() {
    // 前一页会自行报告失败，不阻止用户在重开页面后重试。
    if (previous) await previous.catch(() => {});
    await (submit ? submit(send) : send(draft.text));
  }
  const task = trackWrite(run());
  queue.task = task;
  let saved = false;
  try {
    await task;
    saved = true;
  } finally {
    if (queue.task === task && session.current()) {
      const retry = saved ? undefined : queue.target;
      queue.task = undefined;
      queue.target = undefined;
      if (queue.receive) queue.receive(undefined, retry);
      else {
        // 作品异常卸载时可能已留下比队尾更新、还没提交的输入。
        if (
          retry !== undefined &&
          !session.drafts().some((item) => item.workId === workId)
        )
          session.keep({ ...draft, text: retry });
        session.saves.delete(workId);
      }
    }
  }
}

export function NoteRecovery({ session }: { session: NoteSession }) {
  const drafts = useSyncExternalStore(session.subscribe, session.drafts);
  const library = useCurrentLibrary();
  const { report } = useFeedback();
  const [workId, select] = useState<WorkId>();
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const saving = useRef(false);
  const choice = useRef<((ok: boolean) => void) | undefined>(undefined);
  const draft = drafts.find((item) => item.workId === workId);

  function ask(item: Draft) {
    if (choice.current) return false;
    return new Promise<boolean>((resolve) => {
      // 同作详情可能在确认框出现前完成挂载并接手草稿，立即结束这次离开。
      const stop = session.subscribe(() => {
        if (!session.drafts().some((draft) => draft.workId === item.workId))
          answer(false);
      });
      choice.current = (ok) => {
        stop();
        resolve(ok);
      };
      setEditing(false);
      select(item.workId);
    });
  }
  function answer(ok: boolean) {
    choice.current?.(ok);
    choice.current = undefined;
    select(undefined);
  }
  useLayoutEffect(() => () => choice.current?.(false), []);
  useNoteRecovery({
    pending: () => session.drafts().length > 0,
    confirm: async () => {
      while (session.drafts().length) {
        if (!(await ask(session.drafts()[0]))) return false;
      }
      return session.current();
    },
  });

  async function save(item: Draft) {
    if (saving.current || isFrozen() || !session.drafts().includes(item))
      return;
    saving.current = true;
    setBusy(true);
    try {
      await writeNote(session, item);
      if (!session.drafts().includes(item)) return;
      answer(true);
      session.take(item.workId);
    } catch (error) {
      if (session.current()) report(error);
    } finally {
      saving.current = false;
      setBusy(false);
    }
  }

  if (!drafts.length) return null;
  return (
    <>
      <div className="database-banner note-recovery" role="status">
        <Icon name="alert" />
        <span>{drafts.length} 份笔记未保存，草稿暂留在本窗口。</span>
        <button
          onClick={() => {
            if (!departing()) void ask(drafts[0]);
          }}
        >
          处理草稿
        </button>
      </div>
      {draft && (
        <Modal
          key={draft.workId}
          title="保存作品笔记？"
          className="confirm-dialog"
          onClose={() => {
            if (!saving.current) answer(false);
          }}
        >
          <h2>保存作品笔记？</h2>
          <p>
            「{library?.appearance.displayName ?? "当前资料库"}」中《
            {draft.title}》的笔记未能保存。
          </p>
          <p>
            {draft.text === ""
              ? "保存将清空本作笔记。"
              : "保存将更新本作笔记。"}
            放弃将删除这份草稿。
          </p>
          <div className="detail-notes note-recovery-edit">
            {editing ? (
              <textarea
                aria-label="待恢复的作品笔记"
                rows={4}
                autoFocus
                readOnly={busy}
                value={draft.text}
                onChange={(event) => {
                  if (!saving.current)
                    session.keep({
                      ...draft,
                      text: limitNote(event.target.value),
                    });
                }}
              />
            ) : (
              <button disabled={busy} onClick={() => setEditing(true)}>
                查看并编辑草稿
              </button>
            )}
          </div>
          <div className="dialog-actions">
            <button
              className="primary"
              disabled={busy}
              onClick={() => void save(draft)}
            >
              {busy ? "正在保存…" : "保存"}
            </button>
            <button
              className="danger"
              disabled={busy}
              onClick={() => {
                answer(true);
                session.take(draft.workId);
              }}
            >
              放弃
            </button>
            <button
              ref={focusNoteCancel}
              disabled={busy}
              onClick={() => answer(false)}
            >
              取消
            </button>
          </div>
        </Modal>
      )}
    </>
  );
}
