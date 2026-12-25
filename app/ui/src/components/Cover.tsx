import { useEffect, useRef, useState } from "react";
import { coverUrl, type EditionId, type WorkCard } from "../ipc";
import type { LibraryStore } from "../state/libraryStore";
import { useCardPreference } from "./CardPreferences";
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
  const fit = useCardPreference("coverFit");
  return (
    <div className={`cover-image cover-${card.status} cover-fit-${fit}`}>
      <CoverPicture
        key={card.primaryEditionId + ":" + card.coverRev}
        id={card.primaryEditionId}
        rev={store.coverRevision(card)}
        title={card.title}
        format={card.format}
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

export function CoverPicture({
  id,
  rev,
  title,
  format,
  store,
  preview,
  large,
}: {
  id: EditionId;
  rev: string;
  title: string;
  format?: WorkCard["format"];
  store: LibraryStore;
  preview?: PreviewCover;
  large?: boolean;
}) {
  const [image, setImage] = useState(() => ({
    rev,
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
        <Icon name={format === "folder" ? "folder" : "file"} />
        <span>{format ? formatLabels[format] : "封面暂不可用"}</span>
      </div>
    );
  }
  return (
    <img
      key={image.attempt}
      className="cover-picture"
      alt={large ? title + "的封面" : ""}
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
