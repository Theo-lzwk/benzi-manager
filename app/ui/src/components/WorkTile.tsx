import { inOtherDialog } from "./activeLayer";
import { memo, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { commands, type WorkCard, type WorkId, type EditionId } from "../ipc";
import type { LibraryStore } from "../state/libraryStore";
import { useFeedback } from "../state/feedback";
import { useCardPreference } from "./CardPreferences";
import { cleanWorkTitle } from "./cleanTitle";
import { Heart, Rating } from "./Rating";
import { GlossTitle } from "./GlossTitle";
import { Cover, type PreviewCover } from "./Cover";
import { formatLabels } from "./displays";
import { Icon } from "./Icon";

export type WorkListProps = {
  store: LibraryStore;
  preview?: PreviewCover;
  refresh: number;
  pendingRatings: React.RefObject<Set<WorkId>>;
  openPage?: (id: WorkId) => void;
  open: (id: WorkId | undefined) => void;
  openViewer: (
    id: EditionId,
    title: string,
    startPage?: number,
    workId?: WorkId,
  ) => void;
};
export type Quick = { card: WorkCard; trigger: HTMLButtonElement };
export type QuickActions = { active?: WorkId; show: (next: Quick) => void };

export function RatingCaption({
  card,
  actions,
}: {
  card: WorkCard;
  actions?: QuickActions;
}) {
  const caption = (
    <span className="rating-caption">
      <Heart fill={card.rating === null ? 0 : 1} />
      {card.rating}
    </span>
  );
  if (!actions) return card.rating === null ? null : caption;
  return (
    <button
      type="button"
      className="quick-trigger"
      title="快捷评分"
      aria-label="快捷评分"
      data-empty={card.rating === null}
      aria-expanded={actions.active === card.id}
      onKeyDown={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onClick={(event) => {
        event.stopPropagation();
        actions.show({ card, trigger: event.currentTarget });
      }}
    >
      {caption}
    </button>
  );
}

export function QuickRating({
  quick,
  close,
  saved,
  pending,
}: {
  quick: Quick;
  close: () => void;
  saved: () => void;
  pending: React.RefObject<Set<WorkId>>;
}) {
  const { card, trigger } = quick;
  const panel = useRef<HTMLDivElement>(null);
  const [busy, setBusy] = useState(false);
  const { report } = useFeedback();
  useLayoutEffect(() => {
    const popup = panel.current!;
    const rect = trigger.getBoundingClientRect();
    const { width, height } = popup.getBoundingClientRect();
    popup.style.left =
      Math.max(8, Math.min(rect.left, innerWidth - width - 8)) + "px";
    popup.style.top =
      Math.max(
        8,
        rect.bottom + height + 12 > innerHeight
          ? rect.top - height - 4
          : rect.bottom + 4,
      ) + "px";
    popup.querySelector("button")?.focus({ preventScroll: true });
    function outside(event: Event) {
      if (inOtherDialog(event.target, popup)) return;
      if (
        event instanceof MouseEvent &&
        (event.button === 3 || event.button === 4)
      )
        return;
      if (
        event.target instanceof Node &&
        !trigger.contains(event.target) &&
        !popup.contains(event.target)
      )
        close();
    }
    function escape(event: globalThis.KeyboardEvent) {
      if (event.key === "Escape" && !document.querySelector("dialog[open]")) {
        event.stopPropagation();
        close();
        trigger.focus({ preventScroll: true });
      }
    }
    document.addEventListener("keydown", escape, true);
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("click", outside, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("keydown", escape, true);
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("click", outside, true);
      window.removeEventListener("resize", close);
    };
  }, [trigger, close]);
  async function save(rating: number | null) {
    if (pending.current.has(card.id)) return;
    pending.current.add(card.id);
    setBusy(true);
    try {
      await commands.workSetRating({ workId: card.id, rating });
      saved();
    } catch (error) {
      report(error);
      setBusy(false);
    } finally {
      pending.current.delete(card.id);
    }
  }
  return createPortal(
    <div
      ref={panel}
      className="quick-rating"
      role="group"
      aria-label="快捷评分"
    >
      <Rating
        disabled={busy}
        value={card.rating}
        onChange={(value) => void save(value)}
      />
      <button
        type="button"
        className="icon-action"
        title="清除评分"
        aria-label="清除评分"
        disabled={busy}
        onClick={() => void save(null)}
      >
        <Icon name="eraser" />
      </button>
    </div>,
    document.body,
  );
}

export const Tile = memo(function Tile({
  card,
  store,
  preview,
  actions,
}: {
  actions?: QuickActions;
  card?: WorkCard | null;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  const titleOnly = useCardPreference("display.titleOnly");
  if (!card)
    return (
      <div
        className="tile-skeleton"
        aria-label={card === null ? "作品已移除" : "正在读取卡片"}
      />
    );
  return (
    <>
      <Cover card={card} store={store} preview={preview} />
      <div className="tile-label">
        <span className="tile-title" title={card.title}>
          <GlossTitle
            text={
              titleOnly === "true" ? cleanWorkTitle(card.title) : card.title
            }
          />
        </span>
        <span className="tile-meta">
          <span>
            {formatLabels[card.format]} <span aria-hidden="true">·</span>{" "}
            {card.pageCount} 页
          </span>
          <RatingCaption card={card} actions={actions} />
        </span>
      </div>
    </>
  );
});
