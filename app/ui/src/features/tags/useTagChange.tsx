import { useState } from "react";
import { ConfirmDialog } from "../../components/Feedback";
import {
  commands,
  type TagDto,
  type TagsChange,
  type TagsChangeArgs,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { tagNames } from "../detail/tagNames";
import { invalidatePreview } from "./PreviewSession";

type Plan = { request: TagsChangeArgs; impact: TagsChange };

// 详情、已有 Tag 和原词表共用预检。确认时原样提交这次预检的令牌，过期后不自动重试。
export function useTagChange(
  libraryUid: string | undefined,
  changed: () => void,
) {
  const { report, notify } = useFeedback();
  const [busy, setBusy] = useState(false);
  const [plan, setPlan] = useState<Plan>();

  async function commit({ request, impact }: Plan) {
    const result = await commands.tagsChange({
      ...request,
      token: impact.token,
    });
    invalidatePreview();
    window.dispatchEvent(
      new CustomEvent("benzi:tag-changed", {
        detail: { from: impact.tag, to: result.tag },
      }),
    );
    changed();
    notify(
      `已${impact.conflict ? "合并" : "更新"}「${result.tag.name}」，影响 ${impact.tag.workCount} 部作品，联动 ${impact.rawTags.length} 个原名称`,
    );
  }
  async function change(
    source: TagDto,
    target: Pick<TagDto, "namespace" | "name">,
    mergeId?: number,
  ) {
    if (!libraryUid || busy || plan) return;
    const request = {
      libraryUid,
      tagId: source.id,
      oldNamespace: source.namespace,
      oldName: source.name,
      namespace: target.namespace,
      name: target.name.trim(),
      token: null,
    };
    setBusy(true);
    try {
      const impact = await commands.tagsChange(request);
      if (mergeId !== undefined && impact.conflict?.id !== mergeId) {
        notify("合并目标已变化，请重新选择。");
        return;
      }
      const next = { request, impact };
      if (
        impact.conflict ||
        impact.historyWorks ||
        impact.uncertain.length ||
        impact.cancellableBatchIds.length ||
        impact.tag.workCount !== source.workCount
      ) {
        setPlan(next);
      } else {
        await commit(next);
      }
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }
  async function confirm() {
    if (!plan || busy) return;
    setBusy(true);
    try {
      await commit(plan);
    } catch (error) {
      report(error);
    } finally {
      setPlan(undefined);
      setBusy(false);
    }
  }
  return {
    busy,
    change,
    dialog: plan && (
      <ConfirmDialog
        title={plan.impact.conflict ? "合并 Tag" : "确认修改 Tag"}
        action={plan.impact.conflict ? "合并" : "确认修改"}
        busy={busy}
        onCancel={() => setPlan(undefined)}
        onConfirm={() => void confirm()}
        message={<Impact {...plan} />}
      />
    ),
  };
}

function Impact({ impact, request }: Plan) {
  const { tag, conflict, uncertain, rawTags, cancellableBatchIds } = impact;
  const target = conflict ?? request;
  return (
    <div className="tag-settings-form">
      <p>
        「{tagNames[tag.namespace]} · {tag.name}」（{tag.workCount} 部作品）将
        {conflict ? "合并到" : "改为"}「{tagNames[target.namespace]} ·{" "}
        {target.name}」{conflict && `（已有 ${conflict.workCount} 部作品）`}。
        {conflict && "合并不能撤销。"}
      </p>
      {!!impact.historyWorks && (
        <p>另同步 {impact.historyWorks} 部作品的历史对应或待确认建议。</p>
      )}
      {rawTags.length > 0 && (
        <p>
          同步更新 {rawTags.length} 个原名称，包括{" "}
          {rawTags.slice(0, 3).join("、")}
          {rawTags.length > 3 ? " 等" : ""}。
        </p>
      )}
      {uncertain.length > 0 && (
        <p>
          {uncertain.length}{" "}
          个原名称的部分历史对应关系无法确定，将保留这些历史记录（
          {uncertain.slice(0, 3).join("、")}
          {uncertain.length > 3 ? " 等" : ""}）。
        </p>
      )}
      {cancellableBatchIds.length > 0 && (
        <p className="text-danger">
          将取消 {cancellableBatchIds.length} 个未完成的批次（#
          {cancellableBatchIds.join("、#")}），无法继续或重试。
        </p>
      )}
    </div>
  );
}
