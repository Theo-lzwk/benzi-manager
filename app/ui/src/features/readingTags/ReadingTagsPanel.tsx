import { useEffect, useRef, useState } from "react";
import {
  buttonAnchor,
  ContextMenu,
  type MenuAnchor,
  type MenuItem,
  type MenuOutsidePress,
} from "../../components/ContextMenu";
import { ConfirmDialog } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import type {
  ReadingAction,
  ReadingCandidate,
  ReadingSnapshot,
} from "../../ipc";
import { isFrozen } from "../../ipc/desktop";
import { libraryPrefix } from "../../state/preferenceKeys";
import { tagNames } from "../detail/tagNames";
import { ReadingMapping } from "../tags/ReadingMapping";
import { useTagInputGuardWithMenu } from "../tags/useTagInputGuard";
import type { ReadingTags } from "./useReadingTags";
import "./readingTags.css";

const actions = {
  add: ["添加到本作", "仅为本作添加所选标签。", "确认添加"],
  addAndFavorite: [
    "添加并设为本库常用",
    "添加到本作并记为本库常用。不会开启自动采纳。",
    "确认添加并设常用",
  ],
  ignore: [
    "本作忽略",
    "仅在本作停止推荐和自动添加。按同一分类手动添加可恢复。",
    "确认忽略",
  ],
  block: [
    "本库永久屏蔽",
    "本库不再推荐或自动导入这些标签，已添加的保留。可在 Tag 管理中解除。",
    "确认屏蔽",
  ],
};
const options = {
  add: { label: "添加到本作", icon: "plus" },
  addAndFavorite: {
    label: "设为常用",
    icon: "star",
    scope: "本库 · 同时添加到本作",
  },
  ignore: { label: "忽略", icon: "eyeOff", scope: "本作" },
  block: { label: "屏蔽", icon: "block", scope: "本库" },
} as const;
type Choice = Exclude<ReadingAction, "clarify">;
const kinds = Object.keys(actions) as Choice[];
function label(item: ReadingCandidate) {
  return item.name || item.rawTags[0] || "待确认标签";
}
function allows(item: ReadingCandidate, kind: Choice) {
  return (
    item.actions.includes(kind) &&
    (kind === "block" ||
      kind === "ignore" ||
      (item.state !== "clarify" && item.namespace !== null))
  );
}
function group(item: ReadingCandidate) {
  return item.namespace ? tagNames[item.namespace] : "待分类";
}
function description(item: ReadingCandidate) {
  return [
    group(item),
    ...item.rawTags,
    item.pendingIds.length ? "含已有待选" : "",
    item.singleOnly ? "已达自动上限，只能单选" : "",
  ]
    .filter(Boolean)
    .join(" · ");
}
function status(snapshot?: ReadingSnapshot) {
  if (snapshot?.status === "conflict") return "版本信息有冲突，请逐项核对原词";
  if (snapshot?.status !== "unavailable") return;
  if (
    snapshot.issues.some(
      (issue) => issue === "size_limit" || issue === "field_limit",
    )
  )
    return "自带标签超出大小或字段限制";
  if (snapshot.issues.includes("encoding")) return "无法识别自带标签的文字编码";
  if (
    snapshot.issues.some((issue) => issue === "inactive" || issue === "offline")
  )
    return "部分版本不在线，请检查资料库";
  return "部分自带标签无法读取，请检查文件大小或格式";
}

const menuLabel = "标签操作";

// 详情和抽屉都要在换修订、撤掉编辑窗后接住下一击。菜单走 React 祖先的
// 捕获路径，但 Portal 实际挂在 dialog 或 body，须单独标识其 DOM 来源。
export function useWorkTagInputGuard() {
  return useTagInputGuardWithMenu(
    `[data-tag-actions], .suggestion-tags, .reading-formal > .confirm-dialog, .tag-editor, [role="menu"][aria-label="${menuLabel}"]`,
  );
}

