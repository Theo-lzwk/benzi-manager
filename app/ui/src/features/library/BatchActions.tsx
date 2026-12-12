import { OnlineLookup } from "../tags/OnlineLookup";
import { useCallback, useRef, useState } from "react";
import { Rating } from "../../components/Rating";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import { CountedOption } from "../../components/WorkCount";
import { commands, type WorkId } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { TagEditor } from "../detail/TagEditor";
import { tagNames } from "../detail/tagNames";

export function BatchActions({
  workIds,
  refresh,
  clear,
}: {
  workIds: WorkId[];
  refresh: number;
  clear: () => void;
}) {
  const { report, notify } = useFeedback();
  const [busy, setBusy] = useState(false);
  const running = useRef(false);
  const count = workIds.length + " 本";
  async function run(save: () => Promise<unknown>, message: string) {
    if (running.current) return false;
    running.current = true;
    setBusy(true);
    try {
      await save();
      notify(message);
      return true;
    } catch (error) {
      report(error);
      return false;
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  // 自动接受会刷新筛选结果，此时仍保留用户已经启动的队列。
  const [lookingUp, setLookingUp] = useState(false);
  if (!workIds.length && !lookingUp) return null;

  return (
    <div
      className="batch-actions"
      role="group"
      aria-label="批量操作"
      aria-busy={busy}
    >
      <output aria-live="polite">已选 {count}</output>
      <OnlineLookup ids={workIds} batch onOpenChange={setLookingUp} />
      <ToolbarPopover label="批量加标签" trigger={<>加标签</>}>
        {(close) => (
          <TagEditor
            disabled={busy}
            add={async (namespace, name) => {
              const success = await run(
                () => commands.worksAddTag({ workIds, namespace, name }),
                "已给 " + count + "加上「" + name + "」",
              );
              if (success) close();
              return success;
            }}
          />
        )}
      </ToolbarPopover>
      <ToolbarPopover label="批量移除标签" trigger={<>移除标签</>}>
        {(close) => (
          <RemoveOptions
            workIds={workIds}
            refresh={refresh}
            busy={busy}
            remove={async ({ tag, count: tagged }) => {
              if (
                await run(
                  () => commands.worksRemoveTag({ workIds, tagId: tag.id }),
                  "已从 " + tagged + " 本移除「" + tag.name + "」",
                )
              )
                close();
            }}
          />
        )}
      </ToolbarPopover>
      <ToolbarPopover label="批量设评分" trigger={<>设评分</>}>
        {(close) => (
          <BatchRating
            busy={busy}
            save={async (rating) => {
              if (
                await run(
                  () => commands.worksSetRating({ workIds, rating }),
                  rating === null
                    ? "已清除 " + count + "的评分"
                    : "已给 " + count + "设为 " + rating + " 分",
                )
              )
                close();
            }}
          />
        )}
      </ToolbarPopover>
      <button type="button" onClick={clear}>
        取消选择
      </button>
    </div>
  );
}

function RemoveOptions({
  workIds,
  refresh,
  busy,
  remove,
}: {
  workIds: WorkId[];
  refresh: number;
  busy: boolean;
  remove: (
    choice: Awaited<ReturnType<typeof commands.worksTagCounts>>[number],
  ) => void;
}) {
  const load = useCallback(
    async () => ({
      workIds,
      refresh,
      tags: await commands.worksTagCounts({ workIds }),
    }),
    [workIds, refresh],
  );
  const result = useResource(load);
  const tags =
    result.value?.workIds === workIds && result.value.refresh === refresh
      ? result.value.tags
      : undefined;
  return (
    <div className="facet-picker-options">
      {tags?.map((choice) => (
        <button
          type="button"
          key={choice.tag.id}
          disabled={busy}
          onClick={() => remove(choice)}
        >
          <CountedOption
            label={tagNames[choice.tag.namespace] + "：" + choice.tag.name}
            count={choice.count}
          />
        </button>
      ))}
      {tags?.length === 0 && <p className="muted">所选作品没有标签</p>}
      {!tags && !result.error && <p role="status">正在读取标签…</p>}
      {result.error && (
        <button type="button" onClick={result.reload}>
          重试读取标签
        </button>
      )}
    </div>
  );
}

function BatchRating({
  busy,
  save,
}: {
  busy: boolean;
  save: (rating: number | null) => void;
}) {
  const [rating, setRating] = useState<number | null>(null);
  return (
    <>
      <Rating value={rating} disabled={busy} onChange={setRating} />
      <div className="batch-rating-buttons">
        <button
          type="button"
          disabled={busy || rating === null}
          onClick={() => save(rating)}
        >
          应用评分
        </button>
        <button type="button" disabled={busy} onClick={() => save(null)}>
          清除评分
        </button>
      </div>
    </>
  );
}
