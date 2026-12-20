import { useState } from "react";
import { flushSync } from "react-dom";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { ConfirmDialog } from "../../components/Feedback";
import { commands, type EditionId, type WorkCard } from "../../ipc";
import { useFeedback } from "../../state/feedback";

// 确认态由页面持有，菜单关闭或列表刷新都不会改变已选的版本。
export function useEditionTrash(onTrashed: (id: EditionId) => void) {
  const { notify, report } = useFeedback();
  const [target, setTarget] = useState<{
    editionId: EditionId;
    title: string;
  }>();
  const [busy, setBusy] = useState(false);

  async function confirm() {
    if (!target || busy) return;
    setBusy(true);
    try {
      await commands.editionTrash({ editionId: target.editionId });
    } catch (error) {
      report(error);
      return;
    } finally {
      // 返回操作会优先关闭最上层弹窗，先确保确认框已卸载。
      flushSync(() => {
        setBusy(false);
        setTarget(undefined);
      });
    }
    notify("已移到回收站");
    onTrashed(target.editionId);
  }

  return {
    request: (editionId: EditionId, title: string) =>
      setTarget({ editionId, title }),
    dialog: target && (
      <ConfirmDialog
        title="移到回收站"
        message={`将把「${target.title}」移到 Windows 回收站，之后可在回收站中还原。`}
        action="移到回收站"
        busy={busy}
        onCancel={() => setTarget(undefined)}
        onConfirm={() => void confirm()}
      />
    ),
  };
}

export function WorkMenu({
  anchor,
  card,
  close,
  open,
  read,
  trash,
}: {
  anchor: MenuAnchor;
  card?: WorkCard | null;
  close: () => void;
  open: () => void;
  read: () => void;
  trash: (id: EditionId, title: string) => void;
}) {
  const { report } = useFeedback();
  const disabledReason = !card
    ? card === null
      ? "作品已移除"
      : "正在读取…"
    : card.status === "offline"
      ? "资料库离线"
      : card.status === "missing"
        ? "文件已失效"
        : undefined;
  return (
    <ContextMenu
      anchor={anchor}
      label="作品操作"
      onClose={close}
      items={[
        { label: "作品详情", run: open },
        { label: "阅读", run: read },
        {
          label: "文件",
          children: [
            {
              label: "在资源管理器中显示",
              disabledReason,
              run: () => {
                if (card)
                  void commands
                    .editionReveal({ editionId: card.primaryEditionId })
                    .catch(report);
              },
            },
          ],
        },
        {
          label: "移到回收站",
          separator: true,
          disabledReason:
            disabledReason ??
            (card?.status === "unreadable" ? "版本无法读取" : undefined),
          run: () => {
            if (card) trash(card.primaryEditionId, card.title);
          },
        },
      ]}
    />
  );
}
