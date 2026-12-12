import { useState } from "react";
import { displayDate, displayPath } from "../components/displays";
import { ConfirmDialog } from "../components/Feedback";
import { commands, type RootDto } from "../ipc";
import { useFeedback } from "../state/feedback";

export function IndexCopyPrompt({
  roots,
  reload,
}: {
  roots?: RootDto[];
  reload: () => void;
}) {
  const [deciding, setDeciding] = useState<RootDto>();
  const [answered, setAnswered] = useState<ReadonlySet<RootDto["id"]>>(
    () => new Set(),
  );
  const { report } = useFeedback();
  const root =
    deciding ??
    roots?.find((root) => root.pendingIndexCopy && !answered.has(root.id));
  const copy = root?.pendingIndexCopy;
  if (!root || !copy) return null;
  const path = displayPath(root.path ?? root.lastKnownPath);

  async function decide(selected: RootDto, restore: boolean) {
    setDeciding(selected);
    const rootId = selected.id;
    try {
      await commands.rootsRestoreIndex(
        restore ? { rootId } : { rootId, restore },
      );
      // 刷新完成前仍可能读到包含这个根目录的旧快照。
      setAnswered((previous) => new Set(previous).add(rootId));
      reload();
    } catch (error) {
      report(error);
    } finally {
      setDeciding(undefined);
    }
  }

  return (
    <ConfirmDialog
      key={root.id}
      title="恢复资料库索引"
      message={
        <>
          {path}
          <br />
          {`这个文件夹里有之前保存的索引（${copy.works.toLocaleString("zh-CN")} 件作品，保存于 ${displayDate(copy.writtenAt)}），要恢复吗？`}
        </>
      }
      action="恢复"
      cancelAction="不恢复"
      actionClass="primary"
      busy={deciding !== undefined}
      onCancel={() => void decide(root, false)}
      onConfirm={() => void decide(root, true)}
    />
  );
}
