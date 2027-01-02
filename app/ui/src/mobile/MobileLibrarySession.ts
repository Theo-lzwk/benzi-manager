import {
  createApi,
  type Api,
  type Session,
  type LibraryOption,
  type LibrarySelection,
} from "./api";
import { Navigation, scope, pruneNavigation, type Page } from "./navigation";
import {
  takeDraft,
  restoreDraft,
  confirmLeave,
  hasUnsaved,
  type Draft,
} from "./media/leave";

export type BoundLibrary = {
  api: Api;
  nav: Navigation;
  server: Session;
  selection?: LibrarySelection;
  current?: LibraryOption;
};

// 选择代次只绑定请求，不混入可恢复的书架现场。相同会话 A → B → A 仍需新 API 和导航对象。
function bindingKey(
  server: Session,
  selection?: LibrarySelection,
  current?: LibraryOption,
) {
  return JSON.stringify([
    server.serverId,
    server.sessionId,
    server.role,
    server.userId,
    selection?.selectionEpoch,
    selection?.libraryUid,
    current?.role,
    current?.dataGeneration,
    current?.unavailable,
  ]);
}

export class MobileLibrarySession {
  private bound?: BoundLibrary;
  // 只在旧 API 失效到新授权核实之间保留，不交给 UI 或持久存储。
  private pending?: {
    principal: string;
    key: string;
    pages: Page[];
    draft: Draft;
  };
  private attempt = 0;
  private checking = false;
  private selecting = false;
  readonly auth: ReturnType<typeof createApi>;
  constructor(
    private change: (next?: BoundLibrary) => void,
    private unauthorized: () => void,
    reachable: (v: boolean) => void,
    private problem: (message: string) => void,
    private verified: () => void,
  ) {
    this.auth = createApi(
      () => {
        this.clear();
        this.unauthorized();
      },
      reachable,
      (blocked) => {
        if (blocked) this.drop();
        void this.verify(blocked);
      },
    );
  }

  private collect() {
    // 选库页没有编辑器，连续核验或断网时不能用它的空导航覆盖封存值。
    if (!this.bound?.current || this.bound.current.unavailable) return;
    const { api, server, current, nav } = this.bound;
    const draft = takeDraft(api);
    const key = scope(server, current);
    const page = nav.stack().at(-1);
    this.pending =
      draft &&
      key &&
      server.role === "admin" &&
      current.role === "admin" &&
      (page?.detail || page?.reader)
        ? { principal: bindingKey(server), key, pages: nav.snapshot(), draft }
        : undefined;
  }

  private drop() {
    this.collect();
    this.auth.invalidate();
    // 旧阅读页只随内存快照恢复，避免放弃或切库后从本地导航重开并重写进度。
    this.bound?.nav.detach(!!this.pending);
    this.bound = undefined;
    this.change();
  }

  hasPendingChanges() {
    return hasUnsaved(this.pending?.draft);
  }

  confirmExit(api: Api, done: (ok: boolean) => void) {
    const matches = () => (this.bound?.api ?? this.auth) === api;
    if (!matches()) return done(false);
    if (
      this.bound &&
      (!this.bound.selection ||
        (this.bound.current && !this.bound.current.unavailable))
    )
      return confirmLeave(api, done);
    if (!this.hasPendingChanges()) return done(true);
    const pending = this.pending;
    confirmLeave(
      api,
      (ok) => {
        if (!ok || !matches() || this.pending !== pending) return done(false);
        this.pending = undefined;
        done(true);
      },
      "discardOnly",
    );
  }

  clear() {
    ++this.attempt;
    this.checking = false;
    this.selecting = false;
    this.drop();
    this.pending = undefined;
    pruneNavigation();
    this.verified();
  }

