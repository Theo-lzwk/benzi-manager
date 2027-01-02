import { addMany } from "../detail/tagAddition";
import { Icon } from "../../components/Icon";
import { Modal } from "../../components/Feedback";
import { SettingsSwitch } from "../../components/SettingsCards";
import { suggestSeries } from "./suggestSeries";
import { OnlineLookup } from "../tags/OnlineLookup";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Rating } from "../../components/Rating";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import { CountedOption } from "../../components/WorkCount";
import { commands, type WorkId } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { useTagInputGuardWithMenu } from "../tags/useTagInputGuard";
import { TagEditor } from "../detail/TagEditor";
import { tagNames } from "../detail/tagNames";

type BatchProps = {
  autoTag?: (ids: WorkId[]) => void;
  workIds: WorkId[];
  refresh: number;
  clear: () => void;
};

export function useBatchTagInput() {
  return useTagInputGuardWithMenu(".batch-actions .tag-editor", ".work-row");
}

type BatchInput = ReturnType<typeof useBatchTagInput>;

export function BatchActions({
  input,
  ...props
}: BatchProps & { input?: BatchInput }) {
  return input ? (
    <Actions {...props} input={input} />
  ) : (
    <LocalActions {...props} />
  );
}

// 单独挂载时批量栏本身接收事件。资料库有稳定共同祖先，只在那里接收一次。
function LocalActions(props: BatchProps) {
  const input = useBatchTagInput();
  return <Actions {...props} input={input} local />;
}

function Actions({
  autoTag,
  workIds,
  refresh,
  clear,
  input,
  local,
}: BatchProps & { input: BatchInput; local?: boolean }) {
  const { report, notify } = useFeedback();
  const [busy, setBusy] = useState(false);
  const running = useRef(false);
  const { guard, invalidatePending, consumeOutsideClick } = input;
  const count = workIds.length + " 本";
  async function run(
    save: () => Promise<unknown>,
    message: string,
    onFailure = report,
  ) {
    if (running.current) return false;
    running.current = true;
    setBusy(true);
    try {
      await save();
      notify(message);
      return true;
    } catch (error) {
      onFailure(error);
      return false;
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  // 自动接受会刷新筛选结果，此时仍保留用户已经启动的队列。
  const [series, setSeries] = useState<WorkId[] | null>(null);
  const [lookingUp, setLookingUp] = useState(false);
  if (series && series !== workIds) setSeries(null);
  if (!workIds.length && !lookingUp) return null;

  return (
    <div
      {...(local && guard)}
      className="batch-actions"
      role="group"
      aria-label="批量操作"
      aria-busy={busy}
    >
      <output aria-live="polite">已选 {count}</output>
      {autoTag && (
        <button
          disabled={busy || !workIds.length}
          onClick={() => autoTag(workIds)}
        >
          <Icon name="tag" />
          自动打 Tag
        </button>
      )}
      <OnlineLookup ids={workIds} batch onOpenChange={setLookingUp} />
      <button aria-label="批量归入系列" onClick={() => setSeries(workIds)}>
        <Icon name="series" />
        归入系列
      </button>
      {series === workIds && (
        <Modal
          title="归入系列"
          className="batch-series-dialog"
          onClose={() => setSeries(null)}
        >
          <h2>归入系列 · {count}</h2>
          <BatchSeries
            workIds={workIds}
            close={() => setSeries(null)}
            busy={busy}
            save={async (name, autoOrdinal) => {
              if (
                await run(
                  () => commands.worksAddSeries({ workIds, name, autoOrdinal }),
                  "已将 " + count + "归入系列「" + name + "」",
                )
              )
                setSeries(null);
            }}
          />
        </Modal>
      )}
      <ToolbarPopover
        label="批量加 Tag"
        fitViewport
        consumeEditorClick={consumeOutsideClick}
        trigger={
          <>
            <Icon name="tag" />加 Tag
          </>
        }
      >
        {(close) => (
          <TagEditor
            disabled={busy}
            invalidatePress={invalidatePending}
            target={JSON.stringify(workIds)}
            onAdded={close}
            add={(choice, onFailure) =>
              run(
                () => addMany(workIds, choice),
                "已给 " + count + "加上「" + choice.tag.name + "」",
                onFailure,
              )
            }
          />
        )}
      </ToolbarPopover>
      <ToolbarPopover
        label="批量移除 Tag"
        trigger={
          <>
            <Icon name="minus" />
            移除 Tag
          </>
        }
      >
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
      <ToolbarPopover
        label="批量设评分"
        trigger={
          <>
            <Icon name="heart" />
            评分
          </>
        }
      >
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
      <button type="button" aria-label="取消选择" onClick={clear}>
        <Icon name="close" />
        取消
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
  workIds,
  close,
  busy,
  save,
}: {
  workIds: WorkId[];
  close: () => void;
  busy: boolean;
  save: (name: string, autoOrdinal: boolean) => Promise<void>;
}) {
  const [name, setName] = useState("");
  const { report } = useFeedback();
  const [suggestions, setSuggestions] = useState<string[]>([]);
  useEffect(() => {
    let active = true;
    async function load() {
      const titles: string[] = [];
      try {
        for (let i = 0; i < workIds.length && active; i += 200) {
          const cards = await commands.libraryCards({
            ids: workIds.slice(i, i + 200),
          });
          titles.push(...cards.map((c) => c.title));
        }
        if (active) setSuggestions(suggestSeries(titles));
      } catch (error) {
        if (active) report(error);
      }
    }
    void load();
    return () => {
      active = false;
    };
  }, [workIds, report]);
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
      <div className="series-suggestions">
        {suggestions.map((title) => (
          <button
            key={title}
            type="button"
            disabled={busy}
            onClick={() => setName(title)}
          >
            {title}
          </button>
        ))}
      </div>
      <div>
        自动按顺序分配卷号（续排）
        <SettingsSwitch
          label="自动按顺序分配卷号（续排）"
          checked={auto}
          disabled={busy}
          onChange={setAuto}
        />
      </div>
      <button type="button" onClick={close}>
        取消
      </button>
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
      {tags?.length === 0 && <p className="muted">所选作品没有 Tag</p>}
      {!tags && !result.error && <p role="status">正在读取 Tag…</p>}
      {result.error && (
        <button type="button" onClick={result.reload}>
          重试读取 Tag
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
          <Icon name="eraser" />
          清除评分
        </button>
      </div>
    </>
  );
}
