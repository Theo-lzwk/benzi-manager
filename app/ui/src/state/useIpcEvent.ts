import { useEffect, useEffectEvent } from "react";
import { EVENT_SCOPES, onEvent, type EventPayloads } from "../ipc";
import { whenActive } from "../ipc/desktop";
import { useFeedback } from "./feedback";

export function useIpcEvent<K extends keyof EventPayloads>(
  name: K,
  handler: (payload: EventPayloads[K]) => void,
  enabled = true,
  onSubscribed?: (isActive: () => boolean) => void,
) {
  const { report } = useFeedback();
  const receive = useEffectEvent(handler);
  const subscribed = useEffectEvent((isActive: () => boolean) =>
    onSubscribed?.(isActive),
  );
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    void onEvent(name, (payload) => {
      if (active) receive(payload);
    }).then(
      (stop) => {
        const release = async () => {
          try {
            await stop();
          } catch (error) {
            report(error);
          }
        };
        if (active) {
          unsubscribe = release;
          if (EVENT_SCOPES[name] === "library")
            whenActive(() => {
              if (active) subscribed(() => active);
            });
          else subscribed(() => active);
        } else void release();
      },
      (error: unknown) => {
        if (active) report(error);
      },
    );
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, [name, report, enabled]);
}
