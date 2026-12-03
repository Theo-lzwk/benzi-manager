import { createContext, useContext } from "react";
export const FeedbackContext = createContext<{
  report: (error: unknown) => void;
  notify: (message: string) => void;
  mountToasts: (host: HTMLElement) => () => void;
}>({
  report: () => undefined,
  notify: () => undefined,
  mountToasts: () => () => undefined,
});
export function useFeedback() {
  return useContext(FeedbackContext);
}
