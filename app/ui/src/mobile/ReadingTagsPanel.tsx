import {
  useContext,
  useEffect,
  type ReactNode,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type {
  Detail,
  MobileReadingOperation,
  MobileReadingSnapshot as Snapshot,
} from "./api";
import { IconButton, Glyph } from "./Icon";
import { useBackLayer, useMobile, useModalDialog } from "./shared";
import { isPointerClick, tagPress } from "./tagPress";
import { groupTags, tagLabel, tagGroup } from "./tags";
import {
  ReadingTagsServer,
  useReadingFailure,
  useReadingTags,
  type ReadingTags,
} from "./readingTags";
import "./readingTags.css";

export { ReadingTagsServer };
type Tag = Detail["tags"][number];
type Row = Snapshot["candidates"][number];
type Choice = Extract<MobileReadingOperation, { kind: "select" }>["action"];

const actions = {
  add: ["添加到本作", "仅添加到本作。", "确认添加"],
  addAndFavorite: [
    "添加并设为本库常用",
    "添加到本作并设为本库常用，不会开启自动采纳。",
    "确认添加并设常用",
  ],
  ignore: ["本作忽略", "仅本作不再推荐和自动添加。", "确认忽略"],
  block: [
    "本库永久屏蔽",
    "本库不再推荐和自动导入，保留已添加的标签。可在桌面 Tag 管理中解除。",
    "确认屏蔽",
  ],
};
const options = {
  add: { icon: "添加", label: "添加到本作", scope: "" },
  addAndFavorite: {
    icon: "星标",
    label: "设为常用",
    scope: "本库 · 同时添加到本作",
  },
  ignore: { icon: "忽略", label: "忽略", scope: "本作" },
  block: { icon: "屏蔽", label: "屏蔽", scope: "本库" },
} as const;
const choices = Object.keys(actions) as Choice[];
function allows(item: Row, kind: Choice) {
  return (
    item.actions.includes(kind) &&
    (kind === "ignore" ||
      kind === "block" ||
      (item.state !== "clarify" && item.namespace !== null))
  );
}

export function ReadingTagsNotice({ workId }: { workId: number }) {
  const failed = useReadingFailure(workId);
  const server = useContext(ReadingTagsServer);
  return failed && server !== "" ? (
    <p className="mobileTagNotice" role="alert">
      标签保存未确认，请重新打开标签面板核对
    </p>
  ) : null;
}

export function useTagChips(
  admin: boolean,
  disabled: boolean,
  decide: (tag: Tag, action: "accept" | "ignore" | "remove") => void,
) {
  const { api } = useMobile();
  const removal = useSyncExternalStore(
    api.onCapabilitiesChanged,
    api.supportsTagRemoval,
  );
  function confirmed(t: Tag, go?: () => void, credit = false) {
    return (
      <span {...tagPress} className="confirmedTag" key={t.id}>
        {go ? (
          <button className={credit ? "creditLink" : "tagChip"} onClick={go}>
            {tagLabel(t)}
          </button>
        ) : (
          <span className="tagChip">{tagLabel(t)}</span>
        )}
        {admin && removal && (
          <IconButton
            icon="关闭"
            label={"移除 Tag " + tagLabel(t)}
            disabled={disabled}
            onClick={() => decide(t, "remove")}
          />
        )}
      </span>
    );
  }
  function suggested(t: Tag) {
    return (
      <span
        {...tagPress}
        key={"s-" + t.id}
        className="suggestion"
        title={t.source === "local" ? "待选 · 本地元数据" : "待选"}
      >
        {tagLabel(t)}
        {admin && (
          <>
            <IconButton
              icon="添加"
              label={"采纳 " + tagLabel(t)}
              disabled={disabled}
              onClick={() => decide(t, "accept")}
            />
            <IconButton
              icon="忽略"
              label={"忽略 " + tagLabel(t)}
              disabled={disabled}
              onClick={() => decide(t, "ignore")}
            />
          </>
        )}
      </span>
    );
  }
  return { confirmed, suggested };
}

export function FormalTags({
  tags,
  suggestions,
  confirmed,
  suggested,
}: {
  tags: Tag[];
  suggestions?: Tag[];
  confirmed: (t: Tag) => ReactNode;
  suggested: (t: Tag) => ReactNode;
}) {
  const groups = groupTags(tags);
  return (
    <section className="mobileTagPanel" aria-label="正式标签">
      <h3 className="tagsHeading">正式标签（{tags.length}）</h3>
      {groups.map(([name, items]) => (
        <div key={name} className="mobileTagLine">
          <small>
            {name} {items.length}
          </small>
          <div className="tagFlow">{items.map((t) => confirmed(t))}</div>
        </div>
      ))}
      {!!suggestions?.length && (
        <>
          <h3 className="tagsHeading">其他待选（{suggestions.length}）</h3>
          <div className="tagFlow">{suggestions.map(suggested)}</div>
        </>
      )}
    </section>
  );
}

// 阅读器不提供跳转，详情页复用相同的正式标签和旧建议操作。
export function ReadingTagsPanel({ work }: { work: Detail }) {
  const reading = useReadingTags(work, true);
  const chips = useTagChips(reading.admin, reading.locked, (tag, action) =>
    reading.decide(action, tag.id),
  );
  if (!reading.active) return null;
  const { tags, suggestions } = reading.displayed;
  return (
    <div className="mobileTagPanel">
      <FormalTags tags={tags} suggestions={suggestions} {...chips} />
      <ReadingCandidates reading={reading} />
    </div>
  );
}

function warning(snapshot?: Snapshot) {
  if (snapshot?.status === "conflict") return "版本信息有冲突，请逐项核对";
  if (snapshot?.status !== "unavailable") return;
  if (snapshot.issues.some((x) => x === "size_limit" || x === "field_limit"))
    return "自带标签超出大小或字段限制";
  if (snapshot.issues.some((x) => x === "offline" || x === "inactive"))
    return "部分版本不在线，请检查资料库";
  if (snapshot.issues.includes("encoding")) return "无法识别自带标签的文字编码";
  return "部分自带标签读取失败，请检查文件格式";
}
function TagToast({ message }: { message: string }) {
  const [visible, setVisible] = useState(true);
  useEffect(() => {
    const timer = window.setTimeout(() => setVisible(false), 2400);
    return () => window.clearTimeout(timer);
  }, []);
  return visible ? (
    <span className="mobileTagNotice" role="status">
      {message}
    </span>
  ) : null;
}

export function ReadingCandidates({ reading }: { reading: ReadingTags }) {
  if (!reading.active) return null;
  const { snapshot, error, busy, retryRequest, prompt, feedback } = reading;
  const message = error ?? warning(snapshot);
  const item = prompt && snapshot?.formal.find((t) => t.id === prompt.tag);
  return (
    <>
      {!snapshot && !busy && !message && (
        <span className="muted" role="status">
          正在检查作品标签…
        </span>
      )}
      {!!message && (
        <div {...tagPress} role="alert" className="mobileTagLine">
          {message}
          {retryRequest && (
            <button disabled={busy} onClick={reading.retry}>
              重试保存
            </button>
          )}
          <button disabled={busy} onClick={reading.reload}>
            重新读取
          </button>
        </div>
      )}
      {busy ? (
        <span role="status" className="mobileTagNotice">
          正在保存标签…
        </span>
      ) : (
        feedback && <TagToast key={snapshot?.revision} message={feedback} />
      )}
      {item && prompt && reading.admin && (
        <div {...tagPress} key={prompt.original} className="mobileTagPrompt">
          多部作品都选了「{tagGroup(item.namespace)} · {item.name}
          」，设为本库常用？不会开启自动采纳。
          <div className="mobileTagLine">
            {(["favorite", "later", "never"] as const).map((answer, i) => (
              <button
                key={answer}
                disabled={reading.locked}
                onClick={() =>
                  reading.submit({
                    kind: "respond",
                    tag: item.id,
                    original: prompt.original,
                    answer,
                  })
                }
              >
                {answer === "favorite" && <Glyph icon="星标" />}
                {["设为本库常用", "稍后", "不再提示"][i]}
              </button>
            ))}
          </div>
        </div>
      )}
      {snapshot && snapshot.status !== "disabled" && snapshot.remaining > 0 && (
        <Choices
          key={JSON.stringify([
            snapshot.libraryUid,
            snapshot.workId,
            snapshot.mode,
            snapshot.revision,
          ])}
          snapshot={snapshot}
          reading={reading}
        />
      )}
    </>
  );
}

function Choices({
  snapshot,
  reading,
}: {
  snapshot: Snapshot;
  reading: ReadingTags;
}) {
  const server = useContext(ReadingTagsServer);
  const { identity } = useMobile();
  const admin = reading.admin && snapshot.mode !== null;
  const pref =
    admin && server
      ? "mobile.readingTags." +
        JSON.stringify([
          server,
          identity?.userId,
          snapshot.libraryUid,
          snapshot.mode,
        ])
      : undefined;
  const [expanded, expand] = useState(() => {
    try {
      return !!pref && localStorage.getItem(pref) === "open";
    } catch {
      return false;
    }
  });
  const [selected, select] = useState<string[]>();
  const [more, show] = useState<Row>();
  const [confirm, ask] = useState<Choice>();
  const items = more
    ? [more]
    : snapshot.candidates.filter((item) => selected?.includes(item.id));
  function close() {
    if (confirm) ask(undefined);
    else if (more) show(undefined);
    else select(undefined);
  }
  useBackLayer("drawer", more || selected ? close : undefined);
  const dialog = useModalDialog(!!more || !!confirm);
  useLayoutEffect(() => {
    // 确认和返回都落在安全的返回按钮，避免在原来的滚动位置误按。
    const node = dialog.current;
    if (!node) return;
    node.scrollTo?.({ top: 0 });
    node.querySelector("button")?.focus({ preventScroll: true });
  }, [dialog, confirm]);
  function toggle() {
    expand(!expanded);
    select(undefined);
    try {
      if (pref) localStorage.setItem(pref, expanded ? "closed" : "open");
    } catch {
      /* 禁用存储时只记本次 */
    }
  }
  function apply(kind: Choice, rows = items) {
    if (
      reading.locked ||
      !admin ||
      !rows.length ||
      !rows.every((item) => allows(item, kind))
    )
      return;
    show(undefined);
    ask(undefined);
    select(undefined);
    reading.submit({
      kind: "select",
      action: kind,
      ids: rows.map((t) => t.id),
    });
  }
  function choose(row: Row) {
    if (selected) {
      if (!row.singleOnly)
        select(
          selected.includes(row.id)
            ? selected.filter((id) => id !== row.id)
            : [...selected, row.id],
        );
    } else if (allows(row, "add")) apply("add", [row]);
    else show(row);
  }
  const counts = Object.entries(snapshot.counts);
  return (
    <section
      {...tagPress}
      className="mobileReadingTags"
      aria-label="作品自带标签"
      onKeyDown={(e) => {
        if (e.key === "Escape" && (more || selected) && !e.defaultPrevented) {
          e.preventDefault();
          e.stopPropagation();
          close();
        }
      }}
    >
      <div className="mobileTagLine">
        <button
          className="mobileTagToggle"
          aria-expanded={expanded}
          onClick={toggle}
        >
          作品自带标签（{snapshot.remaining}）<Glyph icon="展开" />
        </button>
        {expanded && admin && (
          <IconButton
            icon={selected ? "关闭" : "多选"}
            data-tag-action={selected ? "cancel" : "select"}
            label={selected ? "取消选择" : "批量选择"}
            disabled={reading.locked}
            onClick={() => select(selected ? undefined : [])}
          />
        )}
      </div>
      {!expanded ? (
        <small className="muted">
          {counts.map(([ns, n]) => tagGroup(ns) + " " + n).join(" · ")}
        </small>
      ) : (
        <>
          <small className="muted">
            {admin && snapshot.mode
              ? { manual: "手动", learning: "学习", curated: "常用优先" }[
                  snapshot.mode
                ] +
                " · " +
                (selected
                  ? "本作已选 " + items.length + " 项"
                  : "轻点添加，长按核对原词")
              : "只读"}
          </small>
          {counts.map(([ns, n]) => (
            <div key={ns} className="mobileTagLine">
              <small className="muted">
                {tagGroup(ns)} {n}
              </small>
              <div className="tagFlow">
                {snapshot.candidates
                  .filter((row) => (row.namespace ?? "") === ns)
                  .map((row) => (
                    <Candidate
                      key={row.id}
                      row={row}
                      admin={admin}
                      selected={selected?.includes(row.id)}
                      locked={reading.locked}
                      more={() => show(row)}
                      choose={() => choose(row)}
                    />
                  ))}
              </div>
            </div>
          ))}
          {selected && (
            <div className="mobileTagLine mobileTagBatch">
              {choices.map((kind) => (
                <button
                  key={kind}
                  disabled={
                    reading.locked ||
                    !items.length ||
                    !items.every((t) => allows(t, kind))
                  }
                  data-tag-action={JSON.stringify(selected)}
                  onClick={() => ask(kind)}
                >
                  <Glyph icon={options[kind].icon} />
                  {actions[kind][0]}（{items.length}）
                </button>
              ))}
            </div>
          )}
        </>
      )}
      {(more || confirm) && (
        <dialog
          className="mobileTagMenu"
          ref={dialog}
          aria-label={confirm ? "确认标签操作" : "标签操作"}
          onClick={(e) => {
            if (e.target === e.currentTarget) close();
          }}
          onCancel={(e) => {
            e.preventDefault();
            close();
          }}
        >
          <div className="mobileTagMenuBody">
            <div className="mobileTagLine">
              <strong>
                {confirm
                  ? actions[confirm][0] + "（" + items.length + "）"
                  : tagGroup(more!.namespace) + " · " + more!.name}
              </strong>
              <IconButton
                icon="关闭"
                label="返回标签"
                data-tag-action={confirm ?? "menu"}
                onClick={close}
              />
            </div>
            {confirm ? (
              <>
                <p>{actions[confirm][1]}</p>
                {items.map((t) => (
                  <p key={t.id}>
                    {tagGroup(t.namespace)} · {t.name}
                  </p>
                ))}
                <button
                  className={
                    confirm === "block" || confirm === "ignore"
                      ? "danger"
                      : "primary"
                  }
                  disabled={reading.locked}
                  data-tag-action={JSON.stringify([
                    confirm,
                    items.map((t) => t.id),
                  ])}
                  onClick={() => apply(confirm)}
                >
                  <Glyph icon={options[confirm].icon} />
                  {actions[confirm][2]}
                </button>
              </>
            ) : (
              more && (
                <>
                  {Array.from(new Set(more.rawTags)).map((raw) => (
                    <p key={raw}>原词 · {raw}</p>
                  ))}
                  {!!more.pendingIds.length && <p>已合并旧待选</p>}
                  {more.singleOnly && <p>已达自动上限，仅可单选。</p>}
                  {more.state === "clarify" && <p>请先核对分类和目标。</p>}
                  <div className="mobileTagActions">
                    {choices
                      .filter((kind) => allows(more, kind))
                      .map((kind) => (
                        <button
                          key={kind}
                          disabled={reading.locked}
                          onClick={() =>
                            kind === "block" ? ask(kind) : apply(kind)
                          }
                        >
                          <Glyph icon={options[kind].icon} />
                          {options[kind].label}
                          {options[kind].scope && (
                            <small>{options[kind].scope}</small>
                          )}
                        </button>
                      ))}
                  </div>
                  <p className="muted">请在桌面 Tag 管理中设置原词对照。</p>
                </>
              )
            )}
          </div>
        </dialog>
      )}
    </section>
  );
}

function Candidate({
  row,
  admin,
  locked,
  selected,
  choose,
  more,
}: {
  row: Row;
  admin: boolean;
  locked: boolean;
  selected?: boolean;
  choose: () => void;
  more: () => void;
}) {
  const touch = useRef({ x: 0, y: 0, timer: 0, ignore: false });
  function cancel() {
    window.clearTimeout(touch.current.timer);
  }
  useLayoutEffect(() => cancel, [locked, selected]);
  const name = row.name || "待确认标签";
  if (!admin)
    return <span className="mobileTagChoice mobileTagReadOnly">{name}</span>;
  const extra = selected === undefined;
  return (
    <span className="mobileTagChoice" data-selected={selected || undefined}>
      <button
        disabled={locked || (selected !== undefined && row.singleOnly)}
        aria-pressed={selected}
        aria-haspopup={extra && !allows(row, "add") ? "dialog" : undefined}
        title={
          extra
            ? allows(row, "add")
              ? "轻点添加，长按核对原词"
              : "核对原词与目标"
            : undefined
        }
        onPointerDown={(e) => {
          cancel();
          const p = touch.current;
          p.ignore = false;
          p.x = e.clientX;
          p.y = e.clientY;
          if (extra && !locked && e.isPrimary !== false && e.button === 0)
            p.timer = window.setTimeout(() => {
              p.ignore = true;
              more();
            }, 450);
        }}
        onPointerMove={(e) => {
          const p = touch.current;
          if (Math.hypot(e.clientX - p.x, e.clientY - p.y) > 8) {
            cancel();
            p.ignore = true;
          }
        }}
        onPointerCancel={() => {
          cancel();
          touch.current.ignore = true;
        }}
        onPointerLeave={cancel}
        onPointerUp={cancel}
        onContextMenu={(e) => {
          e.preventDefault();
          if (
            extra &&
            !locked &&
            !touch.current.ignore &&
            e.nativeEvent.button === 2
          ) {
            cancel();
            touch.current.ignore = true;
            more();
          }
        }}
        onClick={(e) => {
          cancel();
          if (!touch.current.ignore || !isPointerClick(e.nativeEvent)) choose();
          touch.current.ignore = false;
        }}
        onKeyDown={(e) => {
          touch.current.ignore = false;
          if (
            extra &&
            !locked &&
            (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10"))
          ) {
            e.preventDefault();
            cancel();
            more();
          }
        }}
      >
        <Glyph
          icon={selected ? "勾选" : allows(row, "add") ? "添加" : "待确认"}
        />
        {name}
        {row.singleOnly && <small>单选</small>}
      </button>
      {extra && (
        <IconButton
          icon="更多"
          aria-haspopup="dialog"
          label={"更多操作 " + name}
          disabled={locked}
          onClick={more}
        />
      )}
    </span>
  );
}
