import { Icon } from "./Icon";

type TagChipProps = { label: string } & (
  | { variant: "readonly"; name: string; onActivate: () => void }
  | ({ variant: "removable"; onActivate: () => void; onRemove: () => void } & (
      | {
          kind: "work";
          onEdit?: () => void;
          workCount?: number;
          tagId: number;
          automatic: boolean;
          highlighted: boolean;
          busy: boolean;
        }
      | { kind: "filter" | "search"; title: string; actionLabel?: string }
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
  if (props.variant === "readonly") {
    return (
      <button
        type="button"
        className="tag tag-readonly"
        title={label}
        aria-label={"筛选 Tag " + props.name}
        onClick={props.onActivate}
      >
        {label}
      </button>
    );
  }
  if (props.variant === "pending") {
    const { name, summary, busy, onDecide } = props;
    return (
      <li className="tag pending" data-low-confidence={props.lowConfidence}>
        <span title={label}>{label}</span>
        <button
          type="button"
          aria-label={"接受建议 " + name}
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
          <Icon name="checkSharp" width={15} height={15} />
        </button>
        <button
          type="button"
          aria-label={(summary ? "忽略建议 " : "拒绝建议 ") + name}
          title="忽略"
          disabled={busy}
          onClick={() => onDecide(false)}
        >
          <Icon name="close" width={15} height={15} />
        </button>
      </li>
    );
  }
  const actionLabel = props.kind === "filter" ? props.actionLabel : undefined;
  const work = props.kind === "work" ? props : undefined;
  const editLabel =
    `修改本库标签「${label}」` +
    (work?.workCount === undefined ? "" : `，影响 ${work.workCount} 部作品`);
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
        title={props.kind === "work" ? label : (actionLabel ?? props.title)}
        aria-label={work ? "筛选 Tag " + label : actionLabel}
        disabled={work && work.tagId < 1}
        onClick={props.onActivate}
      >
        {label}
      </button>
      {work?.onEdit && (
        <button
          type="button"
          aria-label={editLabel}
          title={editLabel}
          onClick={work.onEdit}
          onKeyDown={(event) => {
            // 弹窗关闭后焦点回到这里，不能用尚未松开的确认键重新打开。
            if (event.repeat && (event.key === "Enter" || event.key === " "))
              event.preventDefault();
          }}
          disabled={work.busy || work.tagId < 1}
        >
          <Icon name="edit" width={14} height={14} />
        </button>
      )}
      <button
        type="button"
        disabled={work?.busy}
        aria-label={
          props.kind === "work"
            ? "删除 Tag " + label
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
