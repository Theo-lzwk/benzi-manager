import { useRef, useState } from "react";
import { ConfirmDialog } from "../../components/Feedback";
import { commands, type AdRemoval, type EditionId } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";

export function useAdRemoval(
  editionId: EditionId,
  after: (pages: number[]) => Promise<void> | void,
  before?: () => Promise<void>,
  onFailure?: (pages: number[]) => Promise<void> | void,
) {
  const [confirm, setConfirm] = useUiPref("ads.confirmDelete");
  const [plan, setPlan] = useState<AdRemoval>();
  const [skip, setSkip] = useState(false);
  const [busy, setBusy] = useState(false);
  const locked = useRef(false);
  const { report, notify } = useFeedback();
  async function run(confirmed?: AdRemoval) {
    if (locked.current) return;
    locked.current = true;
    setBusy(true);
    try {
      const next =
        confirmed ?? (await commands.adsRemovalPreview({ editionId }));
      if (!confirmed && confirm === "true") {
        setSkip(false);
        setPlan(next);
        return;
      }
      if (before) await before();
      let count: number;
      try {
        count = await commands.adsRemovePages(next);
      } catch (error) {
        setPlan(undefined);
        report(error);
        await onFailure?.(next.pages);
        return;
      }
      if (confirmed && skip) setConfirm("false");
      setPlan(undefined);
      notify(`已删除 ${count} 张广告页，原文件在回收站`);
      await after(next.pages);
    } catch (error) {
      setPlan(undefined);
      report(error);
    } finally {
      locked.current = false;
      setBusy(false);
    }
  }
  return {
    busy: busy || !!plan,
    start: () => void run(),
    dialog: plan && (
      <ConfirmDialog
        title="删除广告页"
        action="确认删除"
        busy={busy}
        onCancel={() => setPlan(undefined)}
        onConfirm={() => void run(plan)}
        message={
          <>
            <strong
              style={{
                overflowWrap: "anywhere",
                display: "block",
                marginBottom: 10,
              }}
            >
              {plan.path.replace(/^\\\\\?\\/, "")}
            </strong>
            <p>
              共 {plan.pages.length} 张广告页 · 第{" "}
              {plan.pages.map((p) => p + 1).join("、")} 页
            </p>
            <p>
              {plan.folder
                ? "这些图片将移到 Windows 回收站，其他文件保持不变。"
                : "原压缩包将移到 Windows 回收站，原位置换成去掉广告页的新包。"}
            </p>
            <label style={{ display: "block", marginTop: 12 }}>
              <input
                type="checkbox"
                checked={skip}
                disabled={busy}
                onChange={(e) => setSkip(e.target.checked)}
              />{" "}
              以后不再询问
            </label>
          </>
        }
      />
    ),
  };
}
