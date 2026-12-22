import { useId, createContext, useContext, useState, useCallback } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./Icon";
export const DetailTags = createContext(false);

type TagChipProps = { label: string } & (
  | { variant: "readonly"; name: string; onActivate: () => void }
  | ({ variant: "removable"; onActivate: () => void; onRemove: () => void } & (
      | {
          kind: "work";
          tagId: number;
          automatic: boolean;
          highlighted: boolean;
          busy: boolean;
        }
      | { kind: "filter" | "search"; title: string }
    ))
  | {
      variant: "pending";
      name: string;
      summary: boolean;
      lowConfidence: boolean;
      busy: boolean;
      onDecide: (accept: boolean) => void;
    }
);

/** 标签只分派用户动作，筛选、删除确认与建议处理由调用方负责。 */
export function TagChip(props: TagChipProps) {
  const { label } = props;
  const acceptId = useId();
  const ignoreId = useId();
  const merge = useContext(DetailTags);
  const [target, setTarget] = useState<Element | null>(null);
  const locate = useCallback((marker: HTMLLIElement | null) => {
    setTarget(
      marker?.closest(".detail-body")?.querySelector(".detail-tags") ?? null,
    );
  }, []);
  if (props.variant === "readonly") {
    return (
      <button
        type="button"
        className="tag library-link"
        title={label}
        aria-label={"筛选标签 " + props.name}
        onClick={props.onActivate}
      >
        {label}
      </button>
    );
  }
  if (props.variant === "pending") {
    const { name, summary, busy, onDecide } = props;
    const chip = (
      <li className="tag automatic" data-low-confidence={props.lowConfidence}>
        <span title={label}>{label}</span>
        <button
          type="button"
          aria-labelledby={merge ? acceptId : undefined}
          aria-label={merge ? "接受" : "接受建议 " + name}
          title="接受"
          aria-keyshortcuts="Enter Delete"
          disabled={busy}
          onClick={() => onDecide(true)}
          onKeyDown={(event) => {
            if (event.key === "Enter" || event.key === "Delete") {
              event.preventDefault();
              if (!busy && !event.repeat) onDecide(event.key === "Enter");
            }
          }}
        >
          {merge && (
            <span id={acceptId} className="visually-hidden">
              接受建议 {name}
            </span>
          )}
          <Icon name="checkSharp" width={15} height={15} />
        </button>
        <button
          type="button"
          aria-label={
            merge ? "忽略" : (summary ? "忽略建议 " : "拒绝建议 ") + name
          }
          aria-labelledby={merge ? ignoreId : undefined}
          title="忽略"
          disabled={busy}
          onClick={() => onDecide(false)}
        >
          {merge && (
            <span id={ignoreId} className="visually-hidden">
              拒绝建议 {name}
            </span>
          )}
          <Icon name="close" width={15} height={15} />
        </button>
      </li>
    );
    if (!merge) return chip;
    return (
      <>
        <li
          hidden
          ref={locate}
          className={target ? "merged-marker" : undefined}
        />
        {target
          ? createPortal(
              <ul className="suggestion-tags inline-suggestion">{chip}</ul>,
              target,
            )
          : chip}
      </>
    );
  }
  const work = props.kind === "work" ? props : undefined;
  const Wrapper = work ? "li" : "span";
  return (
    <Wrapper
      className={
        work
          ? work.automatic
            ? "tag automatic"
            : "tag"
          : props.kind === "search"
            ? "filter-chip filter-search-chip"
            : "filter-chip"
      }
      id={work ? "detail-tag-" + work.tagId : undefined}
      data-highlighted={work?.highlighted}
    >
      <button
        type="button"
        className={work ? "tag-filter-link" : undefined}
        title={props.kind === "work" ? label : props.title}
        aria-label={work ? "筛选标签 " + label : undefined}
        disabled={work && work.tagId < 1}
        onClick={props.onActivate}
      >
        {label}
      </button>
      <button
        type="button"
        disabled={work?.busy}
        aria-label={
          props.kind === "work"
            ? "删除标签 " + label
            : "移除条件 " + props.title
        }
        onClick={props.onRemove}
      >
        {work ? (
          <Icon name="close" width="13" height="13" />
        ) : (
          <span className="filter-close">
            <Icon name="close" />
          </span>
        )}
      </button>
    </Wrapper>
  );
}
