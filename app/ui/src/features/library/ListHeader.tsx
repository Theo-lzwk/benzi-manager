import { useRef, useState, type DragEvent } from "react";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import type { LibraryQuery, SortKey } from "../../ipc";
import { defaultListColumns, type ListColumn } from "../../state/uiPrefs";
import { sortLabels } from "./LibraryToolbar";

const definitions: Record<
  ListColumn,
  { label: string; width: string; sort?: SortKey }
> = {
  title: {
    label: sortLabels.title,
    width: "minmax(180px, 2.5fr)",
    sort: "title",
  },
  rating: { label: sortLabels.rating, width: "0.65fr", sort: "rating" },
  page_count: {
    label: sortLabels.page_count,
    width: "0.65fr",
    sort: "page_count",
  },
  format: { label: "格式", width: "0.8fr" },
  added: { label: sortLabels.added, width: "1fr", sort: "added" },
  last_read: { label: sortLabels.last_read, width: "1fr", sort: "last_read" },
  status: { label: "状态", width: "0.75fr" },
};

export function listColumnTemplate(columns: readonly ListColumn[]) {
  return columns.map((id) => definitions[id].width).join(" ");
}

type Insertion = { id: ListColumn; after: boolean };

function insertion(event: DragEvent<HTMLElement>, id: ListColumn): Insertion {
  const { left, width } = event.currentTarget.getBoundingClientRect();
  return { id, after: event.clientX >= left + width / 2 };
}

export function ListHeader({
  columns,
  setColumns,
  query,
  update,
}: {
  columns: readonly ListColumn[];
  setColumns: (next: readonly ListColumn[]) => void;
  query: LibraryQuery;
  update: (fields: Partial<LibraryQuery>) => void;
}) {
  const [menu, setMenu] = useState<{ id: ListColumn; anchor: MenuAnchor }>();
  const [marker, setMarker] = useState<Insertion>();
  const dragging = useRef<ListColumn>(null);
  const title = useRef<HTMLButtonElement>(null);

  function move(from: ListColumn, { id, after }: Insertion) {
    if (from === id) return;
    const next = columns.filter((column) => column !== from);
    const index = next.indexOf(id);
    if (index === -1) return;
    next.splice(index + Number(after), 0, from);
    if (next.some((column, index) => column !== columns[index]))
      setColumns(next);
  }

  function finishDrag() {
    dragging.current = null;
    setMarker(undefined);
  }

  const index = menu ? columns.indexOf(menu.id) : -1;
  const left = columns[index - 1];
  const right = columns[index + 1];

  return (
    <>
      {columns.map((id) => {
        const { label, sort } = definitions[id];
        const sorted = sort === query.sort;
        return (
          <div
            role="columnheader"
            key={id}
            tabIndex={sort ? undefined : 0}
            draggable
            aria-sort={
              sorted
                ? query.descending
                  ? "descending"
                  : "ascending"
                : undefined
            }
            data-list-insert={
              marker?.id === id
                ? marker.after
                  ? "after"
                  : "before"
                : undefined
            }
            onDragStart={(event) => {
              dragging.current = id;
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData("text/plain", id);
            }}
            onDragOver={(event) => {
              if (!dragging.current) return;
              event.preventDefault();
              event.dataTransfer.dropEffect = "move";
              if (dragging.current === id) setMarker(undefined);
              else setMarker(insertion(event, id));
            }}
            onDragLeave={(event) => {
              if (
                event.relatedTarget instanceof Node &&
                event.currentTarget.contains(event.relatedTarget)
              )
                return;
              setMarker((current) =>
                current?.id === id ? undefined : current,
              );
            }}
            onDrop={(event) => {
              if (!dragging.current) return;
              event.preventDefault();
              move(dragging.current, insertion(event, id));
              finishDrag();
            }}
            onDragEnd={finishDrag}
            onContextMenu={(event) => {
              event.preventDefault();
              const trigger =
                event.currentTarget.querySelector("button") ??
                event.currentTarget;
              setMenu({
                id,
                anchor: { x: event.clientX, y: event.clientY, trigger },
              });
            }}
            onKeyDown={(event) => {
              if (
                event.key !== "ContextMenu" &&
                !(event.shiftKey && event.key === "F10")
              )
                return;
              event.preventDefault();
              const trigger =
                event.currentTarget.querySelector("button") ??
                event.currentTarget;
              const rect = trigger.getBoundingClientRect();
              setMenu({
                id,
                anchor: { x: rect.left, y: rect.bottom, trigger },
              });
            }}
          >
            {sort ? (
              <button
                type="button"
                ref={id === "title" ? title : undefined}
                onClick={() =>
                  update({
                    sort,
                    descending: sorted ? !query.descending : false,
                    randomSeed: null,
                  })
                }
              >
                {label}
                {sorted && (
                  <span aria-hidden="true">
                    {" "}
                    {query.descending ? "↓" : "↑"}
                  </span>
                )}
              </button>
            ) : (
              label
            )}
          </div>
        );
      })}
      {menu && (
        <ContextMenu
          anchor={menu.anchor}
          label={definitions[menu.id].label + "列选项"}
          onClose={() => setMenu(undefined)}
          items={[
            {
              label: "左移",
              disabledReason: left ? undefined : "已在最左侧",
              run: () => {
                if (left) move(menu.id, { id: left, after: false });
              },
            },
            {
              label: "右移",
              disabledReason: right ? undefined : "已在最右侧",
              run: () => {
                if (right) move(menu.id, { id: right, after: true });
              },
            },
            ...defaultListColumns.map((id) => ({
              label: definitions[id].label,
              checked: columns.includes(id),
              disabledReason: id === "title" ? "标题列始终显示" : undefined,
              run: () => {
                if (columns.includes(id)) {
                  if (menu.id === id)
                    title.current?.focus({ preventScroll: true });
                  setColumns(columns.filter((column) => column !== id));
                } else setColumns([...columns, id]);
              },
            })),
          ]}
        />
      )}
    </>
  );
}
