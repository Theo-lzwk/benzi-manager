import { mediaName, tagLabel } from "../tags";
import type { Detail } from "../api";
import type { ReaderTarget } from "../navigation";
import { Title } from "../shared";
import { FoldComicReader } from "../FoldComicReader";
export function MediaViewerRouter({
  work,
  target,
  exit,
}: {
  work: Detail;
  target: ReaderTarget;
  exit: () => void;
}) {
  const id = target.editionId ?? work.editions.find((v) => v.available)?.id;
  if (work.kind === "comic")
    return id == null ? (
      <p>没有可用版本</p>
    ) : (
      <FoldComicReader
        editionId={id}
        start={target.page}
        takeStart={target.takeStart}
        work={work}
        initialRating={work.rating}
        exit={exit}
      />
    );
  return (
    <section>
      <h1>
        <Title text={work.title} />
      </h1>
      <p>{work.tags.map(tagLabel).join(" · ")}</p>
      <p>评分 · {work.rating == null ? "未评分" : work.rating}</p>
      <p>感想与笔记 · {work.notes || "暂无"}</p>
      <p>该媒体类型（{mediaName(work.kind)}）的播放器将在后续版本上线。</p>
    </section>
  );
}
