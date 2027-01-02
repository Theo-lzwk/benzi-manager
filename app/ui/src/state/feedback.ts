import { createContext, useContext } from "react";
export const FeedbackContext = createContext<{
  report: (error: unknown) => void;
  reportFrom?: (error: unknown, source: object) => void;
  notify: (message: string, source?: object) => void;
  dismissNotice?: (source: object) => void;
  activeModal?: () => HTMLDialogElement | null | undefined;
  mountToasts: (host: HTMLElement) => () => void;
}>({
  report: () => undefined,
  notify: () => undefined,
  mountToasts: () => () => undefined,
});
export function useFeedback() {
  return useContext(FeedbackContext);
}

export function createModalStack(
  setHost: (host: HTMLElement | undefined) => void,
) {
  // Modal 在 showModal 后依次登记通知挂载点。侧键同步读取同一顺序，
  // 不必等通知重新渲染，也不依赖窗口在页面中的位置或当前焦点。
  const hosts: HTMLElement[] = [];
  return {
    mountToasts: (node: HTMLElement) => {
      hosts.push(node);
      setHost(node);
      return () => {
        const index = hosts.indexOf(node);
        if (index >= 0) hosts.splice(index, 1);
        setHost(hosts.at(-1));
      };
    },
    activeModal: () => hosts.at(-1)?.closest<HTMLDialogElement>("dialog[open]"),
  };
}