export function ReadingTagsPanel({
  reading,
  disabled = false,
  onOutsidePress,
}: {
  reading: ReadingTags;
  disabled?: boolean;
  onOutsidePress?: MenuOutsidePress;
}) {
  const { snapshot, error, pending, prompt } = reading;
  const warning = status(snapshot);
  const busy = disabled || !!pending;
  const result = useRef<HTMLParagraphElement>(null);
  const restore = useRef<Element | null>(null);
  useEffect(() => {
    if (pending) {
      restore.current =
        pending.action.kind === "automatic"
          ? null
          : (result.current?.closest(".detail-section, .drawer-body") ?? null);
      return;
    }
    const root = restore.current;
    restore.current = null;
    // 提交后原按钮可能被移除。仅在焦点丢失时回到标签区，最后一项也不抢走笔记焦点。
    if (
      root &&
      (document.activeElement === document.body ||
        document.activeElement === root.closest("dialog"))
    ) {
      const target =
        root.querySelector<HTMLElement>(
          ".reading-result button:enabled, .reading-expand",
        ) ??
        root.querySelector<HTMLElement>(".tag-editor select:enabled") ??
        root
          .closest("dialog")
          ?.querySelector<HTMLElement>(".drawer-bar .icon-button");
      target?.focus({ preventScroll: true });
    }
  }, [pending]);
  return (
    <div style={{ display: "contents" }} data-tag-actions>
      {!snapshot && !pending && !error && (
        <p className="reading-result muted" role="status">
          正在检查作品标签…
        </p>
      )}
      {(error || warning) && (
        <div className="reading-result" role="alert">
          {error ?? warning}
          <button disabled={busy} onClick={reading.refresh}>
            重新读取
          </button>
          {reading.retryRequest && (
            <button
              disabled={busy}
              data-tag-direct-write
              onClick={reading.retry}
            >
              重试保存
            </button>
          )}
        </div>
      )}
      {pending && (
        <p
          className={snapshot?.remaining ? "visually-hidden" : "reading-result"}
          role="status"
          ref={result}
        >
          正在保存标签…
        </p>
      )}
      {prompt?.tags.map((tag) => {
        const item = snapshot?.formal.find((row) => row.id === tag);
        if (!item) return null;
        return (
          <div className="reading-result reading-prompt" key={tag}>
            <span>
              多部作品都选了「{tagNames[item.namespace]} · {item.name}
              」，设为本库常用？不会开启自动采纳。
            </span>
            {(["favorite", "later", "never"] as const).map((answer, i) => (
              <button
                key={answer}
                data-tag-direct-write
                disabled={busy || !!error}
                onClick={() =>
                  reading.submit({
                    kind: "respond",
                    original: prompt.original,
                    tag,
                    answer,
                  })
                }
              >
                {["设为本库常用", "稍后", "不再提示"][i]}
              </button>
            ))}
          </div>
        );
      })}
      {snapshot && snapshot.status !== "disabled" && (
        <CandidateArea
          key={snapshot.workId}
          snapshot={snapshot}
          reading={reading}
          onOutsidePress={onOutsidePress}
          disabled={busy || !!error}
        />
      )}
    </div>
  );
}

type CandidateProps = {
  snapshot: ReadingSnapshot;
  reading: ReadingTags;
  onOutsidePress?: MenuOutsidePress;
  disabled: boolean;
};

// 保存对照后宿主先发刷新事件，再返回保存回执。刷新可以重置候选选择，
// 但同一作品的编辑窗须保持到保存结束，即使新快照已没有候选。
function CandidateArea(props: CandidateProps) {
  const [raw, map] = useState<string>();
  return (
    <>
      {raw && (
        <ReadingMapping
          rawTag={raw}
          close={() => map(undefined)}
          changed={() => {
            map(undefined);
            props.reading.refresh();
          }}
        />
      )}
      {props.snapshot.remaining > 0 && (
        <Candidates key={props.snapshot.revision} {...props} map={map} />
      )}
    </>
  );
}

