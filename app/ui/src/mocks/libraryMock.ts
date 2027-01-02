import type {
  ReadingSubmitArgs,
  ReadingConfigureArgs,
  DesktopLibraries,
  AdSettings,
  AdEnableArgs,
  AdDeleteArgs,
  AdImportArgs,
} from "../ipc";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { sampleDesktop, sampleLibrary } from "./desktop";
import { createReadingMock } from "./readingTags";
import {
  EVENTS,
  type AddRootArgs,
  type AddTagArgs,
  type AddExistingTagArgs,
  type WorksExistingTagArgs,
  type TagSelection,
  type TagDeleteArgs,
  type TagDeletePreview,
  type TagCandidatePage,
  type AppInfo,
  type TextGlossArgs,
  type CardsArgs,
  type EditionArgs,
  type EditionDto,
  type EditionFormat,
  type FolderNodeDto,
  type FolderRuleArgs,
  type FoldersArgs,
  type FavoriteDto,
  type FavoriteArgs,
  type FavoritesListArgs,
  type HistoryDeleteArgs,
  type HistoryEntry,
  type HistoryPage,
  type IpcError,
  type JobsSummary,
  type LibraryFacets,
  type LibraryQuery,
  type LibraryQueryResult,
  type OpenEditionResult,
  type PauseArgs,
  type PageCopyArgs,
  type ProgressArgs,
  type RatingSource,
  type PruneMissingArgs,
  type RemoveRootArgs,
  type RemoveTagArgs,
  type RescanArgs,
  type RootDto,
  type ScanSummary,
  type RemotePermissionsDto,
  type RemotePermissionsArgs,
  type RemotePairingArgs,
  type RemoteServerStatus,
  type RemoteSettingsArgs,
  type Settings,
  type DuplicateGroup,
  type DuplicatesListArgs,
  type DuplicatesUnignoreArgs,
  type StatsArgs,
  type StatsOverview,
  type SetNotesArgs,
  type WorkNotesDto,
  type SetRatingArgs,
  type SuggestionDto,
  type SuggestionIdsArgs,
  type SuggestionsFilterArgs,
  type SuggestionsListArgs,
  type SuggestionsPage,
  type SuggestionsSummaryDto,
  type TagAliasDto,
  type TagAliasDeleteArgs,
  type GlossSettings,
  type BackupSettings,
  type PluginsStateDto,
  type OfflinePackDto,
  type PluginsSetConfigArgs,
  type OnlineSettings,
  type LocalMapping,
  type LocalTerm,
  type LocalVocabulary,
  type TagsChange,
  type TagsChangeArgs,
  type LocalMappingSave,
  type LocalImportDiscovery,
  type LocalImportSelection,
  type LocalImportRecalculate,
  type LocalImportStatus,
  type LocalImportSettings,
  type GalleryFetchArgs,
  type MetadataApplyArgs,
  type MetadataSearchArgs,
  type MetadataPreviewArgs,
  type WorkOnlineRefDto,
  type GallerySearchArgs,
  type OnlineTag,
  type OnlineMapArgs,
  type OnlineListArgs,
  type EhtagStatus,
  type TagAliasUpsertArgs,
  type CollectionArgs,
  type CollectionCreateArgs,
  type CollectionMoveArgs,
  type CollectionUpdateArgs,
  type SmartCollection,
  type TagDto,
  type TagCount,
  type TagsListArgs,
  type SearchAssistArgs,
  type TagsMergeArgs,
  type TagsRenameArgs,
  type TagsUsageArgs,
  type TagUsagePage,
  type ViewportArgs,
  type VolumeDto,
  type WorkArgs,
  type WorkCard,
  type WorkDetail,
  type WorkId,
  type WorkSuggestionsDto,
  type WorkTagDto,
  type WorksArgs,
  type WorksRatingArgs,
  type SeriesDto,
  type SeriesListArgs,
  type WorkSetSeriesArgs,
  type WorkRemoveSeriesArgs,
  type WorksSeriesArgs,
  type WorksTagArgs,
  type WorksUntagArgs,
} from "../ipc";
import { emitMockEvent } from "../ipc/mockEvents";
import { normalizeTag } from "../features/detail/tagNames";
import { highConfidence } from "../features/suggestions/suggestionActions";

export { previewCover } from "./mockCover";

function fail(code: IpcError["code"], message: string): never {
  throw {
    code,
    message,
    detail: null,
    retryable: [
      "io",
      "busy",
      "timeout",
      "library_offline",
      "root_missing",
    ].includes(code),
  } satisfies IpcError;
}

function required<T>(value: T | undefined, message: string): T {
  if (value === undefined) return fail("not_found", message);
  return value;
}

function manualTag(tag: TagDto): WorkTagDto {
  return { tag, source: "manual", confidence: 1, confirmed: true };
}

const tagCatalog: TagDto[] = [
  { id: 1, namespace: "author", name: "示例作者", workCount: 0 },
  { id: 2, namespace: "attribute", name: "示例属性", workCount: 0 },
  { id: 3, namespace: "personal", name: "待读", workCount: 0 },
  { id: 4, namespace: "personal", name: "读完", workCount: 0 },
];
const tagSettingsSamples: TagDto[] = [
  { id: 1001, namespace: "ip", name: "示例原作旧称", workCount: 0 },
  { id: 1002, namespace: "ip", name: "示例原作", workCount: 0 },
];
const mockFormats: EditionFormat[] = ["cbz", "zip", "folder"];
const mockDataDir = "Z:/示例程序数据";

function mockAbsolutePath(path: string): string {
  const value = path
    .replaceAll("\\", "/")
    .replace(/^\/\/\?\/(?=[a-z]:\/)/iu, "");
  const mount = value.match(/^(?:[a-z]:\/|\/(?!\/))/iu)?.[0];
  if (!mount) return fail("invalid_argument", "请输入绝对路径");
  const parts: string[] = [];
  for (const part of value.slice(mount.length).split("/")) {
    if (part === "..") parts.pop();
    else if (part && part !== ".") parts.push(part);
  }
  return mount + parts.join("/");
}

function pathsOverlap(left: string, right: string) {
  const a = left.toLowerCase().replace(/\/?$/u, "/");
  const b = right.toLowerCase().replace(/\/?$/u, "/");
  return a.startsWith(b) || b.startsWith(a);
}

export function installLibraryMock(count: number) {
  mockWindows("main");
  // 浏览器预览没有 DWM，保留渐变回退。测试可直接使用下方模拟器。
  const mock = createLibraryMock(count);
  mockIPC(
    (name, payload) => (name === "sync_caption" ? false : mock(name, payload)),
    { shouldMockEvents: true },
  );
}

