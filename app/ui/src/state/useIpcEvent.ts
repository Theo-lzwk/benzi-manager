import { useEffect, useEffectEvent } from "react";
import { onEvent, type EventPayloads } from "../ipc";
import { useFeedback } from "./feedback";

export function useIpcEvent<K extends keyof EventPayloads>(
  name: K,
  handler: (payload: EventPayloads[K]) => void,
) {
  const { report } = useFeedback();
  const receive = useEffectEvent(handler);
  const reportError = useEffectEvent(report);
  useEffect(() => {
    let active = true;
    let unsubscribe: (() => void) | undefined;
    void onEvent(name, (payload) => {
      if (active) receive(payload);
    }).then(
      (stop) => {
        if (active) unsubscribe = stop;
        else stop();
      },
      (error: unknown) => {
        if (active) reportError(error);
      },
    );
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, [name]);
}