function Candidates({
  snapshot,
  reading,
  disabled,
  map,
  onOutsidePress,
}: CandidateProps & { map: (word: string) => void }) {
  const pref = libraryPrefix() + "readingTags." + snapshot.mode;
  const [expanded, expand] = useState(() => {
    try {
      return localStorage.getItem(pref) === "open";
    } catch {
      return false;
    }
  });
  const [more, showMore] = useState<{
    item: ReadingCandidate;
    anchor: MenuAnchor;
  }>();
  const [selection, select] = useState<string[]>();
  const [confirmation, confirm] = useState<{
    items: ReadingCandidate[];
    kind: Choice;
  }>();
  const batch = useRef<HTMLButtonElement>(null);
  const choosing = !!selection;
  const selected = snapshot.candidates.filter((item) =>
    selection?.includes(item.id),
  );
  useEffect(() => {
    if (!choosing) return;
    const button = batch.current;
    const root = button?.closest("dialog") ?? button?.closest(".detail-page");
    function cancel(event: Event) {
      if (
        !(event instanceof KeyboardEvent) ||
        event.key !== "Escape" ||
        event.defaultPrevented ||
        !(event.target instanceof Element) ||
        event.target.closest("dialog") !== button?.closest("dialog")
      )
        return;
      event.preventDefault();
      event.stopPropagation();
      select(undefined);
      button?.focus();
    }
    root?.addEventListener("keydown", cancel);
    return () => root?.removeEventListener("keydown", cancel);
  }, [choosing]);
  function toggle() {
    if (isFrozen()) return;
    expand(!expanded);
    select(undefined);
    try {
      localStorage.setItem(pref, expanded ? "closed" : "open");
    } catch {
      /* 本次面板仍可切换 */
    }
  }
  function apply(items: ReadingCandidate[], kind: Choice) {
    if (disabled || !items.length || !items.every((item) => allows(item, kind)))
      return;
    showMore(undefined);
    confirm(undefined);
    reading.submit({
      kind: "select",
      action: kind,
      ids: items.map((item) => item.id),
    });
  }
  function choose(item: ReadingCandidate, trigger: HTMLElement) {
    if (selection) {
      if (!item.singleOnly)
        select(
          selection.includes(item.id)
            ? selection.filter((id) => id !== item.id)
            : [...selection, item.id],
        );
    } else if (allows(item, "add")) apply([item], "add");
    else showMore({ item, anchor: buttonAnchor(trigger) });
  }

  return (
    <section className="reading-tags" aria-label="作品自带标签">
      <div className="reading-line">
        <button
          className="reading-expand"
          aria-expanded={expanded}
          title="点击标签添加，右键或按 Shift + F10 核对原词"
          onClick={toggle}
        >
          <span aria-hidden="true">{expanded ? "▾" : "▸"}</span>作品自带标签（
          {snapshot.remaining}）
        </button>
        <span className="muted">
          {reading.pending
            ? "保存中…"
            : Object.entries(snapshot.counts)
                .map(
                  ([key, n]) =>
                    (key ? tagNames[key as keyof typeof tagNames] : "待分类") +
                    " " +
                    n,
                )
                .join(" · ")}
        </span>
        {expanded && (
          <div className="reading-mode">
            <span className="muted">
              {choosing
                ? "本作已选 " + selected.length + " 项"
                : { manual: "手动", learning: "学习", curated: "常用优先" }[
                    snapshot.mode
                  ]}
            </span>
            <button
              ref={batch}
              className="icon-action reading-batch"
              title={choosing ? "取消选择" : "批量选择"}
              aria-label={choosing ? "取消选择" : "批量选择"}
              data-selecting={choosing ? "yes" : undefined}
              disabled={disabled}
              onClick={() => select(choosing ? undefined : [])}
            >
              <Icon name={choosing ? "close" : "multiSelect"} />
            </button>
          </div>
        )}
      </div>
      {expanded && (
        <>
          {Object.keys(snapshot.counts).map((ns) => (
            <div className="reading-line" key={ns}>
              <span className="muted">
                {ns ? tagNames[ns as keyof typeof tagNames] : "待分类"}
              </span>
              {snapshot.candidates
                .filter((item) => (item.namespace ?? "") === ns)
                .map((item) => {
                  const name = label(item);
                  const direct = allows(item, "add");
                  return (
                    <div
                      className="reading-choice"
                      key={item.id}
                      title={description(item)}
                      onContextMenu={(e) => {
                        e.preventDefault();
                        if (choosing || disabled) return;
                        const trigger =
                          (e.target instanceof Element &&
                            e.target.closest("button")) ||
                          e.currentTarget.querySelector("button");
                        if (!trigger) return;
                        showMore({
                          item,
                          anchor:
                            e.clientX || e.clientY
                              ? { x: e.clientX, y: e.clientY, trigger }
                              : buttonAnchor(trigger),
                        });
                      }}
                      onKeyDown={(e) => {
                        if (
                          !choosing &&
                          !disabled &&
                          (e.key === "ContextMenu" ||
                            (e.shiftKey && e.key === "F10"))
                        ) {
                          e.preventDefault();
                          e.stopPropagation();
                          if (e.target instanceof HTMLElement)
                            showMore({ item, anchor: buttonAnchor(e.target) });
                        }
                      }}
                    >
                      <button
                        aria-label={
                          (choosing
                            ? "选择 "
                            : direct
                              ? "添加 "
                              : "明确目标 ") + name
                        }
                        data-tag-direct-write={
                          (!choosing && direct) || undefined
                        }
                        aria-pressed={
                          choosing ? selection.includes(item.id) : undefined
                        }
                        disabled={disabled || (choosing && item.singleOnly)}
                        aria-haspopup={
                          !choosing && !direct ? "menu" : undefined
                        }
                        onClick={(event) => choose(item, event.currentTarget)}
                      >
                        <Icon
                          name={
                            choosing && selection.includes(item.id)
                              ? "checkSharp"
                              : direct
                                ? "plus"
                                : "info"
                          }
                          width={15}
                          height={15}
                        />
                        <span>
                          {name}
                          {item.singleOnly ? "（单选）" : ""}
                        </span>
                      </button>
                      {!choosing && (
                        <button
                          aria-label={"更多操作 · " + name}
                          title={"更多操作 · " + description(item)}
                          aria-haspopup="menu"
                          aria-expanded={more?.item.id === item.id}
                          disabled={disabled}
                          onClick={({ currentTarget }) =>
                            showMore({
                              item,
                              anchor: buttonAnchor(currentTarget),
                            })
                          }
                        >
                          <Icon name="moreVertical" width={15} height={15} />
                        </button>
                      )}
                    </div>
                  );
                })}
            </div>
          ))}
          {choosing && (
            <div className="reading-line">
              {kinds.map((kind) => (
                <button
                  key={kind}
                  disabled={
                    disabled ||
                    !selected.length ||
                    !selected.every((item) => allows(item, kind))
                  }
                  onClick={() => confirm({ items: selected, kind })}
                >
                  <Icon name={options[kind].icon} width={16} height={16} />
                  {actions[kind][0]}（{selected.length}）
                </button>
              ))}
            </div>
          )}
        </>
      )}
      {more && (
        <CandidateMenu
          {...more}
          onOutsidePress={onOutsidePress}
          disabled={disabled}
          close={() => showMore(undefined)}
          map={map}
          choose={(kind) => {
            if (kind === "block") confirm({ items: [more.item], kind });
            else apply([more.item], kind);
          }}
        />
      )}
      {confirmation && (
        <ConfirmDialog
          title={
            actions[confirmation.kind][0] +
            "（" +
            confirmation.items.length +
            "）"
          }
          message={
            <div className="reading-confirm">
              <p>{actions[confirmation.kind][1]}</p>
              {confirmation.items.map((item) => (
                <div key={item.id}>
                  {group(item)} · {label(item)}
                </div>
              ))}
            </div>
          }
          action={actions[confirmation.kind][2]}
          actionClass={
            confirmation.kind === "block" || confirmation.kind === "ignore"
              ? "danger"
              : "primary"
          }
          onCancel={() => confirm(undefined)}
          onConfirm={() => apply(confirmation.items, confirmation.kind)}
        />
      )}
    </section>
  );
}

