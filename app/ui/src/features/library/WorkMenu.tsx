import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { commands, type WorkCard } from "../../ipc";
import { useFeedback } from "../../state/feedback";

export function WorkMenu({
  anchor,
  card,
  close,
  open,
  read,
}: {
  anchor: MenuAnchor;
  card?: WorkCard | null;
  close: () => void;
  open: () => void;
  read: () => void;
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
        { label: "打开详情", run: open },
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
      ]}
    />
  );
}
