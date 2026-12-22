import { CoverPicture, type PreviewCover } from "../components/Cover";
import { Icon } from "../components/Icon";
import type { LibraryStore } from "../state/libraryStore";
import type { SeriesDto, SmartCollection } from "../ipc";

export function Collage({
  item,
  store,
  preview,
}: {
  item: SeriesDto | SmartCollection;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  const covers = (item.previewCovers ?? [])
    .filter((c) => c.coverRev)
    .slice(0, 4);
  if (
    !covers.length &&
    "coverEditionId" in item &&
    item.coverEditionId &&
    item.coverRev
  )
    covers.push({ editionId: item.coverEditionId, coverRev: item.coverRev });
  return (
    <span className="collage" data-count={covers.length} aria-hidden="true">
      {covers.length ? (
        covers.map(
          (c) =>
            c.coverRev && (
              <CoverPicture
                key={c.editionId + ":" + c.coverRev}
                id={c.editionId}
                rev={c.coverRev}
                title={item.name}
                store={store}
                preview={preview}
              />
            ),
        )
      ) : (
        <Icon name="image" />
      )}
    </span>
  );
}
