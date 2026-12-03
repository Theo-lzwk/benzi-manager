import type { EventPayloads } from "./bindings";
import { call } from "./runtime";
export function emitMockEvent<K extends keyof EventPayloads>(
  event: K,
  payload: EventPayloads[K],
): Promise<null> {
  return call("plugin:event|emit", { event, payload });
}
