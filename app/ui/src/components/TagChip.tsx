import { Icon } from "./Icon";

type TagChipProps = { label: string } & (
  | { variant: "readonly"; name: string; onActivate: () => void }
  | ({ variant: "removable"; onActivate: () => void; onRemove: () => void } & (
      | {
          kind: "work";
          onEdit?: () => void;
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
        aria-label={work ? "筛选 Tag " + label : undefined}
        disabled={work && work.tagId < 1}
        onClick={props.onActivate}
      >
        {label}
      </button>
      {work?.onEdit && (
        <button
          aria-label={"编辑 Tag " + label}
          title="编辑 Tag 与原词对照"
          onClick={work.onEdit}
          disabled={work.busy || work.tagId < 1}
        >
          ✎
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
