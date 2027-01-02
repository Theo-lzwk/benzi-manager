import {
  useState,
  useId,
  useEffect,
  useRef,
  useLayoutEffect,
  useEffectEvent,
  type TouchEvent as ReactTouchEvent,
} from "react";
import { useFeedback } from "../../state/feedback";
import { departing } from "../../state/departure";
import { commands, toIpcError, type TagNamespace } from "../../ipc";
import { TagChoices, useTagChoices, type ChoiceItem } from "./TagChoices";
import { NewTagReview } from "./NewTagReview";
import { additionInput, type Addition } from "./tagAddition";
import { namespaces, tagNames } from "./tagNames";

// 批量浮层或抽屉关闭后，触摸的结束事件仍发给原节点，但兼容 click
// 会重新命中背后的封面。仅取消已卸载触点的点击，不阻止正常滚动。
function protectTouch(event: ReactTouchEvent<HTMLFormElement>) {
  for (const { target, identifier } of Array.from(event.changedTouches)) {
    if (!(target instanceof Element)) continue;
    const controller = new AbortController();
    const finish = (end: Event) => {
      if (
        !(end instanceof TouchEvent) ||
        !Array.from(end.changedTouches).some((t) => t.identifier === identifier)
      )
        return;
      controller.abort();
      if (end.type === "touchend" && !target.isConnected) end.preventDefault();
    };
    const options = { signal: controller.signal, passive: false };
    target.addEventListener("touchend", finish, options);
    target.addEventListener("touchcancel", finish, options);
  }
}

