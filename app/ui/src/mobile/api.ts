export type Quality = "original" | "high" | "medium" | "data_saver";
type Server = { serverId: string; serverName: string };
type Info = Server & {
  appVersion: string;
  apiVersion: 1;
  capabilities: string[];
};
export type Identity = { role?: "admin" | "reader"; userId?: number };
type Session = Server &
  Identity & {
    sessionId: string;
    deviceName: string;
    expiresAt: number;
  };
type Tag = { id: number; namespace: string; name: string };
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
export function createApi(
  onUnauthorized: () => void = () => {},
  onReachability?: (reachable: boolean) => void,
) {
  let sessionRevision = 0;
  const libraryWrites = new Map<number | "history", Promise<void>>();
  const progressWrites = new Map<number, Promise<void>>();
  async function request<T>(
    path: string,
    method = "GET",
    data?: unknown,
    signal?: AbortSignal,
  ): Promise<T> {
    signal?.throwIfAborted();
    const revision = sessionRevision;
    let res: Response;
    try {
      res = await fetch(root + path, {
        method,
        credentials: "same-origin",
        keepalive: path.endsWith("/progress"),
        ...(signal ? { signal } : {}),
        ...(data === undefined
          ? {}
          : {
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify(data),
            }),
      });
    } catch (e) {
      if (!signal?.aborted) onReachability?.(false);
      throw e;
    }
    signal?.throwIfAborted();
    onReachability?.(res.status < 500);
    if (!res.ok) {
      if (
        res.status === 401 &&
        revision === sessionRevision &&
        path !== "/auth/login" &&
        path !== "/auth/pair"
      ) {
        sessionRevision++;
        onUnauthorized();
      }
      const body: unknown = await res.json().catch(() => null);
      const error =
        body && typeof body === "object" && "error" in body ? body.error : null;
      const fields =
        error && typeof error === "object"
          ? (error as Record<string, unknown>)
          : {};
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
    if (
      path === "/auth/login" ||
      path === "/auth/pair" ||
      path === "/auth/logout"
    )
      sessionRevision++;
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
  return {
    health: () => request<Info & { ok: boolean }>("/health"),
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
      request<Page<Card>>(
        "/library/works" + query(params),
        "GET",
        undefined,
        signal,
      ),
    getFacets: (params: Filters = {}) =>
      request<{ tags: (Tag & { count: number })[] }>(
        "/library/facets" + query(params),
      ),
    listCollections: () =>
      request<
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
    listFavorites: (params: { offset?: number; limit?: number } = {}) =>
      request<Page<Item & Favorite & { createdAt: number }>>(
        "/library/favorites" + query(params),
      ),
    glossTexts: (texts: string[]) =>
      request<List<Segment[]>>("/library/gloss", "POST", { texts }),
    getWorkDetail: (id: number, signal?: AbortSignal) =>
      afterLibraryWrites(
        id,
        () => request<Detail>("/works/" + id, "GET", undefined, signal),
        true,
      ),
    setWorkRating: (id: number, rating: number | null) =>
      writeLibrary(id, () =>
        request<Pick<Book, "workId" | "rating">>(
          "/works/" + id + "/rating",
          "PUT",
          { rating },
        ),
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
      request<Comic>(edition(id) + "/pages" + (preview ? "?preview=1" : "")),
    comicPageUrl: (id: number, index: number, v: string, quality: Quality) =>
      root + edition(id) + "/pages/" + index + query({ v, quality }),
    comicCoverUrl: (id: number, v: string | null) =>
      root + edition(id) + "/cover" + query({ v }),
    comicThumbUrl: (
      id: number,
      index: number,
      v: string | null,
      w: 128 | 192 | 256 | 384 | 512,
    ) => root + edition(id) + "/thumb/" + index + query({ v, w }),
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
export type Api = ReturnType<typeof createApi>;