function CandidateMenu({
  item,
  anchor,
  disabled,
  close,
  choose,
  map,
  onOutsidePress,
}: {
  item: ReadingCandidate;
  onOutsidePress?: MenuOutsidePress;
  anchor: MenuAnchor;
  disabled: boolean;
  close: () => void;
  choose: (kind: Choice) => void;
  map: (word: string) => void;
}) {
  const rawTags = Array.from(new Set(item.rawTags));
  const items: MenuItem[] = kinds
    .filter((kind) => allows(item, kind))
    .map((kind) => ({
      ...options[kind],
      disabled,
      run: () => choose(kind),
    }));
  const canMap = item.actions.length > 0;
  const words = canMap
    ? rawTags.filter((value) => value && value !== "[路径已隐藏]")
    : [];
  words.forEach((word, index) =>
    items.push({
      label: words.length > 1 ? "将「" + word + "」识别为…" : "识别为…",
      scope: "本库",
      icon: "arrow",
      disabled,
      separator: index === 0 && items.length > 0,
      run: () => map(word),
    }),
  );
  if (!items.length) items.push({ label: "关闭", icon: "close", run: close });
  return (
    <ContextMenu
      label={menuLabel}
      onOutsidePress={onOutsidePress}
      dismissOnly
      anchor={anchor}
      items={items}
      onClose={close}
      heading={
        <div className="reading-menu-title">
          <strong>
            {group(item)} · {label(item)}
          </strong>
          {!!rawTags.length && words.length <= 1 && (
            <span>原词 · {rawTags.join("、")}</span>
          )}
          {item.state === "clarify" && <span>请先核对分类与目标</span>}
          {!!item.pendingIds.length && <span>含已有待选</span>}
          {item.singleOnly && <span>达到自动上限，仅可单选</span>}
        </div>
      }
    />
  );
}
