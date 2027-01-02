import type {
  ReadingOperation,
  ReadingOutcome,
  ReadingSnapshot,
} from "../ipc/bindings";

export type Quality = "original" | "high" | "medium" | "data_saver";
export type LibraryRefreshState =
  "queued" | "running" | "done" | "partial_failure" | "failed";
export type LibraryRefreshStatus = {
  state: LibraryRefreshState;
  jobIds: number[];
  deduped: boolean;
  rootsTotal: number;
  rootsOnline: number;
  rootsOffline: number;
  completedJobs: number;
  totalJobs: number;
  failedJobs: number;
  addedWorks?: number;
};
type Server = { serverId: string; serverName: string };
type Info = Server & {
  appVersion: string;
  apiVersion: 1;
  capabilities: string[];
};
export type Identity = { role?: "admin" | "reader"; userId?: number };
export type Session = Server &
  Identity & {
    sessionId?: string | number;
    capabilities?: string[];
    deviceName: string;
    expiresAt: number;
  };
export type LibraryOption = {
  libraryUid: string;
  dataGeneration: string;
  name: string;
  icon: string;
  workCount: string;
  unavailable: boolean;
  role: "admin" | "reader";
};
export type LibrarySelection = {
  libraries: LibraryOption[];
  libraryUid: string | null;
  selectionEpoch: string;
};
type Tag = { id: number; namespace: string; name: string; source?: string };
export type MobileReadingSnapshot = Omit<
  ReadingSnapshot,
  "mode" | "suggestions"
> & {
  libraryUid: string;
  dataGeneration: string;
  selectionEpoch: string;
  mode: ReadingSnapshot["mode"] | null;
  suggestions: Tag[];
};
export type MobileReadingOutcome = Omit<ReadingOutcome, "snapshot"> & {
  snapshot: MobileReadingSnapshot;
};
export type MobileReadingOperation =
  | Exclude<ReadingOperation, { kind: "select" }>
  | (Extract<ReadingOperation, { kind: "select" }> & {
      action: "add" | "addAndFavorite" | "ignore" | "block";
    });
type Progress = { page: number; pageCount: number; updatedAt: number };
type Book = {
  workId: number;
  title: string;
  kind: string;
  tags: Tag[];
  rating: number | null;
};
export type Cover = { editionId: number; coverRev: string | null };
export type Series = {
  previewCovers?: Cover[];
  seriesId: number;
  name: string;
  workCount: number;
  coverEditionId?: number | null;
  coverRev?: string | null;
};
type Version = {
  adPages?: number[];
  coverRev: string | null;
  available: boolean;
  format: string;
  pageCount: number;
  progress: Progress | null;
  mediaProgress: ({ kind: string } & Record<string, unknown>) | null;
};
export type Card = Book & Version & { editionId: number; addedAt: number };
export type Detail = Book & {
  suggestions?: Tag[];
  addedAt?: number;
  lastReadAt?: number | null;
  notes: string | null;
  notesUpdatedAt: number | null;
  ratingSource: string | null;
  acquiredAt: number | null;
  series: { id: number; name: string; ordinal: number | null }[];
  editions: (Version & {
    id: number;
    name: string;
    sizeBytes: number;
    unavailableReason: string | null;
  })[];
};
type Item = {
  workId: number;
  editionId: number;
  title: string;
  coverRev: string | null;
  available: boolean;
};
type Favorite = { id: number; pageIndex: number; pageName: string };
export type Comic = {
  editionId: number;
  workId: number;
  kind: "comic";
  title: string;
  pageCount: number;
  rev: string;
  currentPage: number;
  progressUpdatedAt: number | null;
  adPages: number[];
  favoritePages: Favorite[];
};
export type Cursor = { endedAt: number; id: number };
export type Segment = { text: string; gloss: string | null };
export type Filters = {
  q?: string;
  sort?: string;
  desc?: boolean;
  randomSeed?: number;
  includeTags?: number[];
  excludeTags?: number[];
  ratingMin?: number;
  ratingMax?: number;
  unrated?: boolean;
  seriesId?: number;
  collectionId?: number;
  kind?: string;
  status?: "ok" | "all" | "missing";
  expandAliases?: boolean;
  offset?: number;
  limit?: number;
};
type List<T> = { items: T[] };
export type Bookmark = Omit<Item, "editionId"> &
  Favorite & { editionId: number | null; createdAt: number };