  private publish(server: Session, selection?: LibrarySelection) {
    const previous = this.bound;
    if (server.role === "reader" && selection) {
      selection = {
        ...selection,
        libraries: selection.libraries.map((item) => ({
          ...item,
          role: "reader",
        })),
      };
    }
    const uid = selection?.libraryUid;
    const current = selection?.libraries.find(
      (item) => item.libraryUid === uid,
    );
    const same =
      previous &&
      (previous.api.isCurrent() ||
        (selection && (!current || current.unavailable))) &&
      bindingKey(previous.server, previous.selection, previous.current) ===
        bindingKey(server, selection, current);

    if (same) {
      if (
        JSON.stringify(previous.selection) !== JSON.stringify(selection) ||
        previous.server.serverName !== server.serverName
      ) {
        this.bound = { ...previous, current, selection, server };
        this.change(this.bound);
      }
    } else {
      // 不给旧路由复用新库的引用。未选中、无法打开时也绝不挂载书架。
      this.collect();
      const key = scope(server, current);
      if (!current || this.pending?.key !== key) this.pending = undefined;
      const api = this.auth.bind(server, selection);
      previous?.nav.detach(
        !!this.pending ||
          (!!previous.current &&
            previous.current.libraryUid !== current?.libraryUid),
      );
      const nav = new Navigation();
      if (!selection || (current && !current.unavailable)) {
        const pending = api.canWrite() ? this.pending : undefined;
        nav.start(key, pending?.pages);
        if (pending) restoreDraft(api, pending.draft);
        this.pending = undefined;
      }
      this.bound = {
        api,
        nav,
        server,
        selection,
        current,
      };
      this.change(this.bound);
    }
    pruneNavigation(
      selection
        ? selection.libraries.map((item) => scope(server, item))
        : [scope(server)],
    );
    this.verified();
  }

  private async load(server: Session, request: number) {
    if (request !== this.attempt) return;
    const old = this.bound?.server;
    if (
      old &&
      (bindingKey(old) !== bindingKey(server) ||
        (this.bound?.current &&
          !this.bound.current.unavailable &&
          !this.bound.api.isCurrent()))
    )
      this.drop();
    if (this.pending && this.pending.principal !== bindingKey(server))
      this.pending = undefined;
    const selection = server.capabilities?.includes("multiLibrary")
      ? await this.auth.libraries()
      : undefined;
    if (request === this.attempt)
      this.publish(
        {
          serverId: server.serverId,
          serverName: server.serverName,
          role: server.role,
          userId: server.userId,
          sessionId: server.sessionId,
          capabilities: server.capabilities,
          expiresAt: server.expiresAt,
          deviceName: server.deviceName,
        },
        selection,
      );
  }

  async authenticate(server: Session) {
    const request = ++this.attempt;
    this.checking = false;
    try {
      await this.load(server, request);
    } catch {
      if (request === this.attempt) {
        this.drop();
        this.problem("未能获取资料库，请检查连接后重试。");
      }
    }
  }

  async verify(force = false) {
    if (this.selecting || (!force && this.checking)) return;
    const request = ++this.attempt;
    this.checking = true;
    try {
      await this.load(await this.auth.me(), request);
    } catch {
      if (
        request === this.attempt &&
        (force || !this.bound || !this.bound.api.isCurrent())
      ) {
        this.drop();
        this.problem("未能确认资料库访问权限，请重试。");
      }
    } finally {
      if (request === this.attempt) this.checking = false;
    }
  }

  async choose(item: LibraryOption, expected: BoundLibrary) {
    if (
      this.selecting ||
      this.bound?.api !== expected.api ||
      !expected.selection
    )
      return;
    const request = ++this.attempt;
    this.checking = false;
    this.selecting = true;
    try {
      const result = await this.auth.selectLibrary(
        item,
        expected.selection.selectionEpoch,
      );
      if (request === this.attempt) this.publish(expected.server, result);
    } catch {
      if (request !== this.attempt) return;
      // POST 可能已生效但响应丢失，按服务端选择重新确认。
      this.selecting = false;
      this.drop();
      await this.verify(true);
      if (this.bound?.current?.libraryUid !== item.libraryUid)
        this.problem("未能切换资料库，请确认连接与访问权限后重试。");
    } finally {
      if (request === this.attempt) this.selecting = false;
    }
  }
}
