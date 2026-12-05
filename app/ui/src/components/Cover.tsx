import { useEffect, useRef, useState } from "react";
import { coverUrl, type EditionId, type WorkCard } from "../ipc";
import type { LibraryStore } from "../state/libraryStore";
import { useUiPref } from "../state/uiPrefs";
import { formatLabels, statusLabels } from "./displays";
import { Icon } from "./Icon";

export type PreviewCover = (id: EditionId, rev: string) => string;

export function Cover({
  card,
  store,
  preview,
  large,
}: {
  card: WorkCard;
  store: LibraryStore;
  preview?: PreviewCover;
  large?: boolean;
}) {
  const [fit] = useUiPref("coverFit");
  return (
    <div className={`cover-image cover-${card.status} cover-fit-${fit}`}>
      <CoverPicture
        key={card.primaryEditionId + ":" + card.coverRev}
        card={card}
        store={store}
        preview={preview}
        large={large}
      />
      {card.status !== "ok" && (
        <span className="cover-status" title={statusLabels[card.status]}>
          <Icon name={card.status === "offline" ? "offline" : "alert"} />
          {statusLabels[card.status]}
        </span>
      )}
    </div>
  );
}

function CoverPicture({
  card,
  store,
  preview,
  large,
}: {
  card: WorkCard;
  store: LibraryStore;
  preview?: PreviewCover;
  large?: boolean;
}) {
  const id = card.primaryEditionId;
  const [image, setImage] = useState(() => ({
    rev: store.coverRevision(card),
    failed: false,
    attempt: 0,
  }));
  const ready = useRef<{ rev: string; attempt: number } | null>(null);

  useEffect(
    () =>
      store.watchCover(id, (rev) => {
        const notification = {
          rev,
          attempt: (ready.current?.attempt ?? 0) + 1,
        };
        ready.current = notification;
        setImage((current) =>
          current.failed ? { ...notification, failed: false } : current,
        );
      }),
    [id, store],
  );

  if (image.failed) {
    return (
      <div className="cover-placeholder" aria-label="封面暂不可用">
        <Icon name={card.format === "folder" ? "folder" : "file"} />
        <span>{formatLabels[card.format]}</span>
      </div>
    );
  }
  return (
    <img
      key={image.attempt}
      className="cover-picture"
      alt={large ? card.title + "的封面" : ""}
      loading={large ? "eager" : "lazy"}
      decoding="async"
      src={preview ? preview(id, image.rev) : coverUrl(id, image.rev)}
      onError={() => {
        const notification = ready.current;
        setImage((current) => {
          if (current !== image) return current;
          if (notification && notification.attempt > current.attempt) {
            return { ...notification, failed: false };
          }
          return { ...current, failed: true };
        });
      }}
    />
  );
}