export type FavoriteGroup = {
  workId: number;
  count: number;
  items: Bookmark[];
};
type FavoritesPage =
  | (Page<Bookmark> & { groupedByWork?: false })
  | {
      groupedByWork: true;
      workCount: number;
      favoriteCount: number;
      groups: FavoriteGroup[];
    };
type Page<T> = List<T> & { total: number };
function query(params: Record<string, unknown>) {
  const q = new URLSearchParams();
  for (const [key, value] of Object.entries(params))
    if (value != null && String(value) !== "") q.set(key, String(value));
  return q.size ? "?" + q : "";
}
export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
    public retryAfterSec: number,
  ) {
    super(message);
  }
}
const root = "/api/v1";
const edition = (id: number) => "/comic/editions/" + id;
function stale() {
  return new ApiError(409, "stale_context", "资料库选择已变化，请重试", 0);
}

function invalidReading() {
  return new ApiError(400, "invalid_argument", "阅读标签操作无效", 0);
}

function operationKey(value: string) {
  return typeof value === "string" && /^[A-Za-z0-9_.-]{1,128}$/.test(value);
}

function readingAction(input: MobileReadingOperation): MobileReadingOperation {
  switch (input?.kind) {
    case "automatic":
      if (Object.keys(input).length === 1) return { kind: "automatic" };
      break;
    case "select": {
      const { action, ids } = input;
      if (
        Object.keys(input).length === 3 &&
        ["add", "addAndFavorite", "ignore", "block"].includes(action) &&
        Array.isArray(ids) &&
        ids.length &&
        new Set(ids).size === ids.length &&
        ids.every((id) => typeof id === "string" && id)
      )
        return { kind: "select", action, ids: [...ids] };
      break;
    }
    case "respond": {
      const { original, tag, answer } = input;
      if (
        Object.keys(input).length === 4 &&
        operationKey(original) &&
        Number.isSafeInteger(tag) &&
        tag > 0 &&
        ["favorite", "later", "never"].includes(answer)
      )
        return { kind: "respond", original, tag, answer };
    }
  }
  throw invalidReading();
}

function sessionKey(server: Session) {
  return JSON.stringify([
    server.serverId,
    server.sessionId,
    server.role,
    server.userId,
    server.capabilities?.includes("multiLibrary") === true,
    server.capabilities?.includes("readingTags") === true,
  ]);
}

function validateSelection(value: LibrarySelection) {
  const decimal = (s: unknown) => typeof s === "string" && /^\d+$/.test(s);
  const seen = new Set<string>();
  if (!decimal(value?.selectionEpoch) || !Array.isArray(value.libraries))
    throw stale();
  for (const item of value.libraries) {
    if (
      !item ||
      typeof item.libraryUid !== "string" ||
      !item.libraryUid ||
      seen.has(item.libraryUid) ||
      !decimal(item.dataGeneration) ||
      !decimal(item.workCount) ||
      typeof item.name !== "string" ||
      typeof item.icon !== "string" ||
      typeof item.unavailable !== "boolean" ||
      (item.role !== "admin" && item.role !== "reader")
    )
      throw stale();
    seen.add(item.libraryUid);
  }
  if (value.libraryUid !== null && !seen.has(value.libraryUid)) throw stale();
  return value;
}

function selectionKey(selection: LibrarySelection, reader: boolean) {
  const { libraries, libraryUid, selectionEpoch } = selection;
  // 名称、图标与数量更新不改变权限。同一登录已续订的授权不能重新绑定旧快照。
  return JSON.stringify([
    libraryUid,
    selectionEpoch,
    libraries.map((item) => [
      item.libraryUid,
      item.dataGeneration,
      item.unavailable,
      reader ? "reader" : item.role,
    ]),
  ]);
}