export function createLibraryMock(
  count: number,
  signal?: AbortSignal,
): Parameters<typeof mockIPC>[0] {
  const now = Date.now();
  const day = 86_400_000;
  const roots = new Map<number, RootDto>();
  const adPages = new Map<number, number[]>();
  const ads: AdSettings = { enabled: true, qr: true, signatures: [] };
  let signatureId = 0;
  const collections: SmartCollection[] = [];
  let nextCollectionId = 1;
  function collectionData(input: LibraryQuery) {
    const query = { ...input, randomSeed: null };
    const labels = [...input.includeTags, ...input.excludeTags].map(
      (id) => tags.get(id) ?? fail("not_found", "标签不存在"),
    );
    return {
      query,
      tags: labels,
      seriesName:
        input.seriesId === null
          ? null
          : (seriesCounts(cards.values()).find(
              (item) => item.seriesId === input.seriesId,
            )?.name ?? null),
      missingTags: [],
      count: 0,
    };
  }
  const ignoredDuplicates = new Set<string>();
  const cards = new Map<WorkId, WorkCard>();
  const tags = new Map(
    [...tagCatalog, ...tagSettingsSamples].map((tag) => [tag.id, { ...tag }]),
  );
  const aliases = new Map<number, TagAliasDto>([
    [1, { id: 1, pattern: "示例原作旧称", namespace: "ip", name: "示例原作" }],
    [2, { id: 2, pattern: "合成忽略标记", namespace: null, name: null }],
  ]);
  let nextAliasId = aliases.size;
  const workTags = new Map<WorkId, WorkTagDto[]>();
  const sources = new Map<WorkId, RatingSource>();
  const vetoes = new Map<WorkId, Set<TagDto["id"]>>();
  const scans = new Map<RootDto["id"], () => void>();
  const folderRules = new Map<string, FolderNodeDto["rule"]>();
  const coverQueue = new Set<number>();
  const suggestionSamples = [
    [{ namespace: "author", name: "测试署名", confidence: 0.95 }],
    [
      { namespace: "language", name: "示例语言", confidence: 0.85 },
      { namespace: "content", name: "示例主题", confidence: 0.55 },
    ],
    [{ namespace: "content", name: "示例题材", confidence: 0.8 }],
  ] satisfies Omit<SuggestionDto, "id" | "origin">[][];
  let nextSuggestionId = 0;
  const suggestions = new Map<WorkId, SuggestionDto[]>();
  let suggestionJob: number | undefined;
  let runningSuggestions = false;
  let rootId = 0;
  let tagId = tagCatalog.length;
  let jobId = 0;
  let paused = false;
  let nextCover: (() => void) | undefined;
  let glossSettings: GlossSettings = { enabled: false, source: "dictionary" };
  let backup: BackupSettings = {
    directory: mockDataDir + "/backups/manual",
    intervalDays: 0,
    keep: 7,
    thumbnails: false,
  };
  const emptyPack: OfflinePackDto = {
    id: "offline_eh",
    name: "离线数据包 (E-Hentai)",
    installed: false,
    version: null,
    itemCount: 0,
    bytes: 0,
    importedAt: null,
    sourceFormat: null,
  };
  let pack = emptyPack;
  let plugins: PluginsStateDto = {
    onlineEnabled: false,
    timeoutSecs: 15,
    proxyUrl: null,
    plugins: [
      {
        id: "eh",
        name: "E-Hentai",
        allowedHosts: ["e-hentai.org", "api.e-hentai.org"],
      },
      {
        id: "chaika",
        name: "Chaika / Panda Backup",
        allowedHosts: ["panda.chaika.moe"],
      },
      {
        id: "hitomi",
        name: "Hitomi",
        allowedHosts: ["ltn.gold-usergeneratedcontent.net"],
      },
      { id: pack.id, name: pack.name, allowedHosts: [] },
    ].map((p) => ({
      ...p,
      description: p.name,
      supportedKinds: ["comic"],
      supportsSearch: true,
      supportsDirectLookup: true,
      offline: p.id === pack.id,
      enabled: true,
    })),
  };
  const localMappings = new Map<string, LocalMapping>();
  let vocabularyRevision = 0;
  const knownNames = new Map([
    ["artist:spring", 1],
    ["artist:haru", 1],
  ]);
  function vocabulary(): LocalVocabulary {
    const current = countTags([...tags.values()]);
    const words = new Set([
      ...knownNames.keys(),
      "other:spring",
      ...localMappings.keys(),
    ]);
    const rows = Array.from(words, (rawTag): LocalTerm => {
      const rule = localMappings.get(rawTag);
      const target =
        current.find((t) =>
          rule?.name
            ? t.name === rule.name && rule.namespace === t.namespace
            : t.id === knownNames.get(rawTag),
        ) ?? null;
      const candidates: TagDto[] =
        rawTag === "other:spring"
          ? ["春天", "泉水"].map((name) => ({
              name,
              namespace: "content",
              id: 0,
              workCount: 0,
            }))
          : [];
      return {
        rawTag,
        namespace: target?.namespace ?? rule?.namespace ?? "content",
        name: target?.name ?? rule?.name ?? "",
        translation: rawTag === "other:spring" ? "春天" : null,
        workCount: target?.workCount ?? 0,
        target,
        candidates,
        status:
          rule?.action === "block"
            ? "blocked"
            : rule?.action === "map"
              ? "mapped"
              : target
                ? "known"
                : "ambiguous",
      };
    });
    return { rows, revision: vocabularyRevision, cancellableBatchIds: [] };
  }
  let localImport: LocalImportStatus = {
    enabled: false,
    libraryUid: sampleLibrary.libraryUid,
    onScan: false,
    autoConfirmed: false,
    batches: [],
    rules: {
      archives: false,
      author: "pending",
      circle: "pending",
      ip: "pending",
      character: "pending",
      language: "pending",
      content: "pending",
      attribute: "pending",
    },
  };
  let online: OnlineSettings = {
    enabled: false,
    newTagName: "zh",
    contentLimit: 10,
  };
  let status: EhtagStatus = {
    version: null,
    downloadedAt: null,
    failed: false,
  };
  const refs = new Map<WorkId, WorkOnlineRefDto[]>();
  const galleries = new Set<WorkId>();
  const mappings: OnlineTag[] = [];
  const artistBlocked = () =>
    mappings.some(
      (m) =>
        m.namespace === "artist" && m.raw === "合成作者" && m.pref === "skip",
    );
  let mockPair: { baseUrl: string; expiresAt: number } | undefined;
  let permissions: RemotePermissionsDto = {
    revision: "1",
    libraries: [
      { libraryUid: "mock", dataGeneration: "1", name: "示例资料库" },
    ],
    defaults: [],
    sessions: [],
  };
  let remote: RemoteServerStatus = {
    enabled: false,
    running: false,
    port: 18420,
    bindMode: "lan",
    externalUrl: null,
    trustProxy: false,
    serverName: "本子管理器",
    hasPassword: false,
    activeSessions: 0,
    addresses: [],
    lastError: null,
  };
  let settings: Settings = {
    scanThreads: 4,
    watchQuietSecs: 3,
    thumbThreads: 6,
    thumbSize: 360,
    thumbQuality: 80,
    heartRatings: [6, 8, 10],
    logLevel: "info",
    libraryIndexCopy: false,
    suggestAutoAccept: [],
  };

  function schedule(task: () => void, delay: number) {
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", cancel);
      if (!signal?.aborted) task();
    }, delay);
    function cancel() {
      signal?.removeEventListener("abort", cancel);
      clearTimeout(timer);
    }
    if (signal?.aborted) cancel();
    else signal?.addEventListener("abort", cancel, { once: true });
    return cancel;
  }

  function newRoot(path: string, online = true): RootDto {
    rootId += 1;
    const root: RootDto = {
      id: rootId,
      pendingIndexCopy: null,
      volumeId: rootId,
      displayName: path.split(/[\\/]/u).filter(Boolean).at(-1) ?? path,
      path: online ? path : null,
      lastKnownPath: path,
      online,
      offlineReason: online ? null : "volume_offline",
      enabled: true,
      editionCount: 0,
      missingCount: 0,
      lastFullScanAt: null,
      lastCheckAt: null,
      indexCopyAt: null,
      scanning: false,
    };
    roots.set(root.id, root);
    return root;
  }

  const rootOf = new Map<WorkId, RootDto["id"]>();
  if (count > 0) {
    const online = newRoot("X:/示例资料库");
    const offline = newRoot("Y:/示例归档", false);
    online.lastFullScanAt = now - day;
    online.indexCopyAt = now - 1800000;
    online.lastCheckAt = now - 3_600_000;
    offline.lastFullScanAt = now - 7 * day;
    for (let id = 1; id <= count; id += 1) {
      const root = id % 13 === 0 ? offline : online;
      const status = !root.online
        ? "offline"
        : id % 19 === 0
          ? "missing"
          : id % 29 === 0
            ? "unreadable"
            : "ok";
      const rating = id % 3 === 0 ? null : 4 + (id % 7);
      if (rating !== null) sources.set(id, "folder");
      root.editionCount += 1;
      if (status === "missing") root.missingCount += 1;
      rootOf.set(id, root.id);
      cards.set(id, {
        id,
        title: "サンプル作品 " + String(id).padStart(5, "0"),
        rating,
        primaryEditionId: id,
        format: mockFormats[id % mockFormats.length],
        pageCount: 16 + (id % 120),
        status,
        coverRev: "1",
        tags: [],
        addedAt: now - id * 3_600_000,
        lastReadAt: id % 4 === 0 ? now - day - id * 60_000 : null,
        progressPage: id % 4 === 0 ? id % 15 : null,
      });
    }
  }

  const unavailable = [...cards.values()].find((card) => card.status !== "ok");
  let history = [cards.get(1), cards.get(2), unavailable ?? cards.get(3)]
    .filter((card) => card !== undefined)
    .map((card, index): HistoryEntry => {
      const endedAt = new Date(now);
      endedAt.setDate(endedAt.getDate() - index);
      const midnight = new Date(endedAt);
      midnight.setHours(0, 0, 0, 0);
      const endPage = 6 + index * 3;
      return {
        sessionId: index + 1,
        editionId: card.primaryEditionId,
        workId: card.id,
        title: card.title,
        coverRev: card.coverRev,
        startedAt: Math.max(+midnight, +endedAt - (8 + index * 7) * 60_000),
        endedAt: +endedAt,
        startPage: 0,
        endPage,
        maxPage: endPage,
        pageCount: card.pageCount,
        pagesTurned: endPage,
        available: card.status === "ok",
      };
    });

  let nextFavorite = history.length;
  let favorites: FavoriteDto[] = history.map((h, i) => ({
    id: i + 1,
    workId: h.workId,
    workTitle: h.title,
    editionId: h.editionId,
    page: h.endPage,
    pageName: `${h.endPage + 1}.jpg`,
    createdAt: h.endedAt,
    available: h.available,
  }));
  function favoritesChanged() {
    void emitMockEvent(EVENTS.favoritesChanged, null);
  }
  function jobs(): JobsSummary {
    const phases: JobsSummary["phases"] = [];
    if (scans.size > 0)
      phases.push({
        phase: "scan",
        queued: 0,
        running: scans.size,
        done: 0,
        failed: 0,
      });
    if (coverQueue.size > 0)
      phases.push({
        phase: "cover",
        queued: coverQueue.size,
        running: 0,
        done: 0,
        failed: 0,
      });
    return {
      queued: [
        0,
        coverQueue.size,
        0,
        suggestionJob !== undefined && !runningSuggestions ? 1 : 0,
      ],
      running: scans.size + Number(runningSuggestions),
      failed: 0,
      paused,
      applyingFolderRules: false,
      phases,
    };
  }

  function coverJobs() {
    void emitMockEvent(EVENTS.jobsSummary, jobs());
    if (nextCover !== undefined || paused || coverQueue.size === 0) return;
    nextCover = schedule(() => {
      nextCover = undefined;
      if (paused) return;
      const items = [...coverQueue].flatMap((id) => {
        const card = cards.get(id);
        if (!card || card.status === "offline") return [];
        card.coverRev = "2";
        return [{ editionId: id, rev: card.coverRev }];
      });
      coverQueue.clear();
      void emitMockEvent(EVENTS.thumbReady, { items });
      void emitMockEvent(EVENTS.jobsSummary, jobs());
    }, 600);
  }

  function startScan({ rootId, mode }: RescanArgs) {
    const root = required(roots.get(rootId), "找不到示例根目录");
    if (!root.online) fail("library_offline", "请接上硬盘");
    if (root.scanning) fail("busy", "此根目录正在扫描");
    const id = ++jobId;
    const directories = Math.max(1, Math.ceil(root.editionCount / 50));
    root.scanning = true;
    const started = Date.now();
    function finish(status: ScanSummary["status"]) {
      scans.delete(rootId);
      root.scanning = false;
      if (status === "ok") {
        if (mode === "full") root.lastFullScanAt = Date.now();
        else root.lastCheckAt = Date.now();
      }
      void emitMockEvent(EVENTS.scanFinished, {
        jobId: id,
        rootId,
        mode,
        status,
        durationMs: Date.now() - started,
        added: 0,
        updated: 0,
        missing: 0,
        relinked: 0,
        issues: 0,
      });
      void emitMockEvent(EVENTS.jobsSummary, jobs());
    }
    const stopTimer = schedule(() => finish("ok"), 800);
    scans.set(rootId, () => {
      stopTimer();
      finish("cancelled");
    });
    void emitMockEvent(EVENTS.jobsSummary, jobs());
    void emitMockEvent(EVENTS.scanProgress, {
      jobId: id,
      rootId,
      mode,
      phase: mode === "incremental" ? "checking" : "listing",
      dirsDone: 0,
      dirsTotal: mode === "incremental" ? directories : null,
      editionsFound: 0,
    });
    return id;
  }

  function getWorkTags(id: WorkId): WorkTagDto[] {
    const custom = workTags.get(id);
    if (custom) return custom;
    return [1, ...(id % 2 ? [2] : [])]
      .filter((tagId) => tags.has(tagId) && !vetoes.get(id)?.has(tagId))
      .map((tagId) => ({
        tag: required(tags.get(tagId), "找不到示例标签"),
        source: tagId === 1 ? "folder" : "rule",
        confidence: 1,
        confirmed: false,
      }));
  }

  function searchFold(text: string) {
    return normalizeTag(text)
      .replace(/[ァ-ヶ]/gu, (ch) =>
        String.fromCharCode(ch.charCodeAt(0) - 0x60),
      )
      .replace(/\s+/gu, " ");
  }

  const memberships = new Map<WorkId, WorkDetail["series"]>();
  let nextSeriesId = 2;
  function seriesCounts(works: Iterable<WorkCard>) {
    const result = new Map<number, SeriesDto>();
    for (const { id } of works)
      for (const { seriesId, name } of seriesFor(id)) {
        const item = result.get(seriesId) ?? { seriesId, name, workCount: 0 };
        item.workCount++;
        result.set(seriesId, item);
      }
    return [...result.values()].sort(
      (a, b) =>
        b.workCount - a.workCount ||
        normalizeTag(a.name).localeCompare(normalizeTag(b.name)) ||
        a.seriesId - b.seriesId,
    );
  }

  function saveSeries(
    ids: WorkId[],
    input: string,
    ordinal: number | null,
    batch: boolean,
    auto: boolean,
  ) {
    const name = input.trim();
    if (
      !name ||
      Array.from(name).length > 200 ||
      (ordinal !== null && (!Number.isFinite(ordinal) || ordinal <= 0))
    )
      fail("invalid_argument", "请检查系列名和卷号");
    if (!ids.length) fail("not_found", "找不到示例作品");
    const series = seriesCounts(cards.values()).find(
      (item) => normalizeTag(item.name) === normalizeTag(name),
    ) ?? { seriesId: nextSeriesId++, name, workCount: 0 };
    let last = 0;
    if (auto)
      for (const id of cards.keys())
        for (const entry of seriesFor(id)) {
          if (entry.seriesId === series.seriesId)
            last = Math.max(last, Math.floor(entry.ordinal ?? 0));
        }
    const assignments = ids.map((id) => {
      const entries = seriesFor(id);
      const prior = entries.find((item) => item.seriesId === series.seriesId);
      if (!prior) series.workCount++;
      const manual =
        batch && prior?.source === "manual" ? prior.ordinal : ordinal;
      let next = manual;
      if (next === null && auto) {
        next = last + 1;
        if (next - last !== 1) fail("invalid_argument", "卷号过大，无法续排");
        last = next;
      }
      const updated: WorkDetail["series"] = [
        ...entries.filter((item) => item !== prior),
        {
          seriesId: series.seriesId,
          name: series.name,
          source: "manual",
          ordinal: next,
        },
      ];
      return { id, updated };
    });
    for (const { id, updated } of assignments) memberships.set(id, updated);
    update(ids);
    return series;
  }

  function seriesFor(id: WorkId): WorkDetail["series"] {
    const stored = memberships.get(id);
    if (stored) return stored;
    return id % 5 === 1
      ? [
          {
            seriesId: 1,
            name: "示例系列",
            ordinal: (id % 9) + 1,
            source: "folder",
          },
        ]
      : [];
  }

  function matching(args: LibraryQuery) {
    const words = Array.from(
      (args.text ?? "").matchAll(/(?:[^\s"]|"[^"]*("|$))+/gu),
      ([word]) => {
        const negative = word.startsWith("-");
        const token = negative ? word.slice(1) : word;
        const separator = token.search(/[:：]/u);
        const head = separator < 0 ? "" : searchFold(token.slice(0, separator));
        const scope = [
          "title",
          "series",
          "tag",
          "author",
          "circle",
          "ip",
          "character",
          "content",
          "language",
          "group",
          "attribute",
          "source",
          "type",
          "personal",
        ].includes(head)
          ? head
          : "";
        const value = scope ? token.slice(separator + 1) : token;
        return { negative, scope, term: searchFold(value.replaceAll('"', "")) };
      },
    ).filter(({ term }) => term);
    return [...cards.values()].filter((card) => {
      if (
        (args.status !== "all" && card.status !== args.status) ||
        (args.rootId !== null && rootOf.get(card.id) !== args.rootId) ||
        (args.unrated && card.rating !== null) ||
        (args.ratingMin !== null &&
          (card.rating === null || card.rating < args.ratingMin)) ||
        (args.ratingMax !== null &&
          (card.rating === null || card.rating > args.ratingMax)) ||
        (args.formats.length > 0 && !args.formats.includes(card.format)) ||
        (args.seriesId !== null &&
          !seriesFor(card.id).some(
            (series) => series.seriesId === args.seriesId,
          ))
      )
        return false;
      if (
        !words.length &&
        args.includeTags.length === 0 &&
        args.excludeTags.length === 0
      )
        return true;
      const entries = getWorkTags(card.id);
      const tagIds = new Set(entries.map((entry) => entry.tag.id));
      return (
        words.every(({ negative, scope, term }) => {
          const found =
            ((!scope || scope === "title") &&
              searchFold(card.title).includes(term)) ||
            ((!scope || scope === "series") &&
              seriesFor(card.id).some((series) =>
                searchFold(series.name).includes(term),
              )) ||
            entries.some(
              ({ tag }) =>
                (!scope || scope === "tag" || scope === tag.namespace) &&
                (searchFold(tag.name).includes(term) ||
                  (args.expandAliases &&
                    namesOf(tag).otherNames.some(
                      (n) =>
                        searchFold(n) === term ||
                        (Array.from(term).length >= 2 &&
                          searchFold(n).includes(term)),
                    ))),
            );
          return found !== negative;
        }) &&
        args.includeTags.every((id) => tagIds.has(id)) &&
        args.excludeTags.every((id) => !tagIds.has(id))
      );
    });
  }

  function query(args: LibraryQuery): LibraryQueryResult {
    const found = matching(args);
    const seed = args.randomSeed ?? 0;
    const randomOrder = (id: WorkId) =>
      Math.imul((id + seed) ^ ((id + seed) >>> 16), 0x45d9f3b) >>> 0;
    function compare(a: WorkCard, b: WorkCard) {
      switch (args.sort) {
        case "added":
          return a.addedAt - b.addedAt;
        case "title":
          return a.title.localeCompare(b.title);
        case "rating":
          return (a.rating ?? -1) - (b.rating ?? -1);
        case "last_read":
          return (a.lastReadAt ?? -1) - (b.lastReadAt ?? -1);
        case "page_count":
          return a.pageCount - b.pageCount;
        case "random":
          return randomOrder(a.id) - randomOrder(b.id);
      }
    }
    found.sort(
      (a, b) => compare(a, b) * (args.descending ? -1 : 1) || a.id - b.id,
    );
    return { ids: found.map((card) => card.id), total: found.length };
  }

  function tagCounts(ids: WorkId[]): TagCount[] {
    const counts = new Map<number, TagCount>();
    for (const id of ids) {
      for (const { tag } of getWorkTags(id)) {
        const previous = counts.get(tag.id);
        if (previous) previous.count++;
        else counts.set(tag.id, { tag, count: 1 });
      }
    }
    return [...counts.values()].sort(
      (a, b) => b.count - a.count || a.tag.id - b.tag.id,
    );
  }

  function facets(args: LibraryQuery): LibraryFacets {
    function group<K>(
      fields: Partial<LibraryQuery>,
      value: (card: WorkCard) => K,
    ) {
      const counts = new Map<K, number>();
      for (const card of matching({ ...args, ...fields })) {
        const key = value(card);
        counts.set(key, (counts.get(key) ?? 0) + 1);
      }
      return [...counts];
    }
    const ids = matching(args).map(({ id }) => id);
    return {
      total: ids.length,
      formats: group({ formats: [] }, ({ format }) => format).map(
        ([format, count]) => ({ format, count }),
      ),
      statuses: group({ status: "all" }, ({ status }) => status).flatMap(
        ([status, count]) =>
          status === "ok" || status === "missing" ? [{ status, count }] : [],
      ),
      roots: group({ rootId: null }, ({ id }) => rootOf.get(id)).flatMap(
        ([rootId, count]) => (rootId === undefined ? [] : [{ rootId, count }]),
      ),
      ratings: group(
        { unrated: false, ratingMin: null, ratingMax: null },
        ({ rating }) => rating,
      ).map(([bucket, count]) => ({ bucket, count })),
      series: seriesCounts(matching({ ...args, seriesId: null })).map(
        ({ seriesId, name, workCount }) => ({
          seriesId,
          name,
          count: workCount,
        }),
      ),
      tags: tagCounts(ids)
        .filter(({ tag }) => !args.includeTags.includes(tag.id))
        .slice(0, 30),
    };
  }

  function update(ids: WorkId[]) {
    void emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: ids.length > 1000 ? [] : ids,
      removed: [],
      reset: ids.length > 1000,
    });
  }

  function cardFor(id: WorkId): WorkCard {
    const card = required(cards.get(id), "找不到示例作品");
    return {
      ...card,
      tags: getWorkTags(id)
        .slice(0, 8)
        .map(({ tag, source }) => ({
          id: tag.id,
          name: tag.name,
          namespace: tag.namespace,
          source,
        })),
    };
  }

  const workNotes = new Map<WorkId, WorkNotesDto>();

  function detail(id: WorkId): WorkDetail {
    const card = cardFor(id);
    const folderPath = ["示例分类", "样本分组 " + ((id % 12) + 1)];
    const edition: EditionDto = {
      id,
      rootId: required(rootOf.get(id), "找不到示例根目录"),
      relPath: [
        ...folderPath,
        card.title + (card.format === "folder" ? "" : "." + card.format),
      ].join("/"),
      format: card.format,
      sizeBytes: card.pageCount * 480_000,
      pageCount: card.pageCount,
      status: card.status,
      fingerprint: (Math.imul(id, 362598489) >>> 0)
        .toString(16)
        .padStart(8, "0")
        .repeat(4),
      addedAt: card.addedAt,
      missingSince: card.status === "missing" ? now : null,
    };
    return {
      card,
      editions: [edition],
      tags: getWorkTags(id).map((entry) => ({
        ...entry,
        tag: countTags([entry.tag])[0],
      })),
      series: seriesFor(id),
      folderPath,
      acquiredAt: null,
      ratingSource: sources.get(id) ?? null,
      ...workNotes.get(id),
    };
  }

  function selectedIds({ workIds }: WorksArgs) {
    if (workIds.length === 0 || workIds.length > 50_000)
      fail("invalid_argument", "批量操作须选中 1 至 50000 本作品");
    return [...new Set(workIds)].filter((id) => cards.has(id));
  }

  function rate(ids: WorkId[], rating: SetRatingArgs["rating"]) {
    if (
      rating !== null &&
      (rating < 1 || rating > 10 || !Number.isInteger(rating))
    )
      fail("invalid_argument", "评分须为 1 至 10 的整数");
    for (const id of ids) {
      const card = required(cards.get(id), "找不到示例作品");
      card.rating = rating;
      if (rating === null) sources.delete(id);
      else sources.set(id, "manual");
    }
    update(ids);
  }

  function findOrCreateTag({ namespace, name }: Omit<AddTagArgs, "workId">) {
    const normal = normalizeTag(name);
    if (!normal) fail("invalid_argument", "标签名称不能为空");
    let tag = [...tags.values()].find(
      (tag) => tag.namespace === namespace && normalizeTag(tag.name) === normal,
    );
    if (!tag) {
      do {
        tagId += 1;
      } while (tags.has(tagId));
      tag = { id: tagId, namespace, name: name.trim(), workCount: 0 };
      tags.set(tag.id, tag);
    }
    return tag;
  }

  function addTag(ids: WorkId[], args: Omit<AddTagArgs, "workId">) {
    return attachTag(ids, findOrCreateTag(args));
  }

  function attachTag(ids: WorkId[], tag: TagDto) {
    reading.changed();
    const entry = manualTag(tag);
    for (const id of ids) {
      vetoes.get(id)?.delete(tag.id);
      workTags.set(id, [
        ...getWorkTags(id).filter((old) => old.tag.id !== entry.tag.id),
        entry,
      ]);
    }
    update(ids);
    return entry;
  }

  function untag(ids: WorkId[], tagId: TagDto["id"]) {
    reading.changed();
    for (const id of ids) {
      const entries = getWorkTags(id);
      const removed = entries.find((entry) => entry.tag.id === tagId);
      if (removed) {
        reading.remove(id, tagId);
        const veto = vetoes.get(id) ?? new Set();
        veto.add(tagId);
        vetoes.set(id, veto);
      }
      workTags.set(
        id,
        entries.filter((entry) => entry.tag.id !== tagId),
      );
    }
    update(ids);
  }

  suggestionSamples.forEach((items, index) => {
    const workId = index + 1;
    if (cards.has(workId)) {
      suggestions.set(
        workId,
        items.map((item) => ({
          ...item,
          id: ++nextSuggestionId,
          origin: "filename",
        })),
      );
    }
  });

  function suggestionSummary(): SuggestionsSummaryDto {
    const byNamespace = new Map<
      TagDto["namespace"],
      SuggestionsSummaryDto["byNamespace"][number]
    >();
    let total = 0;
    for (const items of suggestions.values()) {
      for (const item of items) {
        const row = byNamespace.get(item.namespace) ?? {
          namespace: item.namespace,
          count: 0,
          high: 0,
        };
        row.count += 1;
        if (item.confidence >= highConfidence) row.high += 1;
        byNamespace.set(row.namespace, row);
        total += 1;
      }
    }
    return {
      total,
      works: suggestions.size,
      byNamespace: [...byNamespace.values()],
    };
  }

  function suggestionsChanged() {
    reading.changed();
    void emitMockEvent(EVENTS.suggestionsChanged, {
      total: suggestionSummary().total,
    });
  }

  function matchesSuggestion(
    { namespace, highOnly }: SuggestionsFilterArgs,
    item: SuggestionDto,
  ) {
    return (
      (namespace === null || namespace === item.namespace) &&
      (!highOnly || item.confidence >= highConfidence)
    );
  }

  function listSuggestions(args: SuggestionsListArgs): SuggestionsPage {
    const limit = Math.min(100, Math.max(1, args.limit));
    const works: WorkSuggestionsDto[] = [];
    for (const workId of [...suggestions.keys()].sort((a, b) => b - a)) {
      if (args.cursor !== null && workId >= args.cursor) continue;
      const items = suggestions
        .get(workId)
        ?.filter((item) => matchesSuggestion(args, item));
      if (!items?.length) continue;
      const card = required(cards.get(workId), "找不到示例作品");
      works.push({
        workId,
        title: card.title,
        coverRev: card.coverRev,
        editionId: card.primaryEditionId,
        items,
      });
      if (works.length > limit) break;
    }
    return {
      works: works.slice(0, limit),
      next: works.length > limit ? works[limit - 1].workId : null,
    };
  }

  function decideSuggestionItems(
    accept: boolean,
    matches: (item: SuggestionDto) => boolean,
  ) {
    let count = 0;
    const updated: WorkId[] = [];
    for (const [workId, items] of suggestions) {
      const decided = items.filter(matches);
      if (decided.length === 0) continue;
      const remaining = items.filter((item) => !decided.includes(item));
      if (remaining.length) suggestions.set(workId, remaining);
      else suggestions.delete(workId);
      count += decided.length;
      if (accept) {
        const entries = [...getWorkTags(workId)];
        for (const item of decided) {
          const tag = findOrCreateTag(item);
          vetoes.get(workId)?.delete(tag.id);
          if (!entries.some((entry) => entry.tag.id === tag.id))
            entries.push({
              tag,
              source: "filename",
              confidence: item.confidence,
              confirmed: true,
            });
        }
        workTags.set(workId, entries);
        updated.push(workId);
      }
    }
    if (count > 0) suggestionsChanged();
    if (updated.length > 0) update(updated);
    return count;
  }

  function startSuggestionJob() {
    if (paused || runningSuggestions || suggestionJob === undefined) return;
    runningSuggestions = true;
    void emitMockEvent(EVENTS.jobsSummary, jobs());
    schedule(() => {
      for (const [workId, items] of suggestions) {
        const next = items.flatMap((item) => {
          const alias = aliasFor(item.name);
          if (alias?.namespace === null) return [];
          return [
            {
              ...item,
              id: ++nextSuggestionId,
              namespace: alias?.namespace ?? item.namespace,
              name: alias?.name ?? item.name,
            },
          ];
        });
        if (next.length) suggestions.set(workId, next);
        else suggestions.delete(workId);
      }
      decideSuggestionItems(true, (item) =>
        settings.suggestAutoAccept.includes(item.namespace),
      );
      suggestionsChanged();
      runningSuggestions = false;
      suggestionJob = undefined;
      void emitMockEvent(EVENTS.jobsSummary, jobs());
    }, 350);
  }

  function queueSuggestionJob() {
    const id = suggestionJob ?? ++jobId;
    suggestionJob = id;
    void emitMockEvent(EVENTS.jobsSummary, jobs());
    startSuggestionJob();
    return id;
  }

  function namesOf(tag: TagDto) {
    const entries = [...aliases.values()].filter(
      (a) => a.namespace === tag.namespace && a.name === tag.name,
    );
    return {
      ipNames: null,
      aliases: entries,
      otherNames: entries.map((a) => a.pattern),
    };
  }
  function aliasFor(pattern: string) {
    return [...aliases.values()].find(
      (alias) => normalizeTag(alias.pattern) === normalizeTag(pattern),
    );
  }

  function mergeTargetName(source: TagDto) {
    const alias = aliasFor(source.name);
    if (!alias?.name || !alias.namespace) return null;
    const target = normalizeTag(alias.name);
    return (
      [...tags.values()].find(
        (tag) =>
          tag.id !== source.id &&
          tag.namespace === alias.namespace &&
          normalizeTag(tag.name) === target,
      )?.name ?? null
    );
  }

  function rememberTagName(pattern: string, target: TagDto) {
    const id = aliasFor(pattern)?.id ?? ++nextAliasId;
    aliases.set(id, {
      id,
      pattern,
      namespace: target.namespace,
      name: target.name,
    });
    queueSuggestionJob();
  }

  let tagTicket = 0;
  const candidatePages = new Map<
    number,
    {
      targets: Map<string, TagDto>;
      names: string;
      next: number | null;
      query: string;
      order: string;
    }
  >();

  function namesRevision() {
    return JSON.stringify([vocabularyRevision, ...aliases.values()]);
  }

  function candidates(args: TagsUsageArgs): TagCandidatePage {
    const { namespace, query, cursor, limit } = args;
    if (limit < 1) fail("invalid_argument", "标签分页参数无效");
    // 与宿主正式名 NFKC + 小写 + Unicode White_Space 首尾裁剪一致。
    const formalKey = (name: string) =>
      name
        .normalize("NFKC")
        .toLowerCase()
        .replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
    const folded = (name: string) =>
      formalKey(name)
        .replace(/[ァ-ヶ]/gu, (ch) =>
          String.fromCharCode(ch.charCodeAt(0) - 0x60),
        )
        .replace(/\p{White_Space}+/gu, " ");
    const exact = formalKey(query ?? "");
    const needle = folded(query ?? "");
    const terms = vocabulary().rows;
    const ticket = ++tagTicket;
    const matches = (name: string) =>
      Boolean(needle) && folded(name).includes(needle);
    const sorted = countTags([...tags.values()])
      .filter((tag) => namespace === null || tag.namespace === namespace)
      .flatMap((tag) => {
        const names = namesOf(tag);
        const originals = terms.filter((term) => term.target?.id === tag.id);
        const rawTags = originals.map((term) => term.rawTag);
        const matchedName = matches(tag.name);
        const matchedAliases = names.otherNames.filter(matches);
        const matchedRawTags = originals
          .filter(
            (term) => matches(term.rawTag) || matches(term.translation ?? ""),
          )
          .map((term) => term.rawTag);
        if (
          needle &&
          !matchedName &&
          !matchedAliases.length &&
          !matchedRawTags.length
        )
          return [];
        return [
          {
            usage: {
              tag,
              ...names,
              works: tag.workCount,
              aliasOf: mergeTargetName(tag),
            },
            rawTags,
            matchedName,
            matchedExactName: Boolean(exact) && formalKey(tag.name) === exact,
            matchedAliases,
            matchedRawTags,
            matchedTranslations: [
              ...new Set(
                originals.flatMap(({ translation }) =>
                  translation && matches(translation) ? [translation] : [],
                ),
              ),
            ].sort(),
            selection: {
              tagId: tag.id,
              namespace: tag.namespace,
              name: tag.name,
              token: "",
            },
          },
        ];
      })
      .sort(
        (a, b) =>
          Number(b.matchedExactName) - Number(a.matchedExactName) ||
          Number(b.matchedName) - Number(a.matchedName) ||
          b.usage.works - a.usage.works ||
          a.usage.tag.id - b.usage.tag.id,
      );
    const order = JSON.stringify(sorted.map(({ usage }) => usage.tag));
    const search = JSON.stringify([namespace, query]);
    const names = namesRevision();
    let start = 0;
    if (cursor !== null) {
      const previous = candidatePages.get(cursor);
      if (
        !previous?.next ||
        previous.query !== search ||
        previous.names !== names ||
        previous.order !== order
      )
        fail("conflict", "请刷新候选列表");
      start = previous.next;
    }
    const end = start + Math.min(limit, 200);
    const items = sorted.slice(start, end);
    const targets = new Map<string, TagDto>();
    items.forEach(({ usage: { tag }, selection }, index) => {
      selection.token = String(ticket) + "." + index;
      targets.set(
        selection.token,
        required(tags.get(tag.id), "找不到示例标签"),
      );
    });
    candidatePages.set(ticket, {
      targets,
      names,
      query: search,
      order,
      next: end < sorted.length ? end : null,
    });
    if (candidatePages.size > 128)
      candidatePages.delete(candidatePages.keys().next().value ?? 0);
    return { items, next: end < sorted.length ? ticket : null };
  }

  function selectedTag(selection: TagSelection) {
    const page = candidatePages.get(Number(selection.token.split(".")[0]));
    const tag = tags.get(selection.tagId);
    if (
      !tag ||
      !page ||
      page.targets.get(selection.token) !== tag ||
      tag.name !== selection.name ||
      tag.namespace !== selection.namespace ||
      page.names !== namesRevision()
    )
      fail("conflict", "请重新选择标签");
    return tag;
  }

  const deletePreviews = new Map<string, TagDeletePreview>();

  function unusedTag(selection: TagSelection) {
    const tag = selectedTag(selection);
    const ns = tag.namespace;
    const same = (name: string) =>
      normalizeTag(name) === normalizeTag(tag.name);
    const settings = reading.settings();
    if (
      countTags([tag])[0].workCount ||
      [...vetoes.values()].some((items) => items.has(tag.id)) ||
      [...suggestions.values()].some((items) =>
        items.some((item) => item.namespace === ns && same(item.name)),
      ) ||
      [...aliases.values()].some(
        (alias) =>
          same(alias.pattern) ||
          (alias.namespace === ns && same(alias.name ?? "")),
      ) ||
      vocabulary().rows.some((term) => term.target?.id === tag.id) ||
      settings.targets.some((item) => item.tag === tag.id) ||
      settings.blocks.some(
        (item) =>
          item.tag === tag.id || (item.namespace === ns && same(item.key)),
      ) ||
      ads.signatures.some((entry) => same(entry.group ?? "")) ||
      collections.some(
        (item) =>
          item.query.includeTags.includes(tag.id) ||
          item.query.excludeTags.includes(tag.id) ||
          item.tags.some((label) => label.id === tag.id),
      )
    )
      fail("conflict", "示例标签仍有引用");
    return tag;
  }

  function countTags(matches: TagDto[]) {
    const counts = new Map(matches.map((tag) => [tag.id, 0]));
    for (const id of cards.keys()) {
      for (const { tag } of getWorkTags(id)) {
        const count = counts.get(tag.id);
        if (count !== undefined) counts.set(tag.id, count + 1);
      }
    }
    return matches.map((tag) => ({
      ...tag,
      workCount: counts.get(tag.id) ?? 0,
    }));
  }

  function mergeTags(fromTagId: number, toTagId: number) {
    const from = required(tags.get(fromTagId), "找不到源标签");
    const target = required(tags.get(toTagId), "找不到目标标签");
    if (from === target) return 0;
    const changed: WorkId[] = [];
    for (const id of cards.keys()) {
      const entries = getWorkTags(id);
      const previous = entries.find((entry) => entry.tag.id === fromTagId);
      if (!previous) continue;
      const current = entries.find((entry) => entry.tag.id === toTagId);
      const priority = ["filename", "folder", "rule", "plugin", "manual"];
      const chosen =
        current &&
        priority.indexOf(current.source) >= priority.indexOf(previous.source)
          ? current
          : previous;
      workTags.set(id, [
        ...entries.filter(
          (entry) => entry.tag.id !== fromTagId && entry.tag.id !== toTagId,
        ),
        {
          ...chosen,
          tag: target,
          confirmed: previous.confirmed || (current?.confirmed ?? false),
        },
      ]);
      changed.push(id);
    }
    tags.delete(fromTagId);
    rememberTagName(from.name, target);
    update(changed);
    return changed.length;
  }

  const reading = createReadingMock({
    local: () => localImport,
    tags,
    pending: suggestions,
    vetoes,
    fail,
    formal: (id) => {
      required(cards.get(id), "找不到示例作品");
      return getWorkTags(id);
    },
    add: (id, name, automatic) => {
      const tag = findOrCreateTag({ namespace: "content", name });
      const entry = manualTag(tag);
      if (automatic) entry.source = "rule";
      workTags.set(id, [...getWorkTags(id), entry]);
      return tag.id;
    },
    updated: (id) => {
      update(id === undefined ? [...cards.keys()] : [id]);
      suggestionsChanged();
    },
  });
  let automaticallyChecked = false;
  return (name, payload) => {
    const args: unknown =
      payload && "args" in payload ? payload.args : undefined;
    switch (name) {
      case "reading_tags_get":
        return reading.get((args as WorkArgs).workId);
      case "reading_tags_submit":
        return reading.submit(args as ReadingSubmitArgs);
      case "reading_tags_management":
        return reading.settings();
      case "reading_tags_configure":
        return reading.configure(args as ReadingConfigureArgs);
      case "libraries_list":
        return {
          revision: "1",
          context: sampleLibrary,
          startup: "last",
          lastUid: sampleLibrary.libraryUid,
          libraries: [
            {
              libraryUid: sampleLibrary.libraryUid,
              dataGeneration: "1",
              appearance: {
                displayName: "默认资料库",
                preset: "doujin",
                icon: "book",
                theme: null,
              },
              order: 0,
              workCount: String(count),
              offline: false,
              unavailable: null,
            },
          ],
        } satisfies DesktopLibraries;
      case "partition_status":
        return null;
      case "window_bootstrap":
        return sampleDesktop;
      case "app_update_check_automatic":
      case "app_update_check":
        if (name === "app_update_check_automatic") {
          if (automaticallyChecked) return null;
          automaticallyChecked = true;
        }
        return {
          status: "up_to_date",
          currentVersion: __APP_VERSION__,
          installMode: "portable",
          version: null,
          date: null,
          body: null,
        };
      case "app_update_install":
        return null;
      case "app_info":
        return {
          version: __APP_VERSION__,
          installMode: "portable",
          dataDir: mockDataDir,
          library: null,
          libraryReadable: false,
          schemaVersion: 1,
          services: { state: "ready", error: null },
        } satisfies AppInfo;
      case "plugin:dialog|open":
        return "Z:/示例新增目录";
      case "app_log":
      case "app_open_logs":
      case "app_open_data_dir":
      case "app_window_close":
      case "plugin:window|is_maximized":
        return false;
      case "plugin:window|minimize":
      case "plugin:window|toggle_maximize":
      case "app_window_decorations":
      case "window_set_fullscreen":
        return null;
      case "sync_caption":
        return (
          !!payload &&
          "backdrop" in payload &&
          (payload.backdrop === "acrylic" || payload.backdrop === "mica")
        );
      case "window_is_fullscreen":
        return false;
      case "roots_list":
        return [...roots.values()].map((root) => ({ ...root }));
      case "roots_add": {
        const { path } = args as AddRootArgs;
        const normalized = mockAbsolutePath(path);
        if (pathsOverlap(normalized, mockDataDir))
          fail("path_not_allowed", "该路径与数据目录重叠");
        for (const root of roots.values()) {
          const other = root.lastKnownPath;
          if (normalized.toLowerCase() === other.toLowerCase())
            fail("already_exists", "该根目录已存在");
          if (pathsOverlap(normalized, other)) {
            fail("path_not_allowed", "该路径与现有根目录重叠");
          }
        }
        const root = newRoot(normalized);
        startScan({ rootId: root.id, mode: "full" });
        return { ...root, indexCopy: null };
      }
      case "roots_restore_index":
        return startScan({
          rootId: (args as RemoveRootArgs).rootId,
          mode: "full",
        });
      case "roots_prune_missing":
      case "roots_remove": {
        const prune = name === "roots_prune_missing";
        const { rootId } = args as PruneMissingArgs | RemoveRootArgs;
        let removed = 0;
        if (!prune) {
          const root = rootId === null ? undefined : roots.get(rootId);
          roots.delete(required(root, "找不到示例根目录").id);
        }
        const previousSuggestionWorks = suggestions.size;
        for (const [id, root] of rootOf) {
          if (rootId !== null && root !== rootId) continue;
          if (prune) {
            if (cards.get(id)?.status !== "missing") continue;
            const info = required(roots.get(root), "找不到示例根目录");
            info.editionCount--;
            info.missingCount--;
            removed++;
          }
          cards.delete(id);
          favorites = favorites.filter((f) => f.workId !== id);
          coverQueue.delete(id);
          rootOf.delete(id);
          workTags.delete(id);
          sources.delete(id);
          vetoes.delete(id);
          suggestions.delete(id);
        }
        if (prune && !removed) return { editionsRemoved: 0, worksRemoved: 0 };
        if (!prune && rootId !== null) scans.get(rootId)?.();
        if (prune || suggestions.size !== previousSuggestionWorks)
          suggestionsChanged();
        void emitMockEvent(EVENTS.libraryChanged, {
          added: [],
          updated: [],
          removed: [],
          reset: true,
        });
        return prune
          ? { editionsRemoved: removed, worksRemoved: removed }
          : null;
      }
      case "roots_rescan":
        return startScan(args as RescanArgs);
      case "volumes_list":
        return [...roots.values()].map((root): VolumeDto => ({
          id: root.volumeId,
          serialHex: root.volumeId.toString(16).padStart(8, "0"),
          label: root.displayName,
          mountPath: root.path?.match(/^(?:[a-z]:)?\//iu)?.[0] ?? null,
          online: root.online,
          busType: "virtual",
          seekPenalty: null,
        }));
      case "collections_list":
        return collections.map((item) => {
          const valid = (id: number) => tags.has(id);
          const current = {
            ...item.query,
            includeTags: item.query.includeTags.filter(valid),
            excludeTags: item.query.excludeTags.filter(valid),
          };
          return {
            ...item,
            query: current,
            count: query(current).total,
            tags: item.tags.filter((t) => valid(t.id)),
            missingTags: item.tags
              .filter((t) => !valid(t.id))
              .map((t) => t.name),
          };
        });
      case "collections_create": {
        const input = args as CollectionCreateArgs;
        if (collections.some((row) => row.name === input.name))
          fail("conflict", "合集名称已存在");
        const id = nextCollectionId++;
        collections.push({
          id,
          name: input.name,
          ...collectionData(input.query),
        });
        return { id };
      }
      case "collections_update":
      case "collections_delete":
      case "collections_move": {
        const { id } = args as CollectionArgs;
        const index = collections.findIndex((row) => row.id === id);
        const row = collections[index] ?? fail("not_found", "合集不存在");
        if (name === "collections_update") {
          const input = args as CollectionUpdateArgs;
          if (
            collections.some(
              (entry) => entry.id !== id && entry.name === input.name,
            )
          )
            fail("conflict", "合集名称已存在");
          if (input.name) row.name = input.name;
          if (input.query) Object.assign(row, collectionData(input.query));
        } else {
          collections.splice(index, 1);
          if (name === "collections_move")
            collections.splice((args as CollectionMoveArgs).position, 0, row);
        }
        return;
      }
      case "library_query":
        return query(args as LibraryQuery);
      case "library_facets":
        return facets(args as LibraryQuery);
      case "text_gloss": {
        const { texts } = args as TextGlossArgs;
        if (texts.length > 500)
          fail("invalid_argument", "每次最多请求 500 条注音");
        const words = new Map([
          ["サンプル", "sample"],
          ["カリカリ", "crisp"],
          ["メイド", "maid"],
          ["コーヒー", "coffee"],
        ]);
        return texts.map((title) =>
          title
            .split(/([ァ-ヺーヽヾｦ-ﾟ]+)/u)
            .filter(Boolean)
            .map((text) => ({
              text,
              gloss: words.get(text.normalize("NFKC")) ?? null,
            })),
        );
      }
      case "library_cards": {
        const { ids } = args as CardsArgs;
        if (ids.length > 200)
          fail("invalid_argument", "每批最多读取 200 张卡片");
        return ids.filter((id) => cards.has(id)).map(cardFor);
      }
      case "work_get":
        return detail((args as WorkArgs).workId);
      case "work_set_notes": {
        const { workId, notes } = args as SetNotesArgs;
        required(cards.get(workId), "找不到示例作品");
        // Rust 的 trim 使用 Unicode White_Space，和 JavaScript 的 trim 不完全相同。
        const text =
          notes !== null && !/^\p{White_Space}*$/u.test(notes)
            ? notes.replace(/\r\n?/g, "\n")
            : null;
        if (text && Array.from(text).length > 20_000)
          fail("invalid_argument", "感想笔记最多 20,000 字");
        const saved = { notes: text, notesUpdatedAt: text ? Date.now() : null };
        workNotes.set(workId, saved);
        update([workId]);
        return saved;
      }
      case "series_list": {
        const { query, limit } = args as SeriesListArgs;
        return seriesCounts(cards.values())
          .filter((item) =>
            searchFold(item.name).includes(searchFold(query?.trim() ?? "")),
          )
          .slice(0, Math.min(200, Math.max(1, limit ?? 20)));
      }
      case "work_set_series": {
        const { workId, name, ordinal } = args as WorkSetSeriesArgs;
        required(cards.get(workId), "找不到示例作品");
        saveSeries([workId], name, ordinal, false, false);
        return seriesFor(workId).at(-1);
      }
      case "work_remove_series": {
        const { workId, seriesId } = args as WorkRemoveSeriesArgs;
        required(cards.get(workId), "找不到示例作品");
        memberships.set(
          workId,
          seriesFor(workId).filter((item) => item.seriesId !== seriesId),
        );
        update([workId]);
        return null;
      }
      case "works_add_series": {
        const batch = args as WorksSeriesArgs;
        return saveSeries(
          selectedIds(batch),
          batch.name,
          null,
          true,
          batch.autoOrdinal,
        );
      }
      case "work_set_rating": {
        const { workId, rating } = args as SetRatingArgs;
        rate([workId], rating);
        return null;
      }
      case "tags_candidates":
        return candidates(args as TagsUsageArgs);
      case "tags_delete_preview": {
        const selection = args as TagSelection;
        const tag = unusedTag(selection);
        for (const [key, old] of deletePreviews)
          if (old.selection.tagId === tag.id) deletePreviews.delete(key);
        const token = "delete-" + ++tagTicket;
        deletePreviews.set(token, { selection: { ...selection }, token });
        return { selection, token };
      }
      case "tags_delete": {
        const { selection, token, confirmed } = args as TagDeleteArgs;
        const preview = deletePreviews.get(token);
        deletePreviews.delete(token);
        if (
          !preview ||
          confirmed !== true ||
          preview.selection.token !== selection.token ||
          preview.selection.tagId !== selection.tagId ||
          preview.selection.namespace !== selection.namespace ||
          preview.selection.name !== selection.name
        )
          fail("conflict", "预检已过期");
        const tag = unusedTag(selection);
        tags.delete(tag.id);
        reading.changed();
        void emitMockEvent(EVENTS.libraryChanged, {
          added: [],
          updated: [],
          removed: [],
          reset: true,
        });
        return null;
      }
      case "work_add_existing_tag":
      case "works_add_existing_tag": {
        const request = args as AddExistingTagArgs | WorksExistingTagArgs;
        const tag = selectedTag(request.selection);
        const workIds =
          "workId" in request ? [request.workId] : request.workIds;
        const ids = selectedIds({ workIds });
        if (ids.length !== new Set(workIds).size)
          fail("conflict", "请选择仍存在的作品");
        attachTag(ids, tag);
        for (const id of ids) {
          const left = suggestions
            .get(id)
            ?.filter(
              (item) =>
                item.namespace !== tag.namespace ||
                normalizeTag(item.name) !== normalizeTag(tag.name),
            );
          if (left?.length) suggestions.set(id, left);
          else suggestions.delete(id);
        }
        suggestionsChanged();
        const result = countTags([tag])[0];
        return name === "work_add_existing_tag" ? manualTag(result) : result;
      }
      case "work_add_tag": {
        const { workId, ...tag } = args as AddTagArgs;
        required(cards.get(workId), "找不到示例作品");
        return addTag([workId], tag);
      }
      case "work_remove_tag": {
        const { workId, tagId } = args as RemoveTagArgs;
        required(cards.get(workId), "找不到示例作品");
        untag([workId], tagId);
        return null;
      }
      case "works_tag_counts":
        return tagCounts(selectedIds(args as WorksArgs));
      case "works_add_tag": {
        const batch = args as WorksTagArgs;
        return addTag(selectedIds(batch), batch).tag;
      }
      case "works_remove_tag": {
        const batch = args as WorksUntagArgs;
        untag(selectedIds(batch), batch.tagId);
        return null;
      }
      case "works_set_rating": {
        const batch = args as WorksRatingArgs;
        rate(selectedIds(batch), batch.rating);
        return null;
      }
      case "search_assist": {
        const { text, limit } = args as SearchAssistArgs;
        const token = (text.split(/\s/u).at(-1) ?? "")
          .replace(/^-/u, "")
          .replaceAll('"', "");
        const parts = token.split(/[:：]/u);
        const ns = parts.length > 1 ? searchFold(parts.shift() ?? "") : "";
        const term = searchFold(parts.join(":"));
        const suggestions = countTags([...tags.values()]).flatMap((tag) => {
          if (ns && ns !== "tag" && tag.namespace !== ns) return [];
          const matchedAlias = searchFold(tag.name).includes(term)
            ? null
            : namesOf(tag).otherNames.find((n) => searchFold(n).includes(term));
          return matchedAlias === undefined
            ? []
            : [{ tag, matchedAlias, workCount: tag.workCount }];
        });
        return {
          suggestions: suggestions.slice(0, limit),
          related: suggestions
            .filter((s) => s.matchedAlias)
            .map((s) => s.tag.name),
        };
      }
      case "tags_list": {
        const { namespace, prefix, limit } = args as TagsListArgs;
        const start = normalizeTag(prefix ?? "");
        const matches = [...tags.values()]
          .filter(
            (tag) =>
              (namespace === null || tag.namespace === namespace) &&
              normalizeTag(tag.name).startsWith(start),
          )
          .sort((left, right) => {
            const a = normalizeTag(left.name);
            const b = normalizeTag(right.name);
            if (a === b) return left.id - right.id;
            return a < b ? -1 : 1;
          })
          .slice(0, limit);
        return countTags(matches);
      }

      case "metadata_refs_list":
        return refs.get((args as WorkArgs).workId) ?? [];
      case "metadata_search": {
        const { providers, query } = args as MetadataSearchArgs;
        if (!online.enabled && providers.some((id) => id !== pack.id))
          return fail("online_disabled", "在线标签已关闭");
        return {
          errors: [],
          candidates: plugins.plugins
            .filter(
              (p) => providers.includes(p.id) && p.enabled && p.supportsSearch,
            )
            .map((p) => ({
              provider: p.id,
              title: query,
              externalId: "123",
              extraJson: p.id === "eh" ? '{"token":"abcde00001"}' : null,
              titleJpn: null,
              category: null,
              pageCount: 12,
              language: null,
              postedAt: null,
              tagsPreview: [],
              pageMatch: "exact",
              relatedProviders: [],
            })),
        };
      }
      case "metadata_preview": {
        const { workId, provider, externalId, extraJson, directInput } =
          args as MetadataPreviewArgs;
        if (!online.enabled && provider !== pack.id)
          return fail("online_disabled", "在线标签已关闭");
        const blocked = artistBlocked();
        const pending = suggestions
          .get(workId)
          ?.some((t) => t.name === "合成作者");
        return {
          provider,
          externalId: externalId ?? directInput?.match(/\d+/)?.[0] ?? "123",
          extraJson,
          title: "合成作品",
          titleJpn: null,
          category: null,
          pageCount: 12,
          tags: [
            {
              provider,
              rawTag: "artist:合成作者",
              namespace: "author",
              name: "合成作者",
              status: blocked ? "skipped" : pending ? "pending" : "new",
              reason: blocked ? "不导入" : "",
              defaultSelected: !blocked && !pending,
              onlineAlias: null,
            },
          ],
        };
      }
      case "metadata_apply": {
        const { workId, provider, externalId, extraJson, tags } =
          args as MetadataApplyArgs;
        const items = suggestions.get(workId) ?? [];
        const added =
          !artistBlocked() &&
          tags.some((t) => t.rawTag === "artist:合成作者") &&
          !items.some((t) => t.name === "合成作者");
        if (added)
          suggestions.set(workId, [
            ...items,
            {
              id: ++nextSuggestionId,
              origin: "online",
              namespace: "author",
              name: "合成作者",
              confidence: 0.9,
              sourceProvider: provider,
            },
          ]);
        refs.set(workId, [
          { provider, externalId, extraJson, fetchedAt: Date.now() },
          ...(refs.get(workId) ?? []).filter(
            (r) => r.externalId !== externalId || r.provider !== provider,
          ),
        ]);
        return {
          addedSuggestions: Number(added),
          autoAccepted: 0,
          skipped: tags.length - Number(added),
        };
      }
      case "gallery_search":
        if (
          !online.enabled ||
          !plugins.plugins.some((p) => p.id === "eh" && p.enabled)
        )
          return fail("online_disabled", "在线标签已关闭");
        return [
          {
            title: (args as GallerySearchArgs).query,
            gid: 4000000001,
            token: "abcde00001",
            pages: 12,
            language: "合成语言",
            uploaded: "2030-01-01",
          },
        ];
      case "gallery_fetch": {
        if (
          !online.enabled ||
          !plugins.plugins.some((p) => p.id === "eh" && p.enabled)
        )
          return fail("online_disabled", "在线标签已关闭");
        const { workId, link } = args as GalleryFetchArgs;
        if (link === null && !galleries.has(workId)) return false;
        if (
          link !== null &&
          !/^https:\/\/(e-hentai|exhentai)\.org\/g\/\d+\/[a-f0-9]{10}\/?$/i.test(
            link,
          )
        )
          return fail("invalid_argument", "画廊链接无效");
        galleries.add(workId);
        const items = suggestions.get(workId) ?? [];
        if (!items.some((i) => i.origin === "online"))
          suggestions.set(workId, [
            ...items,
            {
              id: ++nextSuggestionId,
              origin: "online",
              name: "合成作者",
              namespace: "author",
              confidence: 0.9,
            },
          ]);
        return true;
      }
      case "gloss_settings_get":
        return glossSettings;
      case "gloss_settings_set":
        glossSettings = args as GlossSettings;
        return glossSettings;
      case "gloss_cache_clear":
        return null;
      case "backup_settings":
        return backup;
      case "backup_configure":
        backup = args as BackupSettings;
        return backup;
      case "backup_create":
        return { path: backup.directory + "/sample-manual.bzbak", bytes: 4096 };
      case "backup_preview":
        return {
          createdAt: new Date().toISOString(),
          version: __APP_VERSION__,
          works: count,
          token: "preview",
        };
      case "backup_restore":
      case "backup_preferences":
        return null;
      case "backup_startup":
        return { failed: false, preferences: null };
      case "offline_packs_list":
        return [pack];
      case "offline_packs_import":
        pack = {
          ...emptyPack,
          installed: true,
          version: "v1",
          itemCount: 2,
          bytes: 20480,
          importedAt: Date.now(),
          sourceFormat: "json",
        };
        return pack;
      case "offline_packs_uninstall":
        pack = emptyPack;
        return pack;
      case "plugins_list":
        return { ...plugins, onlineEnabled: online.enabled };
      case "plugins_set_config": {
        const { sources, timeoutSecs, proxyUrl } = args as PluginsSetConfigArgs;
        const remaining = new Map(plugins.plugins.map((p) => [p.id, p]));
        const ordered = sources.flatMap((s) => {
          const p = remaining.get(s.id);
          remaining.delete(s.id);
          return p ? [{ ...p, enabled: s.enabled }] : [];
        });
        plugins = {
          onlineEnabled: online.enabled,
          timeoutSecs,
          proxyUrl,
          plugins: [...ordered, ...remaining.values()],
        };
        return plugins;
      }
      case "local_import_status":
        return {
          ...localImport,
          revision: vocabularyRevision,
          cancellableBatchIds: [],
        };
      case "local_vocabulary":
        return vocabulary();
      case "local_import_save": {
        reading.changed();
        const { enabled, onScan, rules, confirmAuto } =
          args as LocalImportSettings;
        localImport = {
          ...localImport,
          enabled,
          onScan,
          rules,
          autoConfirmed: localImport.autoConfirmed || confirmAuto,
        };
        return localImport;
      }
      case "local_mapping_list":
        return [...localMappings.values()];
      case "local_mapping_save": {
        const { changes, revision } = args as LocalMappingSave;
        if (revision !== undefined && revision !== vocabularyRevision)
          fail("conflict", "规则已变化，请重新检查");
        for (const m of changes) {
          const previous = localMappings.get(m.rawTag);
          if (m.action === "map" && previous?.action === "block")
            fail("conflict", "请先取消屏蔽");
          if (m.action === "clear") {
            if (previous?.action === "block" && previous.name)
              localMappings.set(m.rawTag, { ...previous, action: "map" });
            else localMappings.delete(m.rawTag);
          } else if (m.action === "block" && previous)
            localMappings.set(m.rawTag, { ...previous, action: "block" });
          else localMappings.set(m.rawTag, m);
        }
        vocabularyRevision++;
        return [...localMappings.values()];
      }
      case "local_import_folders":
        return ["示例目录", "示例目录/第二辑"];
      case "local_import_discover":
      case "local_import_recalculate": {
        const selection =
          (args as LocalImportRecalculate).selection ??
          (args as LocalImportSelection);
        const ids = selection.workIds.length
          ? selection.workIds
          : [...cards.keys()].filter(
              (id) => !selection.rootId || rootOf.get(id) === selection.rootId,
            );
        const validWorks = Math.ceil(ids.length * 0.7);
        const abnormal = ids.length > 5 ? 1 : 0;
        const words = [
          ["artist:azure", "青蓝", "author"],
          ["group:crescent", "新月", "circle"],
          ["language:chinese", "中文", "language"],
          ["parody:starry night", "星夜", "ip"],
          ["character:moon", "月", "character"],
          ["summer", "summer", ""],
          ["other:full color", "全彩", "content"],
          ["other:adventure", "冒险", "content"],
        ];
        const works = ids.slice(0, Math.min(validWorks, 30)).map((id, i) => ({
          workId: id,
          title: "合成作品 " + id,
          editions: [
            { editionId: id, source: "comic_info", status: "ok", reason: "" },
          ],
          tags: words
            .slice(0, i === 0 ? 8 : 3 + (i % 6))
            .map(([rawTag, name, ns]) => {
              const mapped = localMappings.get(rawTag);
              const namespace = mapped?.namespace ?? ns;
              const blocked = mapped?.action === "block";
              const action = selection.excludedRawTags.includes(rawTag)
                ? "excluded"
                : blocked
                  ? "blocked"
                  : namespace
                    ? "pending"
                    : "skipped";
              return {
                name: mapped?.name ?? name,
                namespace,
                rawTag,
                action,
                reason: blocked
                  ? "blocked"
                  : namespace
                    ? ""
                    : "unknown_namespace",
              };
            }),
        }));
        const tags = works.flatMap((w) => w.tags);
        return {
          sample: {
            token: "synthetic",
            total: ids.length,
            works,
            counts: {
              checked: works.length,
              valid: works.length,
              existing: 0,
              added: 0,
              blocked: tags.filter((t) => t.action === "blocked").length,
              pending: tags.filter((t) => t.action === "pending").length,
              conflicts: 0,
              failed: 0,
              skipped: 0,
            },
          },
          validWorks,
          abnormal,
          missing: ids.length - validWorks - abnormal,
          skipped: 0,
          issues: abnormal
            ? [
                {
                  workId: ids.at(-1)!,
                  title: "示例异常作品",
                  tags: [],
                  editions: [
                    {
                      editionId: 1,
                      source: "comic_info",
                      status: "failed",
                      reason: "invalid_metadata",
                    },
                  ],
                },
              ]
            : [],
        } satisfies LocalImportDiscovery;
      }
      case "local_import_execute":
        return { batchId: 1 };
      case "local_import_preview":
        return {
          token: "empty",
          total: 0,
          works: [],
          counts: {
            checked: 0,
            valid: 0,
            existing: 0,
            blocked: 0,
            pending: 0,
            added: 0,
            conflicts: 0,
            failed: 0,
            skipped: 0,
          },
        };
      case "online_settings_get":
        return online;
      case "online_settings_set":
        online = args as OnlineSettings;
        return online;
      case "ehtag_status":
        return status;
      case "ehtag_update":
        if (!online.enabled) return fail("online_disabled", "在线标签已关闭");
        status = { version: "6", downloadedAt: Date.now(), failed: false };
        return status;
      case "online_tags_map_list": {
        const { search, unmapped } = args as OnlineListArgs;
        if (search)
          return status.version
            ? ["synthetic blue", "synthetic green"]
                .filter(
                  (raw) =>
                    raw.includes(search) &&
                    !mappings.some((m) => m.raw === raw),
                )
                .map(
                  (raw) =>
                    ({
                      namespace: "artist",
                      raw,
                      zh: "合成译名",
                      encounters: 0,
                      target: null,
                      pref: null,
                    }) satisfies OnlineTag,
                )
            : [];
        return mappings
          .filter((m) => !unmapped || (!m.target && m.pref !== "skip"))
          .map((m) => ({ ...m, target: m.pref === "skip" ? null : m.target }));
      }
      case "online_tags_map_set": {
        const a = args as OnlineMapArgs;
        const namespace = a.namespace.trim();
        const raw = a.raw.trim();
        let row = mappings.find(
          (m) => m.raw === raw && m.namespace === namespace,
        );
        if (!row) {
          row = {
            namespace,
            raw,
            zh: "合成译名",
            encounters: 0,
            target: null,
            pref: null,
          };
          mappings.push(row);
        }
        if (a.action === "map" && a.target) {
          row.target = findOrCreateTag({
            namespace: a.namespaceOverride ?? "author",
            name: a.target,
          });
          const id = aliasFor(raw)?.id ?? ++nextAliasId;
          aliases.set(id, {
            id,
            pattern: raw,
            namespace: row.target.namespace,
            name: row.target.name,
          });
          if (row.pref === "skip") row.pref = null;
        } else if (a.action !== "add")
          row.pref = a.action === "clear" ? null : a.action;
        return;
      }
      case "tag_aliases_list":
        return [...aliases.values()];
      case "tag_aliases_upsert": {
        const { id, pattern, namespace, name } = args as TagAliasUpsertArgs;
        const existing = aliasFor(pattern);
        const owner = [...tags.values()].find(
          (tag) =>
            tag.namespace === namespace &&
            normalizeTag(tag.name) === normalizeTag(pattern) &&
            tag.name !== name,
        );
        if (owner || (existing?.name && existing.id !== id))
          fail(
            "conflict",
            "『" +
              pattern +
              "』已经是『" +
              (owner?.name ?? existing?.name) +
              "』的名字",
          );
        if (existing && existing.id !== id)
          fail("conflict", "这个写法已经有模糊关键词了");
        const alias = { id: id ?? ++nextAliasId, pattern, namespace, name };
        aliases.set(alias.id, alias);
        queueSuggestionJob();
        return alias;
      }
      case "tag_aliases_delete": {
        aliases.delete((args as TagAliasDeleteArgs).id);
        queueSuggestionJob();
        return null;
      }
      case "tags_usage": {
        const { namespace, query, cursor, limit } = args as TagsUsageArgs;
        const search = normalizeTag(query ?? "");
        const sorted = countTags(
          [...tags.values()].filter(
            (tag) =>
              (namespace === null || tag.namespace === namespace) &&
              [tag.name, ...namesOf(tag).otherNames].some((n) =>
                normalizeTag(n).includes(search),
              ),
          ),
        ).sort((a, b) => b.workCount - a.workCount || a.id - b.id);
        const start = cursor ?? 0;
        const end = start + Math.min(200, limit);
        return {
          items: sorted.slice(start, end).map((tag) => {
            return {
              tag,
              ...namesOf(tag),
              works: tag.workCount,
              aliasOf: mergeTargetName(tag),
            };
          }),
          next: sorted.length > end ? end : null,
        } satisfies TagUsagePage;
      }
      case "tags_merge": {
        const { fromTagId, toTagId } = args as TagsMergeArgs;
        return mergeTags(fromTagId, toTagId);
      }
      case "tags_change":
      case "tags_rename": {
        const change =
          name === "tags_change" ? (args as TagsChangeArgs) : undefined;
        const { tagId, name: nextName } = args as TagsRenameArgs;
        const tag = required(tags.get(tagId), "找不到示例标签");
        const target = [...tags.values()].find(
          (other) =>
            other.id !== tagId &&
            other.namespace === (change?.namespace ?? tag.namespace) &&
            normalizeTag(other.name) === normalizeTag(nextName),
        );
        let impact: TagsChange | undefined;
        if (change) {
          const token = JSON.stringify([
            tag.id,
            tag.name,
            tag.namespace,
            target?.id,
            change.namespace,
            nextName,
            vocabularyRevision,
          ]);
          const rawTags = vocabulary()
            .rows.filter((r) => r.target?.id === tag.id)
            .map((r) => r.rawTag);
          impact = {
            tag: countTags([tag])[0],
            conflict: target ? countTags([target])[0] : null,
            rawTags,
            uncertain: [],
            cancellableBatchIds: [],
            token,
          };
          if (
            change.libraryUid !== localImport.libraryUid ||
            change.oldName !== tag.name ||
            change.oldNamespace !== tag.namespace ||
            (change.token !== null && change.token !== token)
          )
            fail("conflict", "标签已变化，请重试");
          if (change.token === null) return impact;
          for (const raw of rawTags) {
            const rule = localMappings.get(raw);
            if (rule?.name)
              localMappings.set(raw, {
                ...rule,
                name: nextName,
                namespace: change.namespace,
              });
            if (knownNames.has(raw)) knownNames.set(raw, target?.id ?? tag.id);
          }
          vocabularyRevision++;
        }
        if (target) {
          mergeTags(tagId, target.id);
          return impact ? { ...impact, tag: target } : target;
        }
        const old = tag.name;
        const oldNamespace = tag.namespace;
        tag.namespace = change?.namespace ?? oldNamespace;
        tag.name = nextName.trim();
        for (const alias of aliases.values()) {
          if (alias.namespace === oldNamespace && alias.name === old) {
            alias.namespace = tag.namespace;
            if (normalizeTag(alias.pattern) === normalizeTag(tag.name))
              aliases.delete(alias.id);
            else alias.name = tag.name;
          }
        }
        rememberTagName(old, tag);
        update(
          [...cards.keys()].filter((id) =>
            getWorkTags(id).some((entry) => entry.tag.id === tagId),
          ),
        );
        return impact ? { ...impact, tag } : tag;
      }
      case "folders_list": {
        const { rootId, parent } = args as FoldersArgs;
        const root = required(roots.get(rootId), "找不到示例根目录");
        if (parent !== null) return [];
        const relPath = "C199";
        return [
          {
            rootId,
            relPath,
            name: relPath,
            kind: "category",
            bookCount: root.editionCount,
            hasChildren: false,
            rule: folderRules.get(rootId + ":" + relPath) ?? null,
            suggested: { meaning: "event", value: null, source: "suggested" },
          },
        ] satisfies FolderNodeDto[];
      }
      case "folder_rule_set": {
        const { rootId, relPath, meaning, value } = args as FolderRuleArgs;
        required(roots.get(rootId), "找不到示例根目录");
        folderRules.set(rootId + ":" + relPath, {
          meaning,
          value,
          source: "manual",
        });
        return ++jobId;
      }
      case "edition_trash": {
        const { editionId } = args as EditionArgs;
        const card = required(cards.get(editionId), "找不到示例版本");
        cards.delete(card.id);
        void emitMockEvent(EVENTS.libraryChanged, {
          added: [],
          updated: [],
          removed: [card.id],
          reset: false,
        });
        return null;
      }
      case "edition_open":
      case "edition_preview":
      case "edition_reveal": {
        const { editionId } = args as EditionArgs;
        const card = required(cards.get(editionId), "找不到示例版本");
        if (card.status === "offline") fail("library_offline", "请接上硬盘");
        if (card.status === "missing") fail("not_found", "找不到示例版本");
        if (name === "edition_reveal") return null;
        if (card.status === "unreadable")
          fail("corrupt_file", "无法读取示例版本");
        return {
          editionId,
          pageCount: card.pageCount,
          workId: card.id,
          startPage: card.progressPage ?? 0,
          rev: "1",
        } satisfies OpenEditionResult;
      }
      case "progress_set": {
        const { editionId, page } = args as ProgressArgs;
        const card = required(cards.get(editionId), "找不到示例版本");
        if (!Number.isInteger(page) || page < 0 || page >= card.pageCount)
          fail("invalid_argument", "页码超出范围");
        card.progressPage = page;
        card.lastReadAt = Date.now();
        update([editionId]);
        return null;
      }
      case "favorites_list": {
        const { offset, limit } = args as FavoritesListArgs;
        return {
          total: favorites.length,
          items: favorites.slice(offset, offset + limit),
        };
      }
      case "favorites_open": {
        const f = favorites.find((f) => f.id === (args as FavoriteArgs).id);
        return f?.available ? { editionId: f.editionId, page: f.page } : null;
      }
      case "favorites_of_edition":
        return favorites
          .filter((f) => f.editionId === (args as EditionArgs).editionId)
          .map(({ id, page }) => ({ id, page }))
          .sort((a, b) => a.page - b.page);
      case "favorites_remove": {
        const i = favorites.findIndex(
          (f) => f.id === (args as FavoriteArgs).id,
        );
        if (i >= 0) {
          favorites.splice(i, 1);
          favoritesChanged();
        }
        return null;
      }
      case "favorites_add": {
        const { editionId, page } = args as ProgressArgs;
        const card = required(cards.get(editionId), "找不到示例版本");
        if (page < 0 || page >= card.pageCount)
          fail("invalid_argument", "页码超出范围");
        const existing = favorites.find(
          (f) => f.workId === card.id && f.page === page,
        );
        if (existing) return existing;
        const item = {
          id: ++nextFavorite,
          workId: card.id,
          workTitle: card.title,
          editionId,
          page,
          pageName: `${page + 1}.jpg`,
          createdAt: Date.now(),
          available: card.status === "ok",
        };
        favorites.unshift(item);
        favoritesChanged();
        return item;
      }
      case "history_list":
        return { entries: history, next: null } satisfies HistoryPage;
      case "history_delete": {
        const { sessionIds } = args as HistoryDeleteArgs;
        history = history.filter(
          (entry) => !sessionIds.includes(entry.sessionId),
        );
        return null;
      }
      case "history_clear":
        history = [];
        return null;
      case "suggestions_summary":
        return suggestionSummary();
      case "suggestions_list":
        return listSuggestions(args as SuggestionsListArgs);
      case "suggestions_for_work":
        return suggestions.get((args as WorkArgs).workId) ?? [];
      case "suggestions_accept_non_local":
      case "suggestions_accept":
      case "suggestions_reject": {
        const ids = new Set((args as SuggestionIdsArgs).ids);
        return decideSuggestionItems(
          name !== "suggestions_reject",
          (item) =>
            ids.has(item.id) &&
            (name !== "suggestions_accept_non_local" ||
              item.origin !== "local"),
        );
      }
      case "suggestions_accept_where":
        return decideSuggestionItems(true, (item) =>
          matchesSuggestion(args as SuggestionsFilterArgs, item),
        );
      case "suggestions_rebuild":
        return queueSuggestionJob();
      case "ads_removal_preview": {
        const { editionId } = args as EditionArgs;
        const card = required(cards.get(editionId), "找不到示例版本");
        return {
          editionId,
          path:
            "示例资料库/版本" +
            editionId +
            (card.format === "folder" ? "" : "." + card.format),
          folder: card.format === "folder",
          pages: adPages.get(editionId) ?? [],
          revision: "mock",
        };
      }
      case "ads_remove_pages": {
        const { editionId } = args as EditionArgs;
        const count = adPages.get(editionId)?.length ?? 0;
        adPages.delete(editionId);
        const card = required(cards.get(editionId), "找不到示例版本");
        cards.set(editionId, { ...card, pageCount: card.pageCount - count });
        void emitMockEvent(EVENTS.libraryChanged, {
          updated: [card.id],
          removed: [],
          added: [],
          reset: false,
        });
        return count;
      }
      case "ads_reasons":
        return (adPages.get((args as EditionArgs).editionId) ?? []).map(
          (page) => ({ page, reason: "manual" }),
        );
      case "ads_pages":
      case "ads_check":
        return adPages.get((args as EditionArgs).editionId) ?? [];
      case "ads_mark":
      case "ads_unmark": {
        const { editionId, page } = args as ProgressArgs;
        const pages = (adPages.get(editionId) ?? []).filter((p) => p !== page);
        if (name === "ads_mark") {
          pages.push(page);
          ads.signatures.push({
            id: ++signatureId,
            group: null,
            sampleEditionId: editionId,
            samplePage: page,
            hits: 0,
            createdAt: Date.now(),
          });
        }
        adPages.set(editionId, pages);
        return pages;
      }
      case "ads_settings":
        return { ...ads };
      case "ads_enable":
        ads.enabled = (args as AdEnableArgs).enabled;
        ads.qr = (args as AdEnableArgs).qr;
        return null;
      case "ads_delete":
        ads.signatures = ads.signatures.filter(
          (s) => s.id !== (args as AdDeleteArgs).id,
        );
        return null;
      case "ads_export":
        return JSON.stringify({
          version: 1,
          signatures: ads.signatures.map((s) => ({
            hash: s.id,
            group: s.group,
          })),
        });
      case "ads_import": {
        const data = JSON.parse((args as AdImportArgs).json) as {
          signatures: { group: string | null }[];
        };
        for (const entry of data.signatures)
          ads.signatures.push({
            id: ++signatureId,
            group: entry.group,
            sampleEditionId: null,
            samplePage: null,
            hits: 0,
            createdAt: Date.now(),
          });
        return null;
      }
      case "ads_scan":
      case "ads_cancel":
        return null;
      case "pages_info": {
        const { page } = args as ProgressArgs;
        return {
          name: `${page + 1}.jpg`,
          bytes: 123456,
          format: "jpeg",
          modifiedAt: null,
        };
      }
      case "pages_copy_to": {
        const { dir, page } = args as PageCopyArgs;
        return { path: `${dir}/${page + 1}.jpg` };
      }
      case "pages_reveal":
      case "pages_open_copy_dir":
      case "page_probe":
        return null;
      case "covers_set_viewport": {
        const { editionIds } = args as ViewportArgs;
        coverQueue.clear();
        for (const id of editionIds) {
          const card = cards.get(id);
          if (
            card &&
            card.status !== "offline" &&
            id % 23 === 0 &&
            card.coverRev === "1"
          )
            coverQueue.add(id);
        }
        coverJobs();
        return null;
      }
      case "jobs_summary":
        return jobs();
      case "jobs_set_paused":
        paused = (args as PauseArgs).paused;
        coverJobs();
        startSuggestionJob();
        return null;
      case "remote_permissions_get":
        return permissions;
      case "remote_permissions_set": {
        const edit = args as RemotePermissionsArgs;
        if (edit.sessionId !== null || edit.revision !== permissions.revision)
          throw new Error("授权已变化");
        mockPair = undefined;
        permissions = {
          ...permissions,
          revision: String(Number(permissions.revision) + 1),
          defaults: edit.grants,
        };
        return permissions;
      }
      case "remote_status":
        return remote;
      case "remote_sessions_list":
        return [];
      case "remote_sessions_revoke":
        return 0;
      case "remote_pin_regenerate":
        mockPair = undefined;
        remote = { ...remote, hasPassword: true };
        return { status: remote, generatedPin: "654321" };
      case "remote_pairing_create": {
        const { baseUrl, forceRefresh } = args as RemotePairingArgs;
        if (
          forceRefresh ||
          mockPair?.baseUrl !== baseUrl ||
          mockPair.expiresAt <= Date.now() + 15000
        )
          mockPair = { baseUrl, expiresAt: Date.now() + 300000 };
        return {
          pairUrl: baseUrl + "/mobile/?pair=mock" + mockPair.expiresAt,
          ttlSecs: 300,
          expiresAt: mockPair.expiresAt,
          qr: { size: 5, modules: "1111110001101011000111111" },
        };
      }
      case "remote_settings_set": {
        mockPair = undefined;
        const {
          enabled,
          port,
          bindMode,
          externalUrl,
          trustProxy,
          serverName,
          newPassword,
        } = args as RemoteSettingsArgs;
        const generatedPin =
          enabled && !remote.hasPassword && !newPassword ? "123456" : null;
        remote = {
          ...remote,
          enabled,
          running: enabled,
          port,
          bindMode,
          externalUrl,
          trustProxy,
          serverName,
          hasPassword: remote.hasPassword || !!newPassword || enabled,
          addresses: [
            {
              label: "仅本机",
              kind: "loopback",
              recommended: true,
              url: "http://127.0.0.1:" + port,
            },
          ],
        };
        if (externalUrl)
          remote.addresses.push({
            label: "外部地址",
            kind: "external",
            recommended: false,
            url: externalUrl,
          });
        return { status: remote, generatedPin };
      }
      case "settings_get":
        return { ...settings };
      case "settings_set":
        settings = { ...(args as Settings) };
        return { ...settings };
      case "duplicates_list": {
        const { kind, includeIgnored } = args as DuplicatesListArgs;
        const result: DuplicateGroup[] = [];
        const samples = [...cards.values()]
          .filter((c) => c.status === "ok")
          .slice(0, 6);
        for (const [index, category] of (
          ["exact", "versions", "suspected"] as const
        ).entries()) {
          const pair = samples.filter(
            (c) => c.id > index * 2 && c.id <= index * 2 + 2,
          );
          const ignored = ignoredDuplicates.has(category);
          if (
            pair.length < 2 ||
            (kind && kind !== category) ||
            (!includeIgnored && ignored)
          )
            continue;
          const members = pair.map((c) => {
            const edition = detail(c.id).editions[0];
            return {
              editionId: c.primaryEditionId,
              workId: category === "versions" ? pair[0].id : c.id,
              title: c.title,
              format: c.format,
              pageCount: c.pageCount,
              sizeBytes: edition.sizeBytes,
              languages: ["中文"],
              attributes: ["无修正"],
              rootName: roots.get(edition.rootId)?.displayName ?? "示例",
              relPath: edition.relPath,
              addedAt: c.addedAt,
              rating: c.rating,
              coverRev: c.coverRev,
            };
          });
          result.push({
            kind: category,
            key: category,
            ignored,
            members,
            suggested: members[1].editionId,
            memberIds: members.map((m) => m.editionId),
          });
        }
        return result;
      }
      case "duplicates_ignore":
      case "duplicates_unignore": {
        const { key } = args as DuplicatesUnignoreArgs;
        if (name === "duplicates_ignore") ignoredDuplicates.add(key);
        else ignoredDuplicates.delete(key);
        return null;
      }
      case "stats_overview": {
        const { utcOffsetMinutes } = args as StatsArgs;
        if (
          !Number.isInteger(utcOffsetMinutes) ||
          Math.abs(utcOffsetMinutes) > 840
        )
          fail("invalid_argument", "时区偏移超出范围");
        const all = [...cards.values()];
        const valid = all.filter(
          (card) => card.status === "ok" || card.status === "offline",
        );
        return {
          works: valid.length,
          editions: valid.length,
          pages: valid.reduce((sum, card) => sum + card.pageCount, 0),
          bytes: 0,
          missingEditions: all.filter((card) => card.status === "missing")
            .length,
          formats: [],
          ratings: [],
          tags: [],
          addedByMonth: [],
          reading: {
            totalMs: 0,
            sessions: 0,
            pagesTurned: 0,
            days: [],
            topWorks: [],
          },
        } satisfies StatsOverview;
      }
      default:
        return fail("not_implemented", "此功能尚未实现");
    }
  };
}
