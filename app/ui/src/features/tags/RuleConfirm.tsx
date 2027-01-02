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

// 按钮连击保护与提交共用同一条偏好。仅核实没有未完成批次的单条操作可选。
export function rulePreference(
  libraryUid: string,
  kind: LocalMapping["action"],
  batches?: number[],
  count = 1,
  action = actions[kind],
) {
  const key = "benzi.ui.ruleConfirm." + libraryUid + "." + kind + "." + action;
  const optional =
    count === 1 &&
    batches?.length === 0 &&
    (kind !== "clear" || action === actions.clear);
  return { key, optional, skip: optional && skipped(key) };
}

export function RuleConfirm({
  force = false,
  libraryUid,
  changes,
  cancellableBatchIds,
  action = actions[changes[0].action],
  message,
  busy = false,
  onCancel,
  onConfirm,
}: {
  force?: boolean;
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
  const {
    key,
    optional,
    skip: remembered,
  } = rulePreference(
    libraryUid,
    first.action,
    cancellableBatchIds,
    changes.length,
    action,
  );
  const [previous] = useState(() => (remembered ? key : undefined));
  const skip = !force && optional && previous === key;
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
      ? "后续导入跳过，已知来源与在线共享。已有 Tag 和次级 Tag 规则保留，可在「词库与规则 → 屏蔽管理」恢复。"
      : first.action === "clear" && action === actions.clear
        ? "只取消原词屏蔽，以后按屏蔽前的规则处理。不影响按标签设置的屏蔽。可在「词库与规则 → Tag管理 → 更多规则 → 次级 Tag」再次屏蔽。"
        : first.action === "clear"
          ? "移除自定义次级 Tag 规则，后续按默认规则处理。已有 Tag 保留，可在「词库与规则 → Tag管理 → 更多规则 → 次级 Tag」重新指定。"
          : "影响后续导入，已导入的 Tag 和单部否决保留。可在「词库与规则 → Tag管理 → 更多规则 → 次级 Tag」修改。";
  // 确认框使用新名称，偏好键仍由原操作生成。
  const label = action === actions.map ? "保存次级 Tag" : action;
  return (
    <ConfirmDialog
      title={first.action === "block" ? "屏蔽原词" : label}
      action={"确认" + label}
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
          {!force && optional && (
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