type Binding = {
  signal: AbortSignal;
  writable: boolean;
  capabilities?: string[];
  mediaScope: string;
  context?: {
    libraryUid: string;
    dataGeneration: string;
    selectionEpoch: string;
  };
};

// 根客户端只交给登录和导航层。每次绑定单独创建请求队列，旧闭包永远不读新身份。
export function createApi(
  onUnauthorized: () => void = () => {},
  onReachability?: (reachable: boolean) => void,
  onStale?: (blocked: boolean) => void,
) {
  let current: AbortController | undefined;
  let session: string | undefined;
  let authorized: string | undefined;
  let reader = false;
  let negotiated: string | undefined;
  let selected: string | undefined;
  function remember(value?: LibrarySelection) {
    authorized = value && selectionKey(value, reader);
    const active = value?.libraries.find(
      (item) => item.libraryUid === value.libraryUid,
    );
    const key =
      value &&
      JSON.stringify([
        value.libraryUid,
        value.selectionEpoch,
        active?.dataGeneration,
        active?.role,
        active?.unavailable,
      ]);
    if (key !== selected) invalidate();
    selected = key;
  }
  function invalidate() {
    current?.abort();
    current = undefined;
  }
  function reset() {
    invalidate();
    session = undefined;
    remember();
    onUnauthorized();
  }
  function authenticated(server?: Session) {
    const identity =
      server && JSON.stringify([server.serverId, server.sessionId]);
    if (server?.capabilities?.includes("multiLibrary")) {
      if (
        !server.serverId ||
        !server.sessionId ||
        (server.role !== "admin" && server.role !== "reader")
      ) {
        remember();
        invalidate();
        throw stale();
      }
      negotiated = identity;
    } else if (server && negotiated === identity) {
      // 同一会话协商过多库后，不因能力位丢失退回单库。
      remember();
      invalidate();
      throw stale();
    } else {
      negotiated = undefined;
    }
    const key = server && sessionKey(server);
    if (!key || key !== session) {
      invalidate();
      remember();
    }
    reader = server?.role === "reader";
    session = key;
  }
  function recheck(blocked: boolean) {
    if (blocked) {
      invalidate();
      remember();
    }
    onStale?.(blocked);
  }
  const lifecycle = {
    onUnauthorized: reset,
    onReachability,
    authenticated,
    invalidate,
    recheck,
    remember,
  };
  const auth = createClient(lifecycle);
  function bind(server: Session, selection?: LibrarySelection) {
    const multi = server.capabilities?.includes("multiLibrary") === true;
    if (
      sessionKey(server) !== session ||
      multi !== !!selection ||
      (multi && (!server.serverId || !server.sessionId))
    )
      throw stale();
    if (
      selection &&
      selectionKey(validateSelection(selection), reader) !== authorized
    )
      throw stale();
    const active = selection?.libraries.find(
      (item) => item.libraryUid === selection.libraryUid,
    );
    invalidate();
    current = new AbortController();
    if (multi && (!active || active.unavailable)) current.abort();
    const binding: Binding = {
      signal: current.signal,
      capabilities: server.capabilities?.slice(),
      writable: multi
        ? server.role === "admin" && active?.role === "admin"
        : server.role === undefined || server.role === "admin",
      // 图片由浏览器自行携带同源 Cookie，独立缓存键避免复用另一登录的已解码对象。
      mediaScope: Math.random().toString(36).slice(2),
      context:
        active && selection
          ? {
              libraryUid: active.libraryUid,
              dataGeneration: active.dataGeneration,
              selectionEpoch: selection.selectionEpoch,
            }
          : undefined,
    };
    return createClient(lifecycle, binding);
  }
  return { ...auth, bind, invalidate };
}

