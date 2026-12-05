export function WorkCount({
  count,
  total,
}: {
  count?: number;
  total?: number;
}) {
  const digits = String(Math.max(total ?? 0, count ?? 0)).length;
  return (
    <span
      className="work-count"
      style={{ minWidth: digits + "ch" }}
      role={count ? "img" : undefined}
      aria-label={count ? count + " 本" : undefined}
      aria-hidden={count ? undefined : true}
    >
      {count || null}
    </span>
  );
}

export function CountedOption({
  label,
  count,
  total,
  selected,
  truncate,
}: {
  label: string;
  count?: number;
  total?: number;
  selected?: boolean;
  truncate?: boolean;
}) {
  return (
    <span className="counted-option" data-empty={count === 0 && !selected}>
      <span
        className="counted-option-label"
        title={label}
        style={
          truncate
            ? {
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }
            : undefined
        }
      >
        {label}
      </span>
      <WorkCount count={count} total={total} />
    </span>
  );
}
