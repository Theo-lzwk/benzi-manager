import type { Detail } from "../api";
import type { Target } from "../shared";
import { Title } from "../shared";
import { FoldComicReader } from "../FoldComicReader";
export function MediaViewerRouter({
  work,
  target,
  exit,
}: {
  work: Detail;
  target: Target;
  exit: () => void;
}) {
  const id = target.editionId ?? work.editions.find((v) => v.available)?.id;
  if (work.kind === "comic")
    return id == null ? (
      <p>没有可用版本</p>
    ) : (
      <FoldComicReader editionId={id} start={target.page} exit={exit} />
    );
  return (
    <section>
      <h1>
        <Title text={work.title} />
      </h1>
      <p>{work.tags.map((t) => t.name).join(" · ")}</p>
      <p>评分 · {work.rating == null ? "未评分" : work.rating / 2}</p>
      <p>感想与笔记 · {work.notes || "暂无"}</p>
      <p>该媒体类型（{work.kind}）的播放器将在后续版本上线。</p>
    </section>
  );
}
