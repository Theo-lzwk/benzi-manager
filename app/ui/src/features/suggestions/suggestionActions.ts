import { useRef, useState } from "react";
import { commands } from "../../ipc";
import { useFeedback } from "../../state/feedback";

export const highConfidence = 0.8;

export function useSuggestionAction() {
  const { notify, report } = useFeedback();
  const [busy, setBusy] = useState(false);
  const running = useRef(false);

  async function run(
    command: () => Promise<number>,
    expected: number,
    changed: (complete: boolean, count: number) => void,
  ) {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    try {
      const count = await command();
      const complete = count >= expected;
      if (!complete) notify("部分建议已更新，列表已刷新");
      changed(complete, count);
    } catch (error) {
      report(error);
    } finally {
      running.current = false;
      setBusy(false);
    }
  }

  return { busy, run };
}

export function decideSuggestions(ids: number[], accept: boolean) {
  return accept
    ? commands.suggestionsAccept({ ids })
    : commands.suggestionsReject({ ids });
}
