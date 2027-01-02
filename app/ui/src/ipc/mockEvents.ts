import { invoke } from "@tauri-apps/api/core";
import { EVENT_SCOPES, type EventPayloads } from "./bindings";
import { boundLibrary } from "./desktop";
export function emitMockEvent<K extends keyof EventPayloads>(
  event: K,
  payload: EventPayloads[K],
): Promise<null> {
  return invoke("plugin:event|emit", {
    event,
    payload:
      EVENT_SCOPES[event] === "library"
        ? { context: boundLibrary(), payload }
        : payload,
  });
}
