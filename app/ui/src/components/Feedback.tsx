import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { commands, isIpcError, toIpcError, type IpcError } from "../ipc";
import { useFeedback } from "../state/feedback";
import { Icon } from "./Icon";

export function EmptyState({
  title,
  children,
}: {
  title: string;
  children?: ReactNode;
}) {
  return (
    <section className="empty-state">
      <Icon name="folder" />
      <h2>{title}</h2>
      {children}
    </section>
  );
}

export function errorMessage(error: IpcError) {
  return error.code === "not_implemented" ? "此功能尚未实现" : error.message;
}

const standardErrorNames = new Set([
  "AggregateError",
  "Error",
  "EvalError",
  "RangeError",
  "ReferenceError",
  "SyntaxError",
  "TypeError",
  "URIError",
]);

function logErrorName(failure: unknown) {
  // Error.name 可由调用方改写，日志只保留标准异常名称。
  const name = failure instanceof Error ? failure.name : "Error";
  return standardErrorNames.has(name) ? name : "Error";
}

export function reportFailure(
  failure: unknown,
  addNotice: (message: string, error: IpcError) => void,
) {
  const error = toIpcError(failure);
  addNotice(errorMessage(error), error);
  const message = isIpcError(failure)
    ? `ui 错误 code=${failure.code} retryable=${failure.retryable}`
    : `ui 异常 ${logErrorName(failure)}`;
  void commands.appLog({ level: "warn", message }).catch(() => {});
}

export interface Notice {
  id: number;
  message: string;
  source?: object;
  error?: IpcError;
}

/** 普通提示自动消失的时间；错误提示要用户自己关。 */
export const NOTICE_DURATION = 3000;

export function Toasts({
  notices,
  dismiss,
}: {
  notices: Notice[];
  dismiss: (id: number) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const visible = notices.length > 0;
  useLayoutEffect(() => {
    const node = host.current;
    // 毛玻璃 dialog 会让 fixed 跟着其内容滚动。仍挂在最上层 dialog 内，
    // 仅在有通知时进入浏览器顶层，避免长抽屉把提示卷出视口。
    // 首条回执和关闭弹窗可能在同次提交发生，Portal 尚指向已移除的宿主。
    // 通知保留在 AppFrame，Modal 注销后会交给下一层或普通页面。
    if (
      !visible ||
      !node?.isConnected ||
      !node.closest("dialog[open]") ||
      !node.showPopover
    )
      return;
    node.popover = "manual";
    node.showPopover();
    return () => node.removeAttribute("popover");
  }, [visible]);
  return (
    <div className="toasts" aria-label="通知" ref={host}>
      {notices.map((notice) => (
        <Toast key={notice.id} notice={notice} dismiss={dismiss} />
      ))}
    </div>
  );
}

function Toast({
  notice: { id, message, error },
  dismiss,
}: {
  notice: Notice;
  dismiss: (id: number) => void;
}) {
  const [hovered, setHovered] = useState(false);
  useEffect(() => {
    // 鼠标停在提示上时暂停计时，移开后重新计时。
    if (error || hovered) return;
    const timer = window.setTimeout(() => dismiss(id), NOTICE_DURATION);
    return () => window.clearTimeout(timer);
  }, [dismiss, error, hovered, id]);
  return (
    <article
      className="toast"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
    >
      <div role={error ? "alert" : "status"}>
        <span>{message}</span>
      </div>
      <button
        type="button"
        className="icon-action"
        title="关闭通知"
        aria-label="关闭通知"
        onClick={() => dismiss(id)}
      >
        <Icon name="close" width={16} height={16} />
      </button>
      {error && (error.detail || error.message !== message) && (
        <details>
          <summary>详情</summary>
          {error.message !== message && <div>{error.message}</div>}
          {error.detail && <pre>{error.detail}</pre>}
        </details>
      )}
    </article>
  );
}

export function Modal({
  title,
  children,
  onClose,
  className,
  closeOnBackdrop = true,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
  className?: string;
  closeOnBackdrop?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const toastHost = useRef<HTMLDivElement>(null);
  const { mountToasts } = useFeedback();
  useEffect(() => {
    const dialog = ref.current;
    const previous = document.activeElement;
    dialog?.showModal();
    const unmountToasts = toastHost.current && mountToasts(toastHost.current);
    return () => {
      unmountToasts?.();
      dialog?.close();
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus({ preventScroll: true });
    };
  }, [mountToasts]);
  return (
    <dialog
      ref={ref}
      aria-label={title}
      className={className}
      onCancel={(event) => {
        if (event.target !== event.currentTarget) return;
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        if (closeOnBackdrop && event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className="modal-content"
        style={
          className?.split(" ").includes("tag-settings-dialog")
            ? { padding: 20, overflowWrap: "anywhere" }
            : undefined
        }
      >
        {children}
      </div>
      <div ref={toastHost} />
    </dialog>
  );
}

export function ConfirmDialog({
  title,
  message,
  action,
  cancelAction = "取消",
  actionClass = "danger",
  busy = false,
  onCancel,
  onConfirm,
}: {
  title: string;
  message: ReactNode;
  action: string;
  cancelAction?: string;
  actionClass?: "danger" | "primary";
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <Modal
      title={title}
      onClose={() => {
        if (!busy) onCancel();
      }}
      className="confirm-dialog"
    >
      <h2>{title}</h2>
      <div className="dialog-message">{message}</div>
      <div className="dialog-actions">
        <button type="button" autoFocus disabled={busy} onClick={onCancel}>
          {cancelAction}
        </button>
        <button
          type="button"
          className={actionClass}
          disabled={busy}
          onClick={onConfirm}
        >
          {action}
        </button>
      </div>
    </Modal>
  );
}
