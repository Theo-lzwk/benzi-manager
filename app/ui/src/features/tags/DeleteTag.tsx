import type { PrepareRemoval } from "../library/useLibraryFilters";
import { useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type TagCandidate,
  type TagDeletePreview,
} from "../../ipc";
import { documentClosed, waitForThaw } from "../../ipc/desktop";
import { TagFilterRestoreError } from "../../state/uiPrefs";
import { useFeedback } from "../../state/feedback";
import { tagNames } from "../detail/tagNames";
import { tagRuleError } from "./tagRuleErrors";
import { invalidatePreview } from "./PreviewSession";

function reason(error: unknown) {
  const { code, message, detail } = toIpcError(tagRuleError(error));
  return code === "conflict" && detail
    ? detail.replace(/^关联记录冲突：/u, "")
    : message;
}

function isUnknown(error: unknown) {
  return ["internal", "timeout", "cancelled"].includes(toIpcError(error).code);
}
type Plan = { preview: TagDeletePreview; deadline: number };
type Phase = "checking" | "saving" | { error: string } | Plan;

// 只持有用户按下的这一行。切页或重读会卸载该行，绝不替换选择或续签预检。
export function DeleteTag({
  candidate,
  disabled,
  prepareRemoval,
  changed,
}: {
  candidate: TagCandidate;
  disabled: boolean;
  prepareRemoval: PrepareRemoval;
  changed: () => void;
}) {
  const {
    usage: { tag },
    selection,
  } = candidate;
  const name = tagNames[tag.namespace] + " · " + tag.name;
  const [phase, setPhase] = useState<Phase>();
  const request = useRef<AbortController>(null);
  const { notify } = useFeedback();
  useLayoutEffect(
    () => () => {
      request.current?.abort();
      request.current = null;
    },
    [],
  );
  function failed(message: string) {
    if (request.current) setPhase({ error: message });
    else notify("未删除「" + name + "」。" + message);
  }
  function close() {
    if (phase === "saving") return;
    request.current?.abort();
    request.current = null;
    setPhase(undefined);
  }
  async function check() {
    if (request.current || disabled) return;
    const current = new AbortController();
    request.current = current;
    setPhase("checking");
    const deadline = Date.now() + 300000;
    try {
      const preview = await commands.tagsDeletePreview(selection);
      if (current.signal.aborted) return;
      const target = preview.selection;
      if (
        !preview.token ||
        !target.token ||
        target.token !== selection.token ||
        target.tagId !== tag.id ||
        target.namespace !== tag.namespace ||
        target.name !== tag.name
      ) {
        setPhase({ error: "预检对象已变化，请刷新后重新选择。" });
        return;
      }
      setPhase({ preview, deadline });
    } catch (error) {
      if (!current.signal.aborted) setPhase({ error: reason(error) });
    }
  }
  async function remove(plan: Plan) {
    const current = request.current;
    if (!current || current.signal.aborted || disabled || plan !== phase)
      return;
    current.abort();
    if (Date.now() >= plan.deadline) {
      setPhase({ error: "预检已过期，请重新选择并确认。" });
      return;
    }
    let operation;
    try {
      operation = prepareRemoval(tag);
    } catch (error) {
      setPhase({
        error:
          "无法安全保存本库筛选，未发送删除请求。" +
          (error instanceof TagFilterRestoreError
            ? error.message
            : "请核对本库筛选和本地存储后重试。"),
      });
      return;
    }
    setPhase("saving");
    let unknown = false;
    // 仅等待一次，超时后保留安全筛选。迟到的命令不能再次同步或重放。
    let timer: number | undefined;
    let late: Promise<null> | undefined;
    try {
      const deadline = new Promise<"unknown">((resolve) => {
        timer = window.setTimeout(() => resolve("unknown"), 30000);
      });
      const submission = commands.tagsDelete({
        ...plan.preview,
        confirmed: true,
      });
      if ((await Promise.race([submission, deadline])) === "unknown") {
        unknown = true;
        late = submission;
      }
    } catch (error) {
      if (!(await waitForThaw())) return;
      // 未收到确定的宿主拒绝时，不把可能已删的编号恢复到筛选里。
      if (isUnknown(error)) unknown = true;
      else {
        try {
          if (!operation.finish("rejected")) return;
          failed(reason(error));
        } catch {
          failed(reason(error) + "。原筛选可能未完全恢复，请核对本库筛选。");
        }
        return;
      }
    } finally {
      window.clearTimeout(timer);
    }
    // 即使行已因 reset 通知或导航卸载，仍须完成本库的筛选和历史同步。
    if (
      !(await waitForThaw()) ||
      documentClosed.aborted ||
      !operation.finish(unknown ? "unknown" : "deleted")
    )
      return;
    if (late) {
      // 确定的迟到回执仅释放本次临时保护，不能再次按编号同步、复原或重放。
      const { release } = operation;
      void late.then(release, (error) => {
        if (!isUnknown(error)) release();
      });
    }
    invalidatePreview();
    window.dispatchEvent(
      new CustomEvent("benzi:tag-changed", { detail: { from: tag, to: null } }),
    );
    setPhase(undefined);
    changed();
    notify(
      unknown
        ? "未能确认删除结果，已解除相关筛选。请求仍可能完成，「" +
            name +
            "」暂不可用于筛选。请重启应用后核对。"
        : "已删除正式标签「" + name + "」",
    );
  }
  return (
    <>
      <button
        className="remove-formal text-danger"
        type="button"
        disabled={disabled}
        onClick={() => void check()}
        title={"删除正式标签 " + name}
        aria-label={"删除正式标签 " + name}
      >
        <Icon name="trash" />
      </button>
      {phase && phase !== "saving" && (
        <Modal
          title="删除正式标签"
          className="confirm-dialog tag-settings-dialog"
          onClose={close}
        >
          <h2>删除正式标签</h2>
          <strong>{name}</strong>
          {phase === "checking" ? (
            <p role="status">正在检查本库引用…</p>
          ) : "error" in phase ? (
            <p role="alert">未删除。{phase.error}</p>
          ) : (
            <>
              <p>
                将永久删除本库这个正式标签，无法撤销。建议先备份资料库。即使关联
                0 部作品，有否决记录或其他引用也不能删除。
              </p>
              <p>
                确认后先解除本库内该标签的包含或排除筛选。若中途退出，可能需要重新设置此条件。
              </p>
            </>
          )}
          <div className="dialog-actions">
            <button
              type="button"

              autoFocus
              onClick={close}
            >
              {typeof phase === "object" && "error" in phase ? "关闭" : "取消"}
            </button>
            {typeof phase === "object" &&
              ("preview" in phase ? (
                <button
                  type="button"
                  className="danger"
                  disabled={disabled}
                  onClick={() => void remove(phase)}
                >
                  确认删除
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    close();
                    changed();
                  }}
                >
                  刷新列表
                </button>
              ))}
          </div>
        </Modal>
      )}
    </>
  );
}