function createClient(
  {
    onUnauthorized,
    onReachability,
    authenticated,
    invalidate,
    recheck,
    remember,
  }: {
    onUnauthorized: () => void;
    onReachability: ((reachable: boolean) => void) | undefined;
    authenticated: (server?: Session) => void;
    invalidate: () => void;
    recheck: (blocked: boolean) => void;
    remember: (value?: LibrarySelection) => void;
  },
  binding?: Binding,
) {
  let multi = !!binding?.context;
  let writable = binding?.writable ?? true;
  const isCurrent = () => !binding?.signal.aborted;
  const canWrite = () => isCurrent() && writable;
  function media(
    path: string,
    params: { v: string | null; w?: number; quality?: Quality },
  ) {
    if (!isCurrent() || (multi && (!params.v || !binding?.context))) return "";
    return (
      root +
      path +
      query({ ...params, ...binding?.context, scope: binding?.mediaScope })
    );
  }
  let sessionRevision = 0;
  let integerRatings: boolean | undefined;
  let tagRemoval = false;
  let readingTags = false;
  let libraryRefresh: boolean | undefined;
  const capabilityListeners = new Set<() => void>();
  function setCapabilities(caps: string[] | undefined) {
    const next = caps?.includes("libraryRefresh");
    const removal = caps?.includes("tagRemoval") === true;
    const reading =
      !!binding?.context &&
      binding.capabilities?.includes("readingTags") === true &&
      caps?.includes("readingTags") === true;
    if (
      libraryRefresh === next &&
      tagRemoval === removal &&
      readingTags === reading
    )
      return;
    readingTags = reading;
    tagRemoval = removal;
    libraryRefresh = next;
    capabilityListeners.forEach((listener) => listener());
  }
  if (binding) {
    setCapabilities(binding.capabilities);
    integerRatings = binding.capabilities?.includes("integerRatings") === true;
  }
  function incompatible() {
    return new ApiError(
      400,
      "rating_version",
      "评分协议不兼容，请升级桌面端并重新连接",
      0,
    );
  }
  async function ratingRequest<T>(
    path: string,
    method = "GET",
    data?: unknown,
    signal?: AbortSignal,
  ): Promise<T> {
    signal?.throwIfAborted();
    const revision = sessionRevision;
    if (integerRatings === undefined) {
      const info = await request<Info>("/health", "GET", undefined, signal);
      if (revision !== sessionRevision)
        throw new ApiError(401, "unauthorized", "会话已变更", 0);
      integerRatings = info?.capabilities?.includes("integerRatings") === true;
    }
    if (!integerRatings) throw incompatible();
    if (method === "GET")
      path += (path.includes("?") ? "&" : "?") + "ratingVersion=2";
    const result = await request<T & { ratingVersion?: number }>(
      path,
      method,
      data,
      signal,
    );
    if (result?.ratingVersion !== 2) {
      integerRatings = undefined;
      throw incompatible();
    }
    return result;
  }
  const ratingListeners = new Set<() => void>();
  const libraryWrites = new Map<number | "history", Promise<void>>();
  const progressWrites = new Map<number, Promise<void>>();
  async function request<T>(
    path: string,
    method = "GET",
    data?: unknown,
    signal?: AbortSignal,
  ): Promise<T> {
    signal?.throwIfAborted();
    const auth = path.startsWith("/auth/");
    const selecting = path === "/libraries/select";
    const control = auth || selecting || path === "/libraries";
    const business = !control && path !== "/health";
    if (!isCurrent() || (control && binding) || (business && multi && !binding))
      throw stale();
    if (
      business &&
      method !== "GET" &&
      path !== "/library/gloss" &&
      !canWrite()
    )
      throw new ApiError(403, "forbidden", "只读访客无权执行此操作", 0);
    if (auth && method === "POST") {
      sessionRevision++;
      authenticated();
    }
    if (multi && path === "/auth/me") sessionRevision++;
    if (selecting) {
      // POST 丢失响应时，服务端可能已经切换。必须重新获取列表再开放业务。
      sessionRevision++;
      invalidate();
      remember();
    }
    const context = binding?.context;
    const headers: Record<string, string> = {};
    if (context && business) {
      headers["X-Library-Uid"] = context.libraryUid;
      headers["X-Data-Generation"] = context.dataGeneration;
      headers["X-Selection-Epoch"] = context.selectionEpoch;
    }
    if (data !== undefined) headers["Content-Type"] = "application/json";
    const requestRevision = sessionRevision;
    function guard() {
      if (!isCurrent()) throw stale();
      signal?.throwIfAborted();
      if (
        (control || path === "/health") &&
        requestRevision !== sessionRevision
      )
        throw new ApiError(401, "unauthorized", "会话已变更", 0);
    }
    const lifetime = binding?.signal;
    const fetchSignal =
      lifetime && signal && AbortSignal.any
        ? AbortSignal.any([lifetime, signal])
        : (signal ?? lifetime);
    let res: Response;
    try {
      res = await fetch(root + path, {
        method,
        credentials: "same-origin",
        keepalive: path.endsWith("/progress"),
        cache: "no-store",
        ...(fetchSignal ? { signal: fetchSignal } : {}),
        ...(Object.keys(headers).length ? { headers } : {}),
        ...(data === undefined
          ? {}
          : {
              body: JSON.stringify(data),
            }),
      });
    } catch (e) {
      guard();
      onReachability?.(false);
      throw e;
    }
    guard();
    onReachability?.(res.status < 500);
    if (!res.ok) {
      if (
        res.status === 401 &&
        requestRevision === sessionRevision &&
        path !== "/auth/login" &&
        path !== "/auth/pair"
      ) {
        sessionRevision++;
        integerRatings = undefined;
        setCapabilities(undefined);
        onUnauthorized();
      }
      const body: unknown = await res.json().catch(() => null);
      if (res.status !== 401) guard();
      const error =
        body && typeof body === "object" && "error" in body ? body.error : null;
      const fields =
        error && typeof error === "object"
          ? (error as Record<string, unknown>)
          : {};
      if (binding && business) {
        if (
          res.status === 403 ||
          (res.status === 409 && fields.code === "stale_context")
        )
          recheck(multi);
        else if (multi && res.status === 404) recheck(false);
      }
      const retryAfter = fields.retryAfterSec ?? res.headers.get("Retry-After");
      const retry =
        typeof retryAfter === "number" || typeof retryAfter === "string"
          ? Number(retryAfter)
          : 0;
      throw new ApiError(
        res.status,
        typeof fields.code === "string" ? fields.code : "http",
        typeof fields.message === "string"
          ? fields.message
          : "请求失败 " + res.status,
        Number.isFinite(retry) && retry > 0 ? Math.ceil(retry) : 0,
      );
    }
    const result: T = res.status === 204 ? (undefined as T) : await res.json();
    guard();
    if (selecting || path === "/libraries") {
      try {
        remember(validateSelection(result as LibrarySelection));
      } catch (e) {
        remember();
        throw e;
      }
    }
    if (path === "/auth/logout") {
      integerRatings = undefined;
      setCapabilities(undefined);
    } else if (auth || path === "/health") {
      const caps = (result as Info)?.capabilities;
      if (auth) {
        const server = result as Session;
        authenticated(server);
        multi = caps?.includes("multiLibrary") === true;
        writable =
          !multi && (server.role === undefined || server.role === "admin");
        integerRatings = caps?.includes("integerRatings") === true;
      }
      setCapabilities(caps);
    }
    return result;
  }
  // 同一作品的评分、笔记与标签写入按顺序发出，历史删除也与历史读取保持顺序。
  function afterLibraryWrites<T>(
    id: number | "history",
    run: () => Promise<T>,
    includeProgress = false,
  ): Promise<T> {
    const revision = sessionRevision;
    const execute = () => {
      if (revision !== sessionRevision)
        return Promise.reject(
          new ApiError(401, "unauthorized", "会话已变更，请重新操作", 0),
        );
      return run();
    };
    const pending = libraryWrites.get(id);
    const progress =
      includeProgress && typeof id === "number" && progressWrites.get(id);
    if (progress) return Promise.all([pending, progress]).then(execute);
    return pending ? pending.then(execute) : execute();
  }
  function writeLibrary<T>(id: number | "history", run: () => Promise<T>) {
    const result = afterLibraryWrites(id, run);
    const settled = result.then(
      () => {},
      () => {},
    );
    libraryWrites.set(id, settled);
    void settled.then(() => {
      if (libraryWrites.get(id) === settled) libraryWrites.delete(id);
    });
    return result;
  }
  // 快照只在签发它的登录和选库绑定内使用。同号作品、相同代次也不能跨会话提交。
  const issued = new WeakMap<
    MobileReadingSnapshot,
    {
      workId: number;
      revision: string;
      allowed: Map<string, ReadingSnapshot["candidates"][number]["actions"]>;
    }
  >();
  function checkReadingAccess() {
    if (!isCurrent()) throw stale();
    if (!readingTags)
      throw new ApiError(400, "unsupported", "当前服务不支持阅读标签", 0);
  }
  function rememberReading(workId: number, snapshot: MobileReadingSnapshot) {
    checkReadingAccess();
    const context = binding?.context;
    if (
      !context ||
      snapshot?.workId !== workId ||
      snapshot.libraryUid !== context.libraryUid ||
      snapshot.selectionEpoch !== context.selectionEpoch ||
      snapshot.dataGeneration !== context.dataGeneration ||
      typeof snapshot.revision !== "string" ||
      !snapshot.revision
    )
      throw stale();
    issued.set(snapshot, {
      workId,
      revision: snapshot.revision,
      allowed: new Map(snapshot.candidates.map((c) => [c.id, [...c.actions]])),
    });
    return snapshot;
  }
  return {
    isCurrent,
    canWrite,
    accessSignal: binding?.signal,
    isMultiLibrary: () => multi,
    libraries: async () => {
      if (!multi || binding) throw stale();
      return request<LibrarySelection>("/libraries");
    },
    selectLibrary: async (
      { libraryUid, dataGeneration }: LibraryOption,
      selectionEpoch: string,
    ) => {
      if (!multi || binding) throw stale();
      return request<LibrarySelection>("/libraries/select", "POST", {
        libraryUid,
        dataGeneration,
        selectionEpoch,
      });
    },
    health: () => request<Info & { ok: boolean }>("/health"),
    supportsTagRemoval: () => tagRemoval,
    supportsReadingTags: () => isCurrent() && readingTags,
    supportsLibraryRefresh: () => libraryRefresh === true,
    onCapabilitiesChanged(listener: () => void) {
      capabilityListeners.add(listener);
      return () => {
        capabilityListeners.delete(listener);
      };
    },
    triggerLibraryRefresh: (signal?: AbortSignal) =>
      request<LibraryRefreshStatus>("/library/refresh", "POST", {}, signal),
    getLibraryRefreshStatus: (jobIds: number[], signal?: AbortSignal) =>
      request<LibraryRefreshStatus>(
        "/library/refresh" + query({ jobs: jobIds.join(",") }),
        "GET",
        undefined,
        signal,
      ),
    pair: (pairToken: string, deviceName: string, deviceId?: string) =>
      request<Session & { token: string }>("/auth/pair", "POST", {
        pairToken,
        deviceName,
        deviceId,
      }),
    login: (password: string, deviceName: string, deviceId?: string) =>
      request<Session & { token: string }>("/auth/login", "POST", {
        password,
        deviceName,
        deviceId,
      }),
    logout: () => request<void>("/auth/logout", "POST"),
    me: () => request<Session & Info>("/auth/me"),
    listSeries: (q = "") =>
      request<List<Series>>("/library/series" + query({ q, limit: 100 })),
    renameSeries: (id: number, name: string) =>
      request<Pick<Series, "seriesId" | "name">>(
        "/library/series/" + id,
        "PATCH",
        { name },
      ),
    deleteSeries: (id: number) =>
      request<void>("/library/series/" + id, "DELETE"),
    setSeriesCover: (id: number, editionId: number | null) =>
      request<Pick<Series, "seriesId" | "coverEditionId" | "coverRev">>(
        "/library/series/" + id + "/cover",
        "PUT",
        { editionId },
      ),
    checkUpdate: (signal?: AbortSignal) =>
      request<{
        serverVersion: string;
        latestVersion: string;
        hasUpdate: boolean;
        releaseUrl: string;
        apkUrl?: string | null;
        notes?: string | null;
      }>("/update/check", "GET", undefined, signal),
    assignSeries: (workIds: number[], name: string) =>
      request<{ seriesId: number; name: string; assigned: number }>(
        "/works/series",
        "POST",
        { workIds, name },
      ),
    trashWorks: (workIds: number[]) =>
      request<{ trashed: number; failed: number }>("/works/trash", "POST", {
        workIds,
      }),
    listWorks: (params: Filters = {}, signal?: AbortSignal) =>
      ratingRequest<
        Page<Card & { ordinal?: number | null }> & { seriesOrdinals?: boolean }
      >("/library/works" + query(params), "GET", undefined, signal),
    getFacets: (params: Filters = {}) =>
      ratingRequest<{
        tags: (Tag & { count: number })[];
        ratings: { rating: number | null; count: number }[];
      }>("/library/facets" + query(params)),
    listCollections: () =>
      ratingRequest<
        List<{
          id: number;
          name: string;
          previewCovers?: Cover[];
          query: unknown;
          tags: unknown;
          seriesName: string | null;
        }>
      >("/library/collections"),
    listTags: (
      params: { q?: string; namespace?: string; limit?: number } = {},
    ) =>
      request<List<Tag & { workCount: number }>>(
        "/library/tags" + query(params),
      ),
    deleteHistory: (id: number) =>
      writeLibrary("history", () =>
        request<void>("/library/history/" + id, "DELETE"),
      ),
    getReadingTags: (workId: number, signal?: AbortSignal) =>
      afterLibraryWrites(workId, async () => {
        checkReadingAccess();
        if (!Number.isSafeInteger(workId) || workId < 1) throw invalidReading();
        const snapshot = await request<MobileReadingSnapshot>(
          "/works/" + workId + "/reading-tags",
          "GET",
          undefined,
          signal,
        );
        return rememberReading(workId, snapshot);
      }),
    submitReadingTags: async (
      snapshot: MobileReadingSnapshot,
      operationId: string,
      action: MobileReadingOperation,
      signal?: AbortSignal,
    ) => {
      checkReadingAccess();
      if (!canWrite())
        throw new ApiError(403, "forbidden", "只读访客无权执行此操作", 0);
      const original = issued.get(snapshot);
      if (
        !original ||
        snapshot.libraryUid !== binding?.context?.libraryUid ||
        snapshot.dataGeneration !== binding?.context?.dataGeneration ||
        snapshot.selectionEpoch !== binding?.context?.selectionEpoch ||
        snapshot.workId !== original.workId ||
        snapshot.revision !== original.revision
      )
        throw stale();
      if (!operationKey(operationId)) throw invalidReading();
      // 入队前复制白名单字段，不随面板的编辑状态改变请求，也不回传候选或证据。
      const body = {
        operationId,
        revision: original.revision,
        action: readingAction(action),
      };
      const intent = body.action;
      if (
        intent.kind === "select" &&
        intent.ids.some(
          (id) => !original.allowed.get(id)?.includes(intent.action),
        )
      )
        throw invalidReading();
      return writeLibrary(original.workId, async () => {
        checkReadingAccess();
        const result = await request<MobileReadingOutcome>(
          "/works/" + original.workId + "/reading-tags/actions",
          "POST",
          body,
          signal,
        );
        rememberReading(original.workId, result?.snapshot);
        return result;
      });
    },
    removeTag: (workId: number, id: number) =>
      writeLibrary(workId, () =>
        request<void>("/works/" + workId + "/tags/" + id, "DELETE"),
      ),
    acceptTag: (workId: number, id: number) =>
      writeLibrary(workId, () =>
        request<void>("/works/" + workId + "/tags/" + id + "/accept", "POST"),
      ),
    ignoreTag: (workId: number, id: number) =>
      writeLibrary(workId, () =>
        request<void>("/works/" + workId + "/tags/" + id + "/ignore", "DELETE"),
      ),
    listHistory: (
      params: {
        beforeEndedAt?: number;
        beforeId?: number;
        limit?: number;
      } = {},
      signal?: AbortSignal,
    ) =>
      afterLibraryWrites("history", () =>
        request<{
          entries: (Item & {
            id?: number;
            sessionId?: number;
            startedAt?: number;
            endedAt: number;
            endPage: number;
            pageCount: number;
          })[];
          next: Cursor | null;
        }>("/library/history" + query(params), "GET", undefined, signal),
      ),
    listFavorites: (
      params: {
        offset?: number;
        limit?: number;
        groupBy?: "work";
        workId?: number;
      } = {},
      signal?: AbortSignal,
    ) =>
      request<FavoritesPage>(
        "/library/favorites" + query(params),
        "GET",
        undefined,
        signal,
      ),
    glossTexts: (texts: string[]) =>
      request<List<Segment[]>>("/library/gloss", "POST", { texts }),
    getWorkDetail: (id: number, signal?: AbortSignal) =>
      afterLibraryWrites(
        id,
        () => ratingRequest<Detail>("/works/" + id, "GET", undefined, signal),
        true,
      ),
    onRatingChanged(listener: () => void) {
      ratingListeners.add(listener);
      return () => {
        ratingListeners.delete(listener);
      };
    },
    setWorkRating: (id: number, rating: number | null) =>
      writeLibrary(id, () =>
        ratingRequest<Pick<Book, "workId" | "rating">>(
          "/works/" + id + "/rating-v2",
          "PUT",
          { rating, ratingVersion: 2 },
        ).then((result) => {
          ratingListeners.forEach((listener) => listener());
          return result;
        }),
      ),
    setWorkNotes: (id: number, notes: string | null) =>
      writeLibrary(id, () =>
        request<Pick<Detail, "notes" | "notesUpdatedAt">>(
          "/works/" + id + "/notes",
          "PUT",
          { notes },
        ),
      ),
    comicPages: (id: number, preview = false) =>
      request<Comic>(
        edition(id) + "/pages" + (preview || !canWrite() ? "?preview=1" : ""),
      ),
    comicPageUrl: (id: number, index: number, v: string, quality: Quality) =>
      media(edition(id) + "/pages/" + index, { v, quality }),
    comicCoverUrl: (id: number, v: string | null) =>
      media(edition(id) + "/cover", { v }),
    comicThumbUrl: (
      id: number,
      index: number,
      v: string | null,
      w: 128 | 192 | 256 | 384 | 512,
    ) => media(edition(id) + "/thumb/" + index, { v, w }),
    comicSetProgress: (
      id: number,
      body: {
        page: number;
        pageCount?: number;
        clientUpdatedAt?: number;
        force?: boolean;
      },
      workId?: number,
    ) => {
      const result = request<Progress & { applied: boolean }>(
        edition(id) + "/progress",
        "PUT",
        body,
      );
      if (workId !== undefined) {
        // 多次进度请求可并发发出，退出阅读器后的详情读取等待这些写入结束。
        const settled = result.then(
          () => {},
          () => {},
        );
        const previous = progressWrites.get(workId);
        const pending = previous
          ? Promise.all([previous, settled]).then(() => {})
          : settled;
        progressWrites.set(workId, pending);
        void pending.then(() => {
          if (progressWrites.get(workId) === pending)
            progressWrites.delete(workId);
        });
      }
      return result;
    },
    comicAddFavorite: (id: number, page: number) =>
      request<
        Favorite & { workId: number; editionId: number; createdAt: number }
      >(edition(id) + "/favorites", "POST", { page }),
    comicRemoveFavorite: (id: number) =>
      request<void>("/comic/favorites/" + id, "DELETE"),
  };
}
export type Api = ReturnType<typeof createClient>;
