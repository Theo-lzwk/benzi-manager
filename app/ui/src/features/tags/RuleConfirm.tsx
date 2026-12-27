import { useEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../../components/Feedback";
import type { LocalMapping } from "../../ipc";
import { tagNames } from "../detail/tagNames";

function skipped(key: string) {
  try {
    return localStorage.getItem(key) === "true";
  } catch {
    return false;
  }
}

const actions = { block: "屏蔽", clear: "取消屏蔽", map: "记住对照" };

export function RuleConfirm({
  libraryUid,
  changes,
  cancellableBatchIds,
  action = actions[changes[0].action],
  message,
  busy = false,
  onCancel,
  onConfirm,
}: {
  libraryUid: string;
  changes: LocalMapping[];
  cancellableBatchIds?: number[];
  action?: string;
  message?: string;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: (cancelBatchIds: number[]) => void;
}) {
  const [remember, setRemember] = useState(false);
  const once = useRef(false);
  const first = changes[0];
  const key =
    "benzi.ui.ruleConfirm." + libraryUid + "." + first.action + "." + action;
  // 只有已核实无作业的单词常规操作可跳过。批量、移除自定义规则和取消任务均须确认。
  const optional =
    changes.length === 1 &&
    cancellableBatchIds?.length === 0 &&
    (first.action !== "clear" || action === actions.clear);
  const [previous] = useState(() => (skipped(key) ? key : undefined));
  const skip = optional && previous === key;
  useEffect(() => {
    if (skip && !busy && !once.current) {
      once.current = true;
      onConfirm([]);
    }
  }, [skip, busy, onConfirm]);
  if (skip) return null;
  const target =
    changes.length === 1
      ? "「" + first.rawTag + "」"
      : changes.length + " 个原词";
  const effect =
    first.action === "block"
      ? "后续导入跳过，已知来源与在线共享。已有 Tag 和对照保留，可在「词库与规则 → 已屏蔽」恢复。"
      : first.action === "clear" && action === actions.clear
        ? "以后按屏蔽前的规则处理。可在「词库与规则 → 名称对照表」再次屏蔽。"
        : first.action === "clear"
          ? "移除自定义对照，后续按默认规则处理。已有 Tag 保留，可在「词库与规则 → 名称对照表」重新指定。"
          : "影响后续导入，已导入的 Tag 和单部否决保留。可在「词库与规则 → 名称对照表」修改。";
  return (
    <ConfirmDialog
      title={first.action === "block" ? "屏蔽原词" : action}
      action={"确认" + action}
      actionClass={
        cancellableBatchIds?.length || first.action === "block"
          ? "danger"
          : "primary"
      }
      busy={busy}
      message={
        <>
          <div>
            {target}
            {first.namespace &&
              " → " +
                tagNames[first.namespace] +
                (changes.length === 1 ? " · " + first.name : "")}
          </div>
          <div>{message ?? effect}</div>
          {!!cancellableBatchIds?.length && (
            <strong>
              同时取消 {cancellableBatchIds.length} 个未完成的批次（#
              {cancellableBatchIds.join("、#")}
              ），无法继续或重试。已导入的部分可撤销。
            </strong>
          )}
          {optional && (
            <label className="close-remember">
              <input
                type="checkbox"
                checked={remember}
                disabled={busy}
                onChange={(event) => setRemember(event.currentTarget.checked)}
              />
              当前资料库同类操作不再提醒
            </label>
          )}
        </>
      }
      onCancel={onCancel}
      onConfirm={() => {
        if (remember && optional) {
          try {
            localStorage.setItem(key, "true");
          } catch {
            // 偏好不可写时仍执行本次明确确认的操作。
          }
        }
        onConfirm(cancellableBatchIds ?? []);
      }}
    />
  );
}
