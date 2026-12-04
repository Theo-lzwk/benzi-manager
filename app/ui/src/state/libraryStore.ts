import {
  commands,
  type EditionId,
  type LibraryChanged,
  type ThumbReady,
  type WorkCard,
  type WorkId,
} from "../ipc";

const CARD_BATCH_SIZE = 200;
const CARD_CACHE_SIZE = 5_000;

export class LibraryStore {
  private cards = new Map<WorkId, WorkCard | null>();
  private inflight = new Map<WorkId, symbol>();
  private listeners = new Set<() => void>();
  private coverListeners = new Map<EditionId, Set<(rev: string) => void>>();
  private readyRevisions = new WeakMap<WorkCard, string>();
  private version = 0;
  private viewport: EditionId[] | undefined;
  private sendingViewport = false;
  private pendingQuery?: () => Promise<void>;
  private querying = false;

  constructor(private report: (error: unknown) => void) {}

  scheduleQuery = (run: () => Promise<void>) => {
    this.pendingQuery = run;
    if (!this.querying) void this.flushQueries();
  };

  private async flushQueries() {
    this.querying = true;
    try {
      while (this.pendingQuery) {
        const run = this.pendingQuery;
        this.pendingQuery = undefined;
        await run();
      }
    } finally {
      this.querying = false;
    }
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getVersion = () => this.version;

  getCard(id: WorkId) {
    return this.cards.get(id);
  }

  ensure(ids: readonly WorkId[]) {
    const missing = new Set<WorkId>();
    for (const id of ids) {
      const entry = this.cards.get(id);
      if (entry !== undefined) {
        this.cards.delete(id);
        this.cards.set(id, entry);
      } else if (!this.inflight.has(id)) {
        missing.add(id);
      }
    }
    const pending = [...missing];
    for (let start = 0; start < pending.length; start += CARD_BATCH_SIZE) {
      const batch = pending.slice(start, start + CARD_BATCH_SIZE);
      const request = Symbol();
      for (const id of batch) this.inflight.set(id, request);
      void this.fetch(batch, request);
    }
  }

  private async fetch(ids: WorkId[], request: symbol) {
    try {
      const cards = await commands.libraryCards({ ids });
      const found = new Map(cards.map((card) => [card.id, card]));
      let changed = false;
      for (const id of ids) {
        if (this.inflight.get(id) !== request) continue;
        this.cards.set(id, found.get(id) ?? null);
        changed = true;
      }
      // Map 的迭代顺序即 LRU 顺序。
      let toEvict = this.cards.size - CARD_CACHE_SIZE;
      for (const oldest of this.cards.keys()) {
        if (toEvict <= 0) break;
        this.cards.delete(oldest);
        toEvict -= 1;
      }
      if (changed) this.publish();
    } catch (error) {
      if (ids.some((id) => this.inflight.get(id) === request))
        this.report(error);
    } finally {
      for (const id of ids) {
        if (this.inflight.get(id) === request) this.inflight.delete(id);
      }
    }
  }

  private publish() {
    this.version += 1;
    for (const listener of this.listeners) listener();
  }

  invalidate(change: LibraryChanged) {
    if (change.reset) {
      this.cards.clear();
      this.inflight.clear();
    } else {
      for (const id of [
        ...change.added,
        ...change.updated,
        ...change.removed,
      ]) {
        this.cards.delete(id);
        this.inflight.delete(id);
      }
    }
    // 查询更新结果后再补卡片，避免重新获取已经被删除的作品。
  }

  watchCover(id: EditionId, listener: (rev: string) => void) {
    const listeners = this.coverListeners.get(id) ?? new Set();
    listeners.add(listener);
    this.coverListeners.set(id, listeners);
    return () => {
      listeners.delete(listener);
      if (listeners.size === 0) this.coverListeners.delete(id);
    };
  }

  coverRevision(card: WorkCard) {
    const cached = this.cards.get(card.id);
    return cached?.primaryEditionId === card.primaryEditionId &&
      cached.coverRev === card.coverRev
      ? (this.readyRevisions.get(cached) ?? card.coverRev)
      : card.coverRev;
  }

  ready(event: ThumbReady) {
    const revisions = new Map(
      event.items.map(({ editionId, rev }) => [editionId, rev]),
    );
    // 格子可能已卸载。修订号与同一份缓存卡片一起失效。
    for (const card of this.cards.values()) {
      if (!card) continue;
      const rev = revisions.get(card.primaryEditionId);
      if (rev !== undefined) this.readyRevisions.set(card, rev);
    }
    for (const item of event.items) {
      for (const listener of this.coverListeners.get(item.editionId) ?? []) {
        listener(item.rev);
      }
    }
  }

  setViewport(ids: EditionId[]) {
    this.viewport = ids;
    if (!this.sendingViewport) void this.flushViewport();
  }

  private async flushViewport() {
    this.sendingViewport = true;
    while (this.viewport) {
      const editionIds = this.viewport;
      this.viewport = undefined;
      try {
        await commands.coversSetViewport({ editionIds });
      } catch (error) {
        this.report(error);
      }
    }
    this.sendingViewport = false;
  }
}