export function TagEditor({
  invalidatePress,
  target,
  onAdded,
  disabled,
  add,
  onEmptyBackspace,
  onResetBackspace,
}: {
  disabled: boolean;
  invalidatePress: (form: Element) => void;
  target: number | string;
  onAdded?: () => void;
  add: (
    choice: Addition,
    onFailure: (error: unknown) => void,
  ) => Promise<boolean>;
  onEmptyBackspace?: () => void;
  onResetBackspace?: () => void;
}) {
  // 标签列表与编辑器同属一个详情区。仅悬停或键盘聚焦时读取名字，避免逐标签预取。
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    const list = form.current?.parentElement?.querySelector(".detail-tags");
    if (!list) return;
    let current = true;
    async function describe(button: HTMLElement) {
      const id = Number(button.closest("li")?.id.slice("detail-tag-".length));
      const query = button.textContent;
      if (!query || !id) return;
      let cursor: number | null = null;
      do {
        const page = await commands.tagsUsage({
          namespace: null,
          query,
          cursor,
          limit: 200,
        });
        if (!current || button.textContent !== query) return;
        const item = page.items.find((row) => row.tag.id === id);
        if (item) {
          button.title = [item.tag.name, ...item.otherNames].join(" · ");
          return;
        }
        cursor = page.next;
      } while (cursor !== null);
    }
    function hover(event: Event) {
      const button = event.target;
      if (button instanceof HTMLElement && button.matches(".tag-filter-link")) {
        void describe(button).catch(() => {
          button.title = button.textContent ?? "";
        });
      }
    }
    list.addEventListener("mouseover", hover);
    list.addEventListener("focusin", hover);
    return () => {
      current = false;
      list.removeEventListener("mouseover", hover);
      list.removeEventListener("focusin", hover);
    };
  }, []);
  const [namespace, setNamespace] = useState<TagNamespace | null>(null);
  const [text, setText] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const id = useId();
  const choices = useTagChoices();
  const { name, namespace: prefix, literal } = additionInput(text);
  const scope = prefix ?? namespace;
  const [review, setReview] = useState(false);
  const [problem, warn] = useState("");
  const [composing, compose] = useState(false);
  const revision = useRef(0);
  const running = useRef<{ reopen: boolean } | null>(null);
  const { report } = useFeedback();

  function dismiss() {
    choices.change();
    setReview(false);
  }
  function search(value = text, filter = namespace) {
    const parsed = additionInput(value);
    setReview(false);
    choices.change({
      query: parsed.name || null,
      namespace: parsed.namespace ?? filter,
      cursor: null,
      literal: parsed.literal,
      literalCursor: parsed.literal ? null : undefined,
    });
  }
  function cancel() {
    dismiss();
    input.current?.focus({ preventScroll: true });
  }
  function invalidate() {
    if (form.current) invalidatePress(form.current);
  }
  // 作品范围切换时，保留文字，丢弃旧按下、选中和待确认操作。切回原值也不复活。
  const [previous, setPrevious] = useState({ target, disabled });
  if (previous.target !== target || previous.disabled !== disabled) {
    setPrevious({ target, disabled });
    if (previous.target !== target || disabled) {
      dismiss();
      warn("");
    }
  }
  const resetPress = useEffectEvent(invalidate);
  useLayoutEffect(() => {
    revision.current++;
    resetPress();
  }, [text, namespace, composing, target]);
  useLayoutEffect(() => {
    if (disabled) resetPress();
  }, [disabled]);
  function stopRecovery() {
    if (running.current) running.current.reopen = false;
  }
  const leave = useEffectEvent(() => {
    stopRecovery();
    onResetBackspace?.();
    invalidate();
    dismiss();
    compose(false);
  });
  useEffect(() => {
    const loseFocus = () => leave();
    window.addEventListener("blur", loseFocus);
    return () => window.removeEventListener("blur", loseFocus);
  }, []);

  async function submit(choice: Addition) {
    onResetBackspace?.();
    if (
      !form.current ||
      disabled ||
      running.current ||
      composing ||
      departing()
    )
      return;
    // 核对层将卸载，先把本层焦点移回保留的输入框。回执到达时不再移动焦点。
    const submission = {
      reopen: form.current.contains(document.activeElement),
    };
    running.current = submission;
    if (submission.reopen) input.current?.focus({ preventScroll: true });
    invalidate();
    dismiss();
    warn("");
    const submitted = ++revision.current;
    // 错误就近显示，避免浮层通知挡住新候选。编辑器已关闭时仍由原反馈入口报告。
    let message = "";
    const success = await add(choice, (error) => {
      if (!form.current || submitted !== revision.current || departing())
        report(error);
      else message = toIpcError(error).message;
    });
    running.current = null;
    if (!form.current || submitted !== revision.current || departing()) return;
    if (!success) {
      warn(
        message +
          " " +
          (choice.kind === "existing"
            ? "未能添加，请重新选择已有标签。"
            : "未能新建，请重新核对。"),
      );
      if (
        submission.reopen &&
        document.hasFocus() &&
        form.current.contains(document.activeElement)
      )
        search();
      return;
    }
    setText("");
    onAdded?.();
  }
  function pick(item: ChoiceItem) {
    if (choices.page?.items.includes(item))
      void submit({ kind: "existing", tag: item.row.selection });
  }
  const items = choices.page?.items ?? [];
  const active = choices.active ? items.indexOf(choices.active) : -1;
  return (
    <form
      ref={form}
      className="tag-editor"
      // 点击或拖选说明文字时让浏览器把焦点留在本层，不抢占 Tab 顺序或阻止选字。
      tabIndex={-1}
      onChangeCapture={() => {
        invalidate();
        onResetBackspace?.();
      }}
      onPointerDownCapture={onResetBackspace}
      onClickCapture={onResetBackspace}
      onTouchStartCapture={protectTouch}
      onSubmit={(event) => event.preventDefault()}
      onBlur={(event) => {
        onResetBackspace?.();
        if (event.currentTarget.contains(event.relatedTarget)) return;
        stopRecovery();
        dismiss();
      }}
      onKeyDown={(event) => {
        const ime =
          composing ||
          event.nativeEvent.isComposing ||
          event.nativeEvent.keyCode === 229;
        if (
          event.target === input.current &&
          event.key === "Backspace" &&
          text === "" &&
          onEmptyBackspace &&
          !disabled &&
          !ime &&
          !event.altKey &&
          !event.ctrlKey &&
          !event.metaKey &&
          !event.shiftKey &&
          !departing()
        ) {
          event.preventDefault();
          if (!event.repeat) onEmptyBackspace();
          return;
        }
        onResetBackspace?.();
        if (ime && event.key === "Escape") {
          event.stopPropagation();
          return;
        }
        if (event.key === "Escape") stopRecovery();
        if (event.key === "Escape" && (review || choices.request)) {
          event.preventDefault();
          event.stopPropagation();
          invalidate();
          cancel();
          return;
        }
        if (
          event.target instanceof HTMLButtonElement &&
          (event.key === "Enter" || (ime && event.key === " "))
        ) {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
        if (event.target !== input.current || ime || disabled) return;

        if (event.key === "Enter") {
          event.preventDefault();
          invalidate();
          if (!event.repeat && choices.active) pick(choices.active);
        } else if (
          !review &&
          (event.key === "ArrowUp" || event.key === "ArrowDown")
        ) {
          event.preventDefault();
          if (!choices.request) search();
          if (!items.length) return;
          const step = event.key === "ArrowDown" ? 1 : -1;
          const index =
            ((active < 0 && step < 0 ? 0 : active) + step + items.length) %
            items.length;
          choices.select(items[index]);
          document
            .getElementById(id + "-" + index)
            ?.scrollIntoView?.({ block: "nearest" });
        }
      }}
    >
      <div className="tag-add-fields">
        <select
          aria-label="Tag 命名空间"
          value={scope ?? ""}
          disabled={disabled || !!prefix || composing}
          onChange={(e) => {
            const filter = namespaces.find((n) => n === e.target.value) ?? null;
            setNamespace(filter);
            warn("");
            search(text, filter);
            input.current?.focus();
          }}
        >
          <option value="">全部分类</option>
          {namespaces.map((n) => (
            <option key={n} value={n}>
              {tagNames[n]}
            </option>
          ))}
        </select>
        <input
          ref={input}
          role="combobox"
          aria-label="Tag 名称"
          placeholder="查标签、模糊关键词或原词"
          aria-autocomplete="list"
          aria-expanded={!!items.length}
          aria-controls={items.length ? id : undefined}
          aria-activedescendant={active < 0 ? undefined : id + "-" + active}
          data-popover-focus=""
          value={text}
          readOnly={disabled}
          onClick={() => {
            if (!disabled && !composing && !review && !choices.request)
              search();
          }}
          onBlur={() => choices.select(undefined)}
          onCompositionStart={() => {
            onResetBackspace?.();
            compose(true);
            dismiss();
            invalidate();
          }}
          onCompositionEnd={(e) => {
            onResetBackspace?.();
            compose(false);
            if (!disabled) {
              setText(e.currentTarget.value);
              search(e.currentTarget.value);
            }
          }}
          onChange={(e) => {
            if (disabled) return;
            const value = e.target.value;
            setText(value);
            warn("");
            onResetBackspace?.();
            if (composing || !value) dismiss();
            else search(value);
          }}
        />
        <button
          type="button"
          aria-label="新建 Tag"
          disabled={disabled || review || composing || (!name && !literal)}
          onClick={() => {
            invalidate();
            choices.change();
            warn("");
            setReview(true);
          }}
        >
          新建…
        </button>
      </div>
      {problem && <span role="alert">{problem}</span>}
      {review && !disabled ? (
        <NewTagReview
          name={name}
          literal={literal}
          scope={scope}
          cancel={cancel}
          submit={(choice) => void submit(choice)}
        />
      ) : (
        !disabled && (
          <TagChoices
            choices={choices}
            id={id}
            pick={pick}
            focus={() => input.current?.focus({ preventScroll: true })}
          />
        )
      )}
    </form>
  );
}
