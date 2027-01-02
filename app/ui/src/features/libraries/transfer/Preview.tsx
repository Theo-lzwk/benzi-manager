import { useId, useLayoutEffect, useRef, useState } from "react";
import { displayPath, displaySize } from "../../../components/displays";
import type {
  PartitionChoice,
  PartitionCounts,
  PartitionDecision,
} from "../../../ipc";
import type { Plan } from "./transaction";

const labels: Record<PartitionChoice, string> = {
  retained: "仅留在原库",
  moved: "仅归入新库",
  both: "两库都保留",
  acknowledgeLoss: "我接受此项失效",
};
function Counts({ counts, title }: { counts: PartitionCounts; title: string }) {
  const metrics = [
    ["失效", counts.missing],
    ["无法读取", counts.unreadable],
    ["进度", counts.progress],
    ["阅读记录", counts.readingSessions],
    ["版本收藏", counts.editionFavorites],
    ["页面标记", counts.pageMarks],
  ].filter(([, value]) => value !== null);
  return (
    <div className="transfer-card">
      <strong>{title}</strong>
      <div>
        {counts.works} 部作品 · {counts.editions} 个版本
      </div>
      <div className="muted">
        {counts.roots.length} 个根目录 {counts.roots.join("、")}
      </div>
      {metrics.length > 0 && (
        <div className="muted">
          {metrics.map(([label, value]) => label + " " + value).join(" · ")}
        </div>
      )}
    </div>
  );
}

export function Preview({
  plan,
  busy,
  cancel,
  confirm,
}: {
  plan: Plan;
  busy: boolean;
  cancel: () => void;
  confirm: (decisions: PartitionDecision[], claim: boolean) => void;
}) {
  const { preview: p, source, path } = plan;
  const [choices, choose] = useState(new Map<string, PartitionChoice>());
  const [claim, setClaim] = useState(false);
  const prefix = useId();
  const heading = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    // 目录较多时，预览按钮可能已滚到窗口下方。切到结果后先核对来源和目标。
    heading.current?.focus({ preventScroll: true });
    heading.current?.scrollIntoView?.({ block: "start" });
  }, []);
  const legacy = p.originalUid === null;
  const split = p.mode === "split";
  const target = p.name ?? source.current;
  const decisions = p.conflicts.flatMap(({ key }) => {
    const choice = choices.get(key);
    return choice ? [{ key, choice }] : [];
  });
  const remaining = p.conflicts.length - decisions.length;
  return (
    <>
      <div className="transfer-preview-heading" ref={heading} tabIndex={-1}>
        <strong>
          {p.mode !== "restore" && <span className="transfer-step">3</span>}
          预览 ·{" "}
          {split
            ? "从「" + source.current + "」拆出"
            : p.mode === "copy"
              ? "另存为新库"
              : "恢复并替换本库"}
          「{target}」
        </strong>
        {p.conflicts.length > 0 && (
          <div aria-live="polite" className="transfer-next">
            {remaining > 0
              ? `共 ${p.conflicts.length} 项，尚有 ${remaining} 项待决定。请在下方逐项选择后再确认。`
              : "所有项目已决定，请核对后确认。"}
          </div>
        )}
        {path && <div className="muted">{path}</div>}
        <div>
          预计需要 {displaySize(Number(p.requiredBytes))} 可用空间
          {p.originalVersion !== null && " · 备份数据版本 " + p.originalVersion}
        </div>
      </div>
      <div className="transfer-counts">
        {plan.replacedRoots && (
          <div className="transfer-card">
            <strong>即将被替换 · {source.current}</strong>
            <div>
              {source.works === null ? "作品数未知" : source.works + " 部作品"}{" "}
              · {plan.replacedRoots.length} 个根目录
            </div>
            {plan.replacedRoots.map((root) => (
              <div className="muted" key={root.id}>
                {displayPath(root.path ?? root.lastKnownPath)} ·{" "}
                {root.editionCount} 个版本{root.online ? "" : " · 离线"}
              </div>
            ))}
          </div>
        )}
        {p.retained && (
          <Counts
            counts={p.retained}
            title={(split ? "原库保留" : "恢复后") + " · " + source.current}
          />
        )}
        {p.moved && (
          <Counts counts={p.moved} title={"移入「" + p.name + "」"} />
        )}
      </div>
      <div>
        {split
          ? "进度随版本迁移，跨库作品拆为两部。保留内部回滚快照。"
          : p.mode === "restore"
            ? (legacy ? "" : "已核对备份属于本库。") +
              "恢复前会先备份当前数据。恢复后，备份以来的本库更改将被替换。"
            : "只创建独立的新库，不覆盖已登记的库。备份中的目录不能与已登记的目录重叠。"}
        {p.mode !== "restore" && "新库默认不共享。"}作品文件保持原样。
      </div>
      {p.impacts.length > 0 && (
        <details className="transfer-card">
          <summary>受影响的数据（{p.impacts.length} 项）</summary>
          {p.impacts.map(({ side, label, count }, index) => (
            <div key={index}>
              {side === "retained" && !label.startsWith("原库")
                ? "原库 · "
                : side === "moved" && !label.startsWith("新库")
                  ? "新库 · "
                  : ""}
              {label} × {count}
            </div>
          ))}
        </details>
      )}
      {p.conflicts.map(({ key, label, subject, count, allowed }, index) => (
        <div
          key={key}
          role="group"
          aria-label={label + " · " + subject}
          className="transfer-card"
        >
          <strong>
            {index + 1}. {label} × {count}
          </strong>
          <div>{subject}</div>
          <div className="transfer-actions">
            {allowed.map((choice) => (
              <label key={choice}>
                <input
                  type={choice === "acknowledgeLoss" ? "checkbox" : "radio"}
                  name={prefix + index}
                  disabled={busy}
                  checked={choices.get(key) === choice}
                  onChange={(e) => {
                    const next = new Map(choices);
                    if (e.target.checked) next.set(key, choice);
                    else next.delete(key);
                    choose(next);
                  }}
                />
                {labels[choice]}
              </label>
            ))}
          </div>
        </div>
      ))}
      {legacy && (
        <label className="transfer-card">
          <input
            type="checkbox"
            checked={claim}
            disabled={busy}
            onChange={(e) => setClaim(e.target.checked)}
          />{" "}
          确认将无身份旧备份归入{p.mode === "copy" ? "新库" : "本库"}「{target}
          」
        </label>
      )}
      <div className="transfer-actions transfer-footer">
        {remaining > 0 && <span>还有 {remaining} 项待决定</span>}
        {!remaining && (
          <span className="muted">确认后将重启应用，请在启动后核对结果。</span>
        )}
        <button type="button" disabled={busy} onClick={cancel}>
          取消预览
        </button>
        <button
          type="button"
          disabled={busy || remaining > 0 || (legacy && !claim)}
          className="primary"
          onClick={() => confirm(decisions, claim)}
        >
          确认并重启
        </button>
      </div>
    </>
  );
}
