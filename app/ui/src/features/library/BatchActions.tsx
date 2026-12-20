import { OnlineLookup } from "../tags/OnlineLookup";
import { useCallback, useId, useRef, useState } from "react";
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
      <ToolbarPopover label="批量归入系列" trigger={<>归入系列</>}>
        {(close) => (
          <BatchSeries
            busy={busy}
            save={async (name, autoOrdinal) => {
              if (
                await run(
                  () => commands.worksAddSeries({ workIds, name, autoOrdinal }),
                  "已将 " + count + "归入系列「" + name + "」",
                )
              )
                close();
            }}
          />
        )}
      </ToolbarPopover>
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

export function SeriesNameInput({
  name,
  change,
  disabled,
}: {
  name: string;
  change: (value: string) => void;
  disabled: boolean;
}) {
  const list = useId();
  const [active, setActive] = useState(false);
  const suggestions = useResource(
    useCallback(
      () =>
        active
          ? commands.seriesList({ query: name.trim() || null, limit: 20 })
          : Promise.resolve([]),
      [active, name],
    ),
  );
  return (
    <>
      <input
        aria-label="系列名"
        placeholder="系列名"
        required
        disabled={disabled}
        list={list}
        value={name}
        data-popover-focus
        onFocus={() => setActive(true)}
        onBlur={() => setActive(false)}
        onChange={(event) => {
          setActive(true);
          change(event.target.value);
        }}
      />
      <datalist id={list}>
        {suggestions.value?.map((item) => (
          <option key={item.seriesId} value={item.name}>
            {item.workCount} 本
          </option>
        ))}
      </datalist>
    </>
  );
}

function BatchSeries({
  busy,
  save,
}: {
  busy: boolean;
  save: (name: string, autoOrdinal: boolean) => Promise<void>;
}) {
  const [name, setName] = useState("");
  const [auto, setAuto] = useState(true);
  return (
    <form
      className="batch-series"
      onSubmit={(event) => {
        event.preventDefault();
        void save(name.trim(), auto);
      }}
    >
      <SeriesNameInput name={name} change={setName} disabled={busy} />
      <label>
        <input
          type="checkbox"
          checked={auto}
          disabled={busy}
          onChange={(event) => setAuto(event.target.checked)}
        />
        自动按顺序分配卷号（续排）
      </label>
      <button className="primary" disabled={busy || !name.trim()}>
        确认归入
      </button>
    </form>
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
