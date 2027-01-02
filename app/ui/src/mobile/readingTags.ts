import {
  createContext,
  useContext,
  useLayoutEffect,
  useMemo,
  useSyncExternalStore,
} from "react";
import {
  ApiError,
  type Api,
  type Detail,
  type MobileReadingOperation as Operation,
  type MobileReadingSnapshot as Snapshot,
} from "./api";
import { writable } from "./media/leave";
import { useMobile } from "./shared";

export const ReadingTagsServer = createContext<string | undefined>(undefined);
export function useReadingTagsSupported() {
  const { api } = useMobile();
  return useSyncExternalStore(
    (notify) => {
      const off = api.onCapabilitiesChanged(notify);
      api.accessSignal?.addEventListener("abort", notify);
      return () => {
        off();
        api.accessSignal?.removeEventListener("abort", notify);
      };
    },
    () => api.supportsReadingTags() && api.isCurrent(),
  );
}

type Request = { id: string; revision: string; action: Operation };
type Legacy = { kind: "accept" | "ignore" | "remove"; id: number };
type State = {
  snapshot?: Snapshot;
  busy?: boolean;
  loading?: boolean;
  error?: string;
  feedback?: string;
  retryRequest?: Request;
  prompt?: { original: string; tag: number };
};

// Api 对应一次实际选库。只保留尚未完成的写和少量失败的原始意图，不保存证据。
function track(api: Api) {
  const pending = new Map<number, Promise<void>>();
  const failed = new Map<number, Request | null>();
  const listeners = new Set<() => void>();
  function changed() {
    listeners.forEach((fn) => fn());
  }
  function clear() {
    failed.clear();
    pending.clear();
    trackers.delete(api);
    unsubscribe();
    changed();
  }
  const unsubscribe = api.onCapabilitiesChanged(() => {
    if (!api.supportsReadingTags()) clear();
  });
  api.accessSignal?.addEventListener("abort", clear, { once: true });
  return {
    pending,
    failed,
    remember(workId: number, request: Request | null) {
      failed.delete(workId);
      failed.set(workId, request);
      if (failed.size > 16) failed.delete(failed.keys().next().value!);
      changed();
    },
    subscribe(fn: () => void) {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
  };
}
const trackers = new WeakMap<Api, ReturnType<typeof track>>();
function tracker(api: Api) {
  let active = trackers.get(api);
  if (!active) {
    active = track(api);
    trackers.set(api, active);
  }
  return active;
}

export function useReadingFailure(workId: number) {
  const { api } = useMobile();
  const supported = useReadingTagsSupported();
  return useSyncExternalStore(
    (notify) => (supported ? tracker(api).subscribe(notify) : () => {}),
    () => supported && !!trackers.get(api)?.failed.has(workId),
  );
}

const opened = new WeakSet<object>();
const expired = "标签或规则已变化，请重新读取后再选择";
function feedback(action: Operation) {
  if (action.kind === "automatic") return "已按本库授权添加常用标签";
  if (action.kind === "respond")
    return {
      favorite: "已设为本库常用",
      never: "本库不再提示此标签",
      later: "已推迟提示",
    }[action.answer];
  return {
    add: "已添加到本作",
    addAndFavorite: "已添加并设为本库常用",
    ignore: "已在本作忽略",
    block: "已在本库屏蔽，可在桌面 Tag 管理中解除",
  }[action.action];
}
function session(api: Api, workId: number, admin: boolean) {
  let current: State = {};
  let controller: AbortController | undefined;
  const listeners = new Set<() => void>();
  function publish(next: State) {
    current = next;
    listeners.forEach((fn) => fn());
  }
  function live(token: AbortController) {
    return token === controller && api.supportsReadingTags() && api.isCurrent();
  }
  async function write(input: Request | Legacy) {
    const token = controller;
    const snapshot = current.snapshot;
    if (
      !token ||
      !live(token) ||
      !admin ||
      !api.canWrite() ||
      document.hidden ||
      current.busy ||
      current.loading ||
      !snapshot
    )
      return;
    const owner = tracker(api);
    if (owner.pending.has(workId)) return;
    const request = "action" in input ? input : undefined;
    if (request && request.revision !== snapshot.revision) return;
    owner.failed.delete(workId);
    publish({ snapshot, busy: true });
    // 正式区沿用已公开的建议和移除接口；只把本次读取的原对象交给 API。
    const routes = {
      accept: api.acceptTag,
      ignore: api.ignoreTag,
      remove: api.removeTag,
    };
    const task =
      "kind" in input
        ? routes[input.kind](workId, input.id)
        : api
            .submitReadingTags(snapshot, input.id, input.action)
            .then(({ snapshot: next, applied, prompts }) => {
              if (!live(token)) return;
              const tag = prompts[0];
              publish({
                snapshot: next,
                feedback:
                  applied === "replay"
                    ? "操作已处理，未重复写入"
                    : applied === "alreadyAdded"
                      ? "本作已添加，无需重复操作"
                      : feedback(input.action),
                prompt:
                  tag &&
                  applied === "committed" &&
                  input.action.kind === "select"
                    ? { original: input.id, tag }
                    : undefined,
              });
            });
    const finished = task
      .catch((error: unknown) => {
        if (
          trackers.get(api) !== owner ||
          !api.canWrite() ||
          !api.supportsReadingTags()
        )
          return;
        const retryable =
          !(error instanceof ApiError) ||
          error.status >= 500 ||
          [408, 429].includes(error.status);
        const retry = retryable ? request : undefined;
        owner.remember(workId, retry ?? null);
        if (live(token))
          publish({
            snapshot: retryable ? snapshot : undefined,
            retryRequest: retry,
            error: !retryable ? expired : "标签保存未确认，请核对后重试",
          });
      })
      .finally(() => {
        owner.pending.delete(workId);
      });
    owner.pending.set(workId, finished);
    await finished;
    // 既有正式区和旧建议的命令没有快照回执。重新读取，不再自动提交。
    if (!request && live(token) && !current.error) void read(token, false);
  }

  function submit(action: Operation) {
    if (current.error || !current.snapshot || current.busy) return;
    // 手机局域网 HTTP 页面不一定提供 randomUUID。
    const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (n) =>
      n.toString(16).padStart(2, "0"),
    ).join("");
    void write({ id, revision: current.snapshot.revision, action });
  }

  async function read(token: AbortController, auto: boolean) {
    if (!live(token)) return;
    const owner = tracker(api);
    const pending = owner.pending.get(workId);
    publish({ busy: !!pending, loading: true });
    if (pending) {
      await pending;
      if (!live(token)) return;
    }
    try {
      const snapshot = await api.getReadingTags(workId, token.signal);
      if (!live(token)) return;
      const prior = owner.failed.get(workId);
      if (prior !== undefined) {
        const retry =
          admin &&
          prior?.revision === snapshot.revision &&
          snapshot.status !== "disabled"
            ? prior
            : undefined;
        if (!retry) owner.failed.delete(workId);
        publish({
          snapshot,
          retryRequest: retry,
          error: retry ? "上次标签保存未确认，请核对后重试" : expired,
        });
        return;
      }
      publish({ snapshot });
      if (
        auto &&
        !pending &&
        admin &&
        snapshot.canAutomatic &&
        snapshot.status === "ready" &&
        (snapshot.mode === "learning" || snapshot.mode === "curated")
      )
        submit({ kind: "automatic" });
    } catch (error) {
      if (!live(token)) return;
      const lost =
        error instanceof ApiError &&
        [401, 403, 404, 409].includes(error.status);
      if (lost) owner.failed.delete(workId);
      publish({
        snapshot: lost ? undefined : current.snapshot,
        error: lost
          ? "访问权限或作品已变化，请重新读取"
          : "作品标签读取失败，请检查连接",
      });
    }
  }

  return {
    get: () => current,
    subscribe(fn: () => void) {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
    open(entry: object | null) {
      const token = new AbortController();
      controller = token;
      queueMicrotask(() => {
        if (!live(token)) return;
        const auto = !!entry && !opened.has(entry) && !document.hidden;
        if (entry) opened.add(entry);
        void read(token, auto);
      });
      return () => {
        controller = undefined;
        token.abort();
        current = {};
      };
    },
    submit,
    decide(kind: Legacy["kind"], id: number) {
      if (!current.error) void write({ kind, id });
    },
    retry() {
      if (current.retryRequest) void write(current.retryRequest);
    },
    reload() {
      if (current.busy || !controller || !live(controller)) return;
      if (current.retryRequest || tracker(api).failed.get(workId) === null)
        tracker(api).failed.delete(workId);
      controller.abort();
      controller = new AbortController();
      current = {};
      void read(controller, false);
    },
  };
}

export function useReadingTags(
  work: Detail,
  visible: boolean,
  entry?: object | null,
) {
  const { api, identity } = useMobile();
  const admin = writable(api, identity);
  const server = useContext(ReadingTagsServer);
  const supported = useReadingTagsSupported();
  const active = visible && supported && server !== "" && !!identity?.role;
  const { workId } = work;
  const localEntry = useMemo(() => ({ workId }), [workId]);
  const store = useMemo(
    () => session(api, workId, admin),
    [api, workId, admin],
  );
  const state = useSyncExternalStore(store.subscribe, store.get);
  useLayoutEffect(() => {
    if (active) return store.open(entry === undefined ? localEntry : entry);
  }, [active, store, entry, localEntry]);
  const snapshot = active ? state.snapshot : undefined;
  const displayed = useMemo(() => {
    if (!supported) return work;
    return {
      ...work,
      tags: snapshot?.formal ?? work.tags,
      suggestions: snapshot?.suggestions ?? [],
    };
  }, [supported, snapshot, work]);
  return {
    ...store,
    ...state,
    snapshot,
    active,
    supported,
    admin,
    displayed,
    locked: !snapshot || !!state.busy || !!state.loading || !!state.error,
  };
}
export type ReadingTags = ReturnType<typeof useReadingTags>;
