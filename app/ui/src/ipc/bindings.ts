// 自动生成，勿手改。
// 在 app/ 下运行 cargo run -p benzi-ipc --bin gen-bindings

import { call, listenRaw } from "./runtime";

export type AdDeleteArgs = { id: number, };

export type AdEnableArgs = { enabled: boolean, qr: boolean, };

export type AdImportArgs = { json: string, };

export type AdReason = { page: number, reason: string, };

export type AdRemoval = { editionId: EditionId, path: string, folder: boolean, pages: Array<number>, revision: string, };

export type AdSettings = { enabled: boolean, qr: boolean, signatures: Array<AdSignature>, };

export type AdSignature = { id: number, group: string | null, sampleEditionId: EditionId | null, samplePage: number | null, createdAt: number, hits: number, };

export type AddExistingTagArgs = { workId: WorkId, selection: TagSelection, };

export type AddRootArgs = { path: string, };

export type AddTagArgs = { workId: WorkId, namespace: TagNamespace, name: string, };

export type AppInfo = { installMode?: InstallMode, version: string, dataDir: string, library: string | null, libraryReadable: boolean, schemaVersion: number, services: ServicesStatus, };

export type AppLogArgs = { level: AppLogLevel, message: string, };

export type AppLogLevel = "error" | "warn" | "info";

export type BackupFile = { path: string, bytes: number, };

export type BackupPath = { path: string, };

export type BackupPreview = { createdAt: string, version: string, works: number, token: string, };

export type BackupSettings = { directory: string, thumbnails: boolean, intervalDays: number, keep: number, };

export type BackupStartup = { preferences: UiPreferences | null, failed: boolean, };

export type BusType = "usb" | "sata" | "nvme" | "sas" | "scsi" | "virtual" | "unknown";

export type CardsArgs = { ids: Array<WorkId>, };

export type CloseAction = "tray" | "exit" | "cancel";

export type CollectionArgs = { id: number, };

export type CollectionCreateArgs = { name: string, query: LibraryQuery, };

export type CollectionMoveArgs = { id: number, position: number, };

export type CollectionUpdateArgs = { id: number, name?: string | null, query?: LibraryQuery | null, };

export type DesktopBootstrap = { version: string, context: LibraryContext | null, legacy: boolean, theme: string | null, fault: IpcError | null, updateUnavailable: string | null, };

export type DesktopLibraries = { revision: string, context: LibraryContext | null, startup: LibraryStartup, lastUid: string | null, libraries: Array<DesktopLibrary>, };

export type DesktopLibrary = { libraryUid: string, dataGeneration: string, appearance: LibraryAppearance, order: number, workCount: string | null, offline: boolean, unavailable: IpcError | null, };

export type DetachConfirmation = { libraryUid: string, revision: string, token: string, confirmed: boolean, };

export type DetachTarget = { libraryUid: string, revision: string, };

export type DirKind = "book" | "category" | "multivolume" | "other";

export type DuplicateGroup = { kind: DuplicateKind, key: string, ignored: boolean, suggested: EditionId, memberIds: Array<EditionId>, members: Array<DuplicateMember>, };

export type DuplicateKind = "exact" | "versions" | "suspected";

export type DuplicateMember = { editionId: EditionId, workId: WorkId, title: string, format: EditionFormat, pageCount: number, sizeBytes: number, languages: Array<string>, attributes: Array<string>, rootName: string, relPath: string, addedAt: number, rating: number | null, coverRev: string, };

export type DuplicatesIgnoreArgs = { kind: DuplicateKind, key: string, members: Array<EditionId>, };

export type DuplicatesListArgs = { kind: DuplicateKind | null, includeIgnored: boolean, };

export type DuplicatesUnignoreArgs = { kind: DuplicateKind, key: string, members: Array<EditionId>, };

export type EditionArgs = { editionId: EditionId, };

export type EditionDto = { id: EditionId, rootId: RootId, relPath: string, format: EditionFormat, sizeBytes: number, pageCount: number, status: EditionStatus, fingerprint: string | null, addedAt: number, missingSince: number | null, };

export type EditionFormat = "folder" | "zip" | "cbz";

export type EditionId = number;

export type EditionStatus = "ok" | "missing" | "unreadable" | "offline";

export type EhtagStatus = { version: string | null, downloadedAt: number | null, failed: boolean, };

export type ErrorCode = "invalid_argument" | "not_found" | "already_exists" | "conflict" | "path_not_allowed" | "target_in_library" | "library_offline" | "root_offline" | "root_missing" | "permission_denied" | "io" | "unsupported_format" | "corrupt_file" | "path_not_unicode" | "database" | "db_too_new" | "migration_failed" | "busy" | "cancelled" | "timeout" | "not_implemented" | "network" | "region_blocked" | "rate_limited" | "parse_failed" | "online_disabled" | "internal";

export type FacetStatus = "ok" | "missing";

export type FavoriteArgs = { id: number, };

export type FavoriteDto = { id: number, workId: WorkId, workTitle: string, editionId: EditionId | null, page: number, pageName: string, createdAt: number, available: boolean, };

export type FavoritePage = { id: number, page: number, };

export type FavoriteTarget = { editionId: EditionId, page: number, };

export type FavoritesListArgs = { offset: number, limit: number, };

export type FavoritesPage = { total: number, items: Array<FavoriteDto>, };

export type FolderMeaning = "none" | "acquired" | "event" | "rating" | "author" | "circle" | "type" | "personal_tag" | "series" | "single" | "author_container" | "topic_container" | "ignore";

export type FolderNodeDto = { rootId: RootId, relPath: string, name: string, kind: DirKind, bookCount: number, hasChildren: boolean, rule: FolderRuleDto | null, suggested: FolderRuleDto | null, suggestedTags?: Array<string>, };

export type FolderRuleArgs = { rootId: RootId, relPath: string, meaning: FolderMeaning, value: string | null, };

export type FolderRuleDto = { meaning: FolderMeaning, value: string | null, source: FolderRuleSource, };

export type FolderRuleSource = "manual" | "suggested";

export type FoldersArgs = { rootId: RootId, parent: string | null, };

export type FormatCount = { format: EditionFormat, count: number, };

export type GalleryCandidate = { title: string, gid: number, token: string, pages: number, language: string, uploaded: string, };

export type GalleryFetchArgs = { workId: WorkId, link: string | null, };

export type GallerySearchArgs = { query: string, };

export type GlossSettings = { enabled: boolean, source: GlossSource, };

export type GlossSource = "dictionary" | "google";

export type GlossUpdated = { texts: Array<string>, };

export type HistoryArgs = { before: HistoryCursor | null, limit: number, };

export type HistoryCursor = { endedAt: number, id: number, };

export type HistoryDeleteArgs = { sessionIds: number[], };

export type HistoryEntry = { sessionId: number, sessionCount?: number, editionId: EditionId, workId: WorkId, title: string, coverRev: string | null, startedAt: number, endedAt: number, startPage: number, endPage: number, maxPage: number, pageCount: number, pagesTurned: number, available: boolean, unavailable?: HistoryUnavailable | null, };

export type HistoryPage = { entries: Array<HistoryEntry>, next: HistoryCursor | null, };

export type HistoryUnavailable = "volume_offline" | "root_missing" | "missing";

export type IndexCopyInfo = { writtenAt: number, works: number, editions: number, };

export type InstallMode = "installed" | "portable";

export type IpNames = { en: string, zh: string, ja: string, };

export type IpcError = { code: ErrorCode, message: string, detail: string | null, retryable: boolean, };

export type IpcScope = "process" | "window" | "library";

export type JobId = number;

export type JobPhase = "scan" | "cover" | "fingerprint" | "verify" | "folder_rules" | "thumbs_gc" | "restore_index" | "ad_check";

export type JobsSummary = { queued: [number, number, number, number], running: number, failed: number, paused: boolean, applyingFolderRules: boolean, phases: Array<PhaseProgress>, };

export type LibraryAppearance = { displayName: string, preset: LibraryPreset, icon: string, theme: string | null, };

export type LibraryChanged = { added: Array<WorkId>, updated: Array<WorkId>, removed: Array<WorkId>, reset: boolean, };

export type LibraryContext = { libraryUid: string, dataGeneration: string, selectionEpoch: string, };

export type LibraryDetachPreview = { token: string, libraryUid: string, revision: string, displayName: string, activeJobs: string, remoteSessions: string, current: boolean, lastLibrary: boolean, };

export type LibraryEdit = { "create": LibraryAppearance } | { "update": { libraryUid: string, appearance: LibraryAppearance, } } | { "reorder": Array<string> } | { "startup": LibraryStartup };

export type LibraryFacets = { total: number, formats: Array<FormatCount>, statuses: Array<StatusCount>, roots: Array<RootCount>, ratings: Array<RatingCount>, series: Array<SeriesCount>, tags: Array<TagCount>, };

export type LibraryManagement = { revision: string, operation: LibraryEdit, };

export type LibraryPreset = "doujin" | "manga" | "ebook";

export type LibraryQuery = { expandAliases: boolean, text: string | null, rootId: RootId | null, includeTags: Array<TagId>, excludeTags: Array<TagId>, ratingMin: number | null, ratingMax: number | null, unrated: boolean, formats: Array<EditionFormat>, seriesId: number | null, status: StatusFilter, sort: SortKey, descending: boolean, randomSeed: number | null, };

export type LibraryQueryResult = { ids: Array<WorkId>, total: number, };

export type LibraryStartup = "last" | { "fixed": string } | "choose";

export type LibraryTarget = { libraryUid: string, };

export type LocalImportBatch = { id: number, state: string, scope: string, createdAt: number, total: number, counts: LocalImportCounts, };

export type LocalImportCancelCheck = { libraryUid: string, checkId: string, };

export type LocalImportCommand = "pause" | "resume" | "cancel" | "retry";

export type LocalImportControl = { libraryUid: string, batchId: number, action: LocalImportCommand, };

export type LocalImportCounts = { checked: number, valid: number, existing: number, blocked: number, pending: number, added: number, conflicts: number, failed: number, skipped: number, };

export type LocalImportDiff = { namespace: string, name: string, rawTag: string, action: string, reason: string, };

export type LocalImportDiscovery = { sample: LocalImportSample, validWorks: number, missing: number, abnormal: number, skipped: number, issues: Array<LocalImportWork>, };

export type LocalImportEvidence = { editionId: EditionId, source: string, status: string, reason: string, };

export type LocalImportExecute = { selection: LocalImportSelection, token: string, full: boolean, };

export type LocalImportMode = "skip" | "pending" | "auto";

export type LocalImportProgress = { checkId: string | null, checked: number, total: number, };

export type LocalImportRecalculate = { selection: LocalImportSelection, token: string, };

export type LocalImportRules = { archives: boolean, author: LocalImportMode, circle: LocalImportMode, ip: LocalImportMode, character: LocalImportMode, language: LocalImportMode, content: LocalImportMode, attribute: LocalImportMode, };

export type LocalImportSample = { token: string, total: number, works: Array<LocalImportWork>, counts: LocalImportCounts, };

export type LocalImportScope = { libraryUid: string, rootId: RootId | null, };

export type LocalImportSelection = { libraryUid: string, checkId?: string, rootId: RootId | null, directory: string | null, recursive: boolean, workIds: Array<WorkId>, excludedRawTags: Array<string>, };

export type LocalImportSettings = { libraryUid: string, enabled: boolean, onScan: boolean, rules: LocalImportRules, confirmAuto: boolean, revision?: number, cancelBatchIds?: number[], };

export type LocalImportStart = { libraryUid: string, rootId: RootId | null, token: string, full: boolean, };

export type LocalImportStarted = { batchId: number, };

export type LocalImportStatus = { libraryUid: string, enabled: boolean, onScan: boolean, rules: LocalImportRules, autoConfirmed: boolean, batches: Array<LocalImportBatch>, revision?: number, cancellableBatchIds?: number[], };

export type LocalImportUndo = { removable: number, protected: number, };

export type LocalImportUndoArgs = { libraryUid: string, batchId: number, confirm: boolean, };

export type LocalImportWork = { workId: WorkId, title: string, editions: Array<LocalImportEvidence>, tags: Array<LocalImportDiff>, };

export type LocalMapping = { rawTag: string, action: LocalMappingAction, namespace: TagNamespace | null, name: string | null, };

export type LocalMappingAction = "map" | "block" | "clear";

export type LocalMappingList = { libraryUid: string, };

export type LocalMappingSave = { libraryUid: string, changes: Array<LocalMapping>, revision?: number, cancelBatchIds?: number[], };

export type LocalTerm = { rawTag: string, namespace: TagNamespace | null, name: string, status: LocalTermStatus, workCount: number, target: TagDto | null, candidates: Array<TagDto>, translation: string | null, canReset?: boolean, };

export type LocalTermStatus = "mapped" | "blocked" | "ambiguous" | "known" | "pending";

export type LocalVocabulary = { rows: Array<LocalTerm>, revision: number, cancellableBatchIds: number[], };

export type LogLevel = "info" | "debug";

export type MetadataApplyArgs = { workId: WorkId, provider: string, externalId: string, extraJson: string | null, tags: Array<MetadataApplyTag>, };

export type MetadataApplyResult = { addedSuggestions: number, autoAccepted: number, skipped: number, };

export type MetadataApplyTag = { rawTag: string, };

export type MetadataCandidateDto = { provider: string, externalId: string, extraJson: string | null, title: string, titleJpn: string | null, category: string | null, pageCount: number | null, language: string | null, postedAt: number | null, tagsPreview: Array<string>, pageMatch: PageMatch, relatedProviders: Array<string>, };

export type MetadataPreviewArgs = { workId: WorkId, provider: string, externalId: string | null, extraJson: string | null, directInput: string | null, };

export type MetadataPreviewDto = { provider: string, externalId: string, extraJson: string | null, title: string, titleJpn: string | null, category: string | null, pageCount: number | null, tags: Array<MetadataTagDiffDto>, };

export type MetadataSearchArgs = { workId: WorkId, query: string, providers: Array<string>, };

export type MetadataSearchResult = { candidates: Array<MetadataCandidateDto>, errors: Array<SourceErrorDto>, };

export type MetadataTagDiffDto = { rawTag: string, namespace: TagNamespace | null, name: string, status: MetadataTagStatus, reason: string, provider: string, defaultSelected: boolean, onlineAlias: string | null, };

export type MetadataTagStatus = "new" | "existing" | "pending" | "rejected" | "skipped";

export type OfflinePackArgs = { packId: string, };

export type OfflinePackDto = { id: string, name: string, installed: boolean, version: string | null, itemCount: number, importedAt: number | null, bytes: number, sourceFormat: string | null, };

export type OfflinePackImportArgs = { packId: string, path: string, };

export type OnlineListArgs = { search: string | null, unmapped: boolean, };

export type OnlineMapArgs = { namespace: string, raw: string, action: string, target: string | null, namespaceOverride: TagNamespace | null, };

export type OnlineSettings = { enabled: boolean, newTagName: string, contentLimit: number, };

export type OnlineTag = { namespace: string, raw: string, zh: string | null, encounters: number, target: TagDto | null, pref: string | null, };

export type OpenEditionResult = { workId?: WorkId, editionId: EditionId, pageCount: number, startPage: number, rev: string, };

export type PageCopyArgs = { editionId: EditionId, page: number, dir: string, };

export type PageCopyResult = { path: string, };

export type PageFormat = "jpeg" | "png" | "webp" | "gif" | "avif" | "bmp" | "unknown";

export type PageInfo = { name: string, bytes: number, format: PageFormat, modifiedAt: number | null, };

export type PageMatch = "exact" | "near" | "different" | "unknown";

export type PageProbeArgs = { editionId: EditionId, index: number, };

export type PartitionChoice = "retained" | "moved" | "both" | "acknowledgeLoss";

export type PartitionConfirmation = { token: string, confirmed: boolean, decisions: Array<PartitionDecision>, targetUid: string | null, claimLegacy: boolean, };

export type PartitionConflict = { key: string, label: string, subject: string, count: string, allowed: Array<PartitionChoice>, };

export type PartitionCounts = { roots: Array<string>, works: string, editions: string, missing: string | null, unreadable: string | null, progress: string | null, readingSessions: string | null, editionFavorites: string | null, pageMarks: string | null, };

export type PartitionDecision = { key: string, choice: PartitionChoice, };

export type PartitionImpact = { side: string | null, label: string, count: string, };

export type PartitionMode = "split" | "restore" | "copy";

export type PartitionPreview = { token: string, mode: PartitionMode, name: string | null, targetUid: string | null, originalUid: string | null, originalVersion: number | null, requiredBytes: string, retained: PartitionCounts | null, moved: PartitionCounts | null, conflicts: Array<PartitionConflict>, impacts: Array<PartitionImpact>, };

export type PartitionRequest = { mode: PartitionMode, name: string | null, path: string | null, roots: Array<string>, };

export type PartitionStatus = { operationId: string, phase: string, message: string, sourceUid: string | null, newUid: string | null, };

export type PartitionTicket = { ticket: string, };

export type PauseArgs = { paused: boolean, };

export type PhaseProgress = { phase: JobPhase, queued: number, running: number, done: number, failed: number, };

export type PluginSourceDto = { id: string, name: string, description: string, supportedKinds: Array<string>, allowedHosts: Array<string>, supportsSearch: boolean, supportsDirectLookup: boolean, offline: boolean, enabled: boolean, };

export type PluginToggleDto = { id: string, enabled: boolean, };

export type PluginsSetConfigArgs = { sources: Array<PluginToggleDto>, timeoutSecs: number, proxyUrl: string | null, };

export type PluginsStateDto = { onlineEnabled: boolean, timeoutSecs: number, proxyUrl: string | null, plugins: Array<PluginSourceDto>, };

export type PreviewCover = { editionId: EditionId, coverRev: string | null, };

export type ProgressArgs = { editionId: EditionId, page: number, };

export type PruneMissingArgs = { rootId: RootId | null, };

export type PruneMissingResult = { editionsRemoved: number, worksRemoved: number, };

export type QrMatrixDto = { size: number, modules: string, };

export type RatingCount = { bucket: number | null, count: number, };

export type RatingSource = "manual" | "folder";

export type ReadingAction = "clarify" | "add" | "addAndFavorite" | "ignore" | "block";

export type ReadingAnswer = "favorite" | "later" | "never";

export type ReadingApplied = "committed" | "replay" | "alreadyAdded";

export type ReadingBlock = { id: number, tag: TagId | null, namespace: string, key: string, };

export type ReadingCandidate = { id: string, namespace: TagNamespace | null, name: string, targetId: TagId | null, rawTags: Array<string>, pendingIds: number[], state: ReadingState, reason: string, actions: Array<ReadingAction>, singleOnly: boolean, };

export type ReadingCommand = { "kind": "configure", mode: ReadingMode, authorized: Array<TagNamespace>, } | { "kind": "favorite", tag: TagId, value: boolean, } | { "kind": "unblock", id: number, };

export type ReadingConfigureArgs = { operationId: string, revision: string, command: ReadingCommand, };

export type ReadingFormal = { id: TagId, namespace: TagNamespace, name: string, source: string, confirmed: boolean, };

export type ReadingMode = "manual" | "learning" | "curated";

export type ReadingOperation = { "kind": "select", action: ReadingAction, ids: Array<string>, } | { "kind": "automatic", } | { "kind": "respond", original: string, tag: TagId, answer: ReadingAnswer, };

export type ReadingOutcome = { snapshot: ReadingSnapshot, applied: ReadingApplied, prompts: Array<TagId>, };

export type ReadingSettings = { revision: string, mode: ReadingMode, authorized: Array<TagNamespace>, rules: LocalImportRules | null, targets: Array<ReadingTarget>, blocks: Array<ReadingBlock>, replay: boolean, };

export type ReadingSnapshot = { suggestions: Array<SuggestionDto>, workId: WorkId, revision: string, formal: Array<ReadingFormal>, candidates: Array<ReadingCandidate>, counts: Record<string, number>, remaining: number, mode: ReadingMode, canAutomatic: boolean, status: ReadingStatus, issues: Array<string>, };

export type ReadingState = "clarify" | "manual" | "eligible";

export type ReadingStatus = "disabled" | "empty" | "unavailable" | "ready" | "conflict";

export type ReadingSubmitArgs = { workId: WorkId, operationId: string, revision: string, action: ReadingOperation, };

export type ReadingTarget = { tag: TagId, namespace: TagNamespace, name: string, favorite: boolean, silenced: boolean, works: number, };

export type RemoteAddressCandidate = { label: string, url: string, kind: RemoteAddressKind, recommended: boolean, };

export type RemoteAddressKind = "lan" | "tailscale" | "external" | "loopback" | "other";

export type RemoteBindMode = "lan" | "loopback";

export type RemoteGrantDto = { libraryUid: string, dataGeneration: string, role: RemoteRole, };

export type RemoteLibraryDto = { libraryUid: string, dataGeneration: string, name: string, };

export type RemotePairingArgs = { role?: RemoteRole, baseUrl: string, forceRefresh?: boolean, };

export type RemotePairingDto = { pairUrl: string, expiresAt: number, ttlSecs: number, qr: QrMatrixDto, };

export type RemotePermissionsArgs = { revision: string, sessionId: number | null, grants: Array<RemoteGrantDto>, };

export type RemotePermissionsDto = { revision: string, libraries: Array<RemoteLibraryDto>, defaults: Array<RemoteGrantDto>, sessions: Array<RemoteSessionGrantsDto>, };

export type RemotePinRegenerateArgs = { role?: RemoteRole, revokeSessions: boolean, };

export type RemotePinResult = { pin: string | null, };

export type RemotePinRevealArgs = { role: RemoteRole, };

export type RemoteRevokeArgs = { sessionId: number | null, };

export type RemoteRole = "admin" | "reader";

export type RemoteServerStatus = { guestEnabled?: boolean, running: boolean, enabled: boolean, bindMode: RemoteBindMode, port: number, externalUrl: string | null, trustProxy: boolean, serverName: string, hasPassword: boolean, activeSessions: number, addresses: Array<RemoteAddressCandidate>, lastError: string | null, };

export type RemoteSessionDto = { role: RemoteRole, online: boolean, permanent: boolean, deviceId: string | null, id: number, deviceName: string, userAgent: string, createdAt: number, lastSeenAt: number, expiresAt: number, };

export type RemoteSessionGrantsDto = { sessionId: number, grants: Array<RemoteGrantDto>, };

export type RemoteSettingsArgs = { guestEnabled?: boolean, guestPassword?: string, enabled: boolean, bindMode: RemoteBindMode, port: number, externalUrl: string | null, trustProxy: boolean, serverName: string, newPassword: string | null, revokeSessionsOnPasswordChange: boolean, };

export type RemoteSettingsResult = { status: RemoteServerStatus, generatedPin: string | null, };

export type RemoveRootArgs = { rootId: RootId, };

export type RemoveTagArgs = { workId: WorkId, tagId: TagId, };

export type RescanArgs = { rootId: RootId, mode: ScanMode, };

export type RestoreBackupArgs = { token: string, preferences: UiPreferences, };

export type RestoreIndexArgs = { rootId: RootId, restore?: boolean, };

export type RootCount = { rootId: RootId, count: number, };

export type RootDto = { indexCopy?: IndexCopyInfo | null, pendingIndexCopy?: IndexCopyInfo | null, id: RootId, volumeId: VolumeId, displayName: string, path: string | null, lastKnownPath: string, online: boolean, offlineReason?: RootOfflineReason | null, enabled: boolean, editionCount: number, missingCount: number, lastFullScanAt: number | null, lastCheckAt: number | null, indexCopyAt?: number | null, indexCopyProtected?: boolean | null, scanning: boolean, };

export type RootId = number;

export type RootOfflineReason = "volume_offline" | "root_missing";

export type ScanMode = "incremental" | "full" | "verify";

export type ScanPhase = "listing" | "checking" | "ingesting" | "fingerprinting";

export type ScanProgress = { jobId: JobId, rootId: RootId, mode: ScanMode, phase: ScanPhase, dirsDone: number, dirsTotal: number | null, editionsFound: number, };

export type ScanStatus = "ok" | "partial" | "failed" | "cancelled";

export type ScanSummary = { jobId: JobId, rootId: RootId, mode: ScanMode, status: ScanStatus, durationMs: number, added: number, updated: number, missing: number, relinked: number, issues: number, };

export type SearchAssist = { suggestions: Array<SearchSuggestion>, related: Array<string>, };

export type SearchAssistArgs = { text: string, limit: number, };

export type SearchSuggestion = { tag: TagDto, matchedAlias: string | null, workCount: number, };

export type Segment = { text: string, gloss: string | null, };

export type SeriesCount = { seriesId: number, name: string, count: number, };

export type SeriesCoverArgs = { seriesId: number, editionId: EditionId | null, };

export type SeriesDto = { previewCovers?: Array<PreviewCover>, coverEditionId?: EditionId | null, coverRev?: string | null, seriesId: number, name: string, workCount: number, };

export type SeriesListArgs = { query: string | null, limit: number | null, };

export type SeriesMembersArgs = { seriesId: number, };

export type SeriesRenameArgs = { seriesId: number, name: string, };

export type SeriesSource = "manual" | "folder" | "rule";

export type ServicesState = "starting" | "ready" | "failed";

export type ServicesStatus = { state: ServicesState, error: IpcError | null, };

export type SetFullscreenArgs = { fullscreen: boolean, };

export type SetNotesArgs = { workId: WorkId, notes: string | null, };

export type SetRatingArgs = { workId: WorkId, rating: number | null, };

export type Settings = { libraryIndexCopy?: boolean, scanThreads: number | null, watchQuietSecs: number, thumbThreads: number | null, thumbSize: number, thumbQuality: number, heartRatings: [number, number, number], logLevel: LogLevel, suggestAutoAccept: Array<TagNamespace>, };

export type SmartCollection = { previewCovers?: Array<PreviewCover>, id: number, name: string, query: LibraryQuery, tags: Array<TagDto>, seriesName: string | null, missingTags: Array<string>, count: number, };

export type SortKey = "added" | "title" | "rating" | "last_read" | "page_count" | "random";

export type SourceErrorDto = { provider: string, code: ErrorCode, message: string, };

export type StatsArgs = { utcOffsetMinutes: number, };

export type StatsDay = { date: string, ms: number, pagesTurned: number, };

export type StatsFormat = { format: EditionFormat, editions: number, bytes: number, };

export type StatsMonth = { month: string, works: number, };

export type StatsNamespace = { namespace: TagNamespace, total: number, top: Array<TagCount>, };

export type StatsOverview = { works: number, editions: number, pages: number, bytes: number, missingEditions: number, formats: Array<StatsFormat>, ratings: Array<StatsRating>, tags: Array<StatsNamespace>, addedByMonth: Array<StatsMonth>, reading: StatsReading, };

export type StatsRating = { rating: number | null, works: number, };

export type StatsReading = { totalMs: number, sessions: number, pagesTurned: number, days: Array<StatsDay>, topWorks: Array<StatsWork>, };

export type StatsWork = { workId: WorkId, editionId: EditionId, title: string, coverRev: string | null, ms: number, sessions: number, };

export type StatusCount = { status: FacetStatus, count: number, };

export type StatusFilter = "ok" | "missing" | "all";

export type SuggestionDto = { id: number, namespace: TagNamespace, name: string, confidence: number, origin: SuggestionOrigin, sourceProvider?: string | null, };

export type SuggestionIdsArgs = { ids: number[], };

export type SuggestionOrigin = "filename" | "title" | "online" | "local";

export type SuggestionsChanged = { total: number, };

export type SuggestionsFilterArgs = { namespace: TagNamespace | null, highOnly: boolean, };

export type SuggestionsListArgs = { namespace: TagNamespace | null, highOnly: boolean, cursor: number | null, limit: number, };

export type SuggestionsNamespaceDto = { namespace: TagNamespace, count: number, high: number, };

export type SuggestionsPage = { works: Array<WorkSuggestionsDto>, next: number | null, };

export type SuggestionsSummaryDto = { total: number, works: number, byNamespace: Array<SuggestionsNamespaceDto>, };

export type SwitchTicket = { ticket: string, };

export type TagAliasDeleteArgs = { id: number, };

export type TagAliasDto = { id: number, pattern: string, namespace: TagNamespace | null, name: string | null, };

export type TagAliasUpsertArgs = { id: number | null, pattern: string, namespace: TagNamespace | null, name: string | null, };

export type TagCandidate = { usage: TagUsageDto, rawTags: Array<string>, matchedName: boolean, matchedExactName: boolean, matchedAliases: Array<string>, matchedRawTags: Array<string>, matchedTranslations: Array<string>, selection: TagSelection, };

export type TagCandidatePage = { items: Array<TagCandidate>, next: number | null, };

export type TagChip = { id: TagId, namespace: TagNamespace, name: string, source: TagSource, };

export type TagCount = { tag: TagDto, count: number, };

export type TagDeleteArgs = { selection: TagSelection, token: string, confirmed: boolean, };

export type TagDeletePreview = { selection: TagSelection, token: string, };

export type TagDto = { id: TagId, namespace: TagNamespace, name: string, workCount: number, };

export type TagId = number;

export type TagNamespace = "author" | "circle" | "ip" | "character" | "content" | "language" | "group" | "attribute" | "source" | "type" | "personal";

export type TagSelection = { tagId: TagId, namespace: TagNamespace, name: string, token: string, };

export type TagSource = "manual" | "plugin" | "rule" | "folder" | "filename";

export type TagUsageDto = { ipNames: IpNames | null, aliases: Array<TagAliasDto>, otherNames: Array<string>, tag: TagDto, works: number, aliasOf: string | null, };

export type TagUsagePage = { items: Array<TagUsageDto>, next: number | null, };

export type TagsChange = { tag: TagDto, conflict: TagDto | null, rawTags: Array<string>, uncertain: Array<string>, historyWorks?: number, cancellableBatchIds: number[], token: string, };

export type TagsChangeArgs = { libraryUid: string, tagId: TagId, oldName: string, oldNamespace: TagNamespace, namespace: TagNamespace, name: string, token: string | null, };

export type TagsListArgs = { namespace: TagNamespace | null, prefix: string | null, limit: number, };

export type TagsMergeArgs = { fromTagId: TagId, toTagId: TagId, };

export type TagsRenameArgs = { tagId: TagId, name: string, };

export type TagsUsageArgs = { namespace: TagNamespace | null, query: string | null, cursor: number | null, limit: number, };

export type TextGlossArgs = { texts: Array<string>, };

export type ThumbReady = { items: Array<ThumbReadyItem>, };

export type ThumbReadyItem = { editionId: EditionId, rev: string, };

export type UiPreferences = { entries: Array<[string, string]>, };

export type UpdateCheckResult = { status: UpdateStatus, currentVersion: string, version: string | null, date: string | null, body: string | null, installMode: InstallMode, };

export type UpdatePhase = "downloading" | "installing";

export type UpdateProgressEvent = { downloaded: number, total: number | null, phase: UpdatePhase, };

export type UpdateStatus = "up_to_date" | "available";

export type ViewportArgs = { editionIds: Array<EditionId>, };

export type VolumeDto = { id: VolumeId, serialHex: string, label: string | null, mountPath: string | null, online: boolean, busType: BusType, seekPenalty: boolean | null, };

export type VolumeId = number;

export type WindowCloseArgs = { action: CloseAction, };

export type WindowDecorationsArgs = { decorated: boolean, };

export type WorkArgs = { workId: WorkId, };

export type WorkCard = { id: WorkId, title: string, rating: number | null, primaryEditionId: EditionId, format: EditionFormat, pageCount: number, status: EditionStatus, coverRev: string, tags: Array<TagChip>, addedAt: number, lastReadAt: number | null, progressPage: number | null, };

export type WorkDetail = { card: WorkCard, editions: Array<EditionDto>, tags: Array<WorkTagDto>, series: Array<WorkSeriesDto>, folderPath: Array<string>, acquiredAt: number | null, ratingSource: RatingSource | null, notes?: string | null, notesUpdatedAt?: number | null, };

export type WorkId = number;

export type WorkNotesDto = { notes: string | null, notesUpdatedAt: number | null, };

export type WorkOnlineRefDto = { provider: string, externalId: string, extraJson: string | null, fetchedAt: number, };

export type WorkRemoveSeriesArgs = { workId: WorkId, seriesId: number, };

export type WorkSeriesDto = { seriesId: number, name: string, ordinal: number | null, source: SeriesSource, };

export type WorkSetSeriesArgs = { workId: WorkId, name: string, ordinal: number | null, };

export type WorkSuggestionsDto = { workId: WorkId, title: string, coverRev: string | null, editionId: EditionId | null, items: Array<SuggestionDto>, };

export type WorkTagDto = { tag: TagDto, source: TagSource, confidence: number, confirmed: boolean, };

export type WorksArgs = { workIds: Array<WorkId>, };

export type WorksExistingTagArgs = { workIds: Array<WorkId>, selection: TagSelection, };

export type WorksRatingArgs = { workIds: Array<WorkId>, rating: number | null, };

export type WorksSeriesArgs = { workIds: Array<WorkId>, name: string, autoOrdinal: boolean, };

export type WorksTagArgs = { workIds: Array<WorkId>, namespace: TagNamespace, name: string, };

export type WorksUntagArgs = { workIds: Array<WorkId>, tagId: TagId, };

export const ERROR_CODES: readonly ErrorCode[] = ["invalid_argument","not_found","already_exists","conflict","path_not_allowed","target_in_library","library_offline","root_offline","root_missing","permission_denied","io","unsupported_format","corrupt_file","path_not_unicode","database","db_too_new","migration_failed","busy","cancelled","timeout","not_implemented","network","region_blocked","rate_limited","parse_failed","online_disabled","internal"];

export const COMMAND_SCOPES = Object.freeze({
  "library_prepare": "window",
  "window_bootstrap": "window",
  "libraries_list": "window",
  "libraries_manage": "window",
  "library_commit": "window",
  "library_cancel": "window",
  "library_release": "window",
  "library_detach_preview": "window",
  "library_detach": "window",
  "partition_preview": "window",
  "partition_confirm": "window",
  "partition_status": "window",
  "partition_restart": "window",
  "app_info": "library",
  "app_update_check": "library",
  "app_update_check_automatic": "library",
  "app_update_install": "library",
  "app_log": "process",
  "app_open_logs": "process",
  "app_open_data_dir": "process",
  "app_window_close": "window",
  "app_window_decorations": "window",
  "window_set_fullscreen": "window",
  "window_is_fullscreen": "window",
  "roots_list": "library",
  "roots_add": "library",
  "roots_restore_index": "library",
  "roots_remove": "library",
  "roots_prune_missing": "library",
  "roots_rescan": "library",
  "volumes_list": "library",
  "collections_list": "library",
  "collections_create": "library",
  "collections_update": "library",
  "collections_delete": "library",
  "collections_move": "library",
  "library_query": "library",
  "library_facets": "library",
  "gloss_settings_get": "library",
  "gloss_settings_set": "library",
  "gloss_cache_clear": "library",
  "text_gloss": "library",
  "library_cards": "library",
  "work_get": "library",
  "work_set_notes": "library",
  "work_set_rating": "library",
  "work_add_tag": "library",
  "work_add_existing_tag": "library",
  "work_remove_tag": "library",
  "series_members": "library",
  "series_delete": "library",
  "series_set_cover": "library",
  "series_rename": "library",
  "series_list": "library",
  "work_set_series": "library",
  "work_remove_series": "library",
  "works_add_series": "library",
  "works_add_tag": "library",
  "works_add_existing_tag": "library",
  "works_remove_tag": "library",
  "works_set_rating": "library",
  "works_tag_counts": "library",
  "search_assist": "library",
  "tags_list": "library",
  "tags_usage": "library",
  "tags_candidates": "library",
  "tags_delete_preview": "library",
  "tags_delete": "library",
  "tags_merge": "library",
  "tags_rename": "library",
  "offline_packs_list": "library",
  "offline_packs_import": "library",
  "offline_packs_uninstall": "library",
  "plugins_list": "library",
  "plugins_set_config": "library",
  "online_settings_get": "library",
  "online_settings_set": "library",
  "local_import_status": "library",
  "local_import_save": "library",
  "local_import_discover": "library",
  "local_import_recalculate": "library",
  "local_import_folders": "library",
  "local_import_progress": "library",
  "local_import_cancel_check": "library",
  "local_import_execute": "library",
  "local_import_preview": "library",
  "local_import_start": "library",
  "local_import_control": "library",
  "local_import_undo": "library",
  "ehtag_status": "library",
  "ehtag_update": "library",
  "tags_change": "library",
  "local_vocabulary": "library",
  "local_mapping_list": "library",
  "local_mapping_save": "library",
  "online_tags_map_list": "library",
  "metadata_refs_list": "library",
  "metadata_search": "library",
  "metadata_preview": "library",
  "metadata_apply": "library",
  "gallery_search": "library",
  "gallery_fetch": "library",
  "online_tags_map_set": "library",
  "tag_aliases_list": "library",
  "tag_aliases_upsert": "library",
  "tag_aliases_delete": "library",
  "folders_list": "library",
  "folder_rule_set": "library",
  "edition_trash": "library",
  "edition_open": "library",
  "edition_preview": "library",
  "edition_reveal": "library",
  "pages_reveal": "library",
  "ads_reasons": "library",
  "ads_removal_preview": "library",
  "ads_remove_pages": "library",
  "ads_pages": "library",
  "ads_check": "library",
  "ads_mark": "library",
  "ads_unmark": "library",
  "ads_settings": "library",
  "ads_enable": "library",
  "ads_delete": "library",
  "ads_export": "library",
  "ads_import": "library",
  "ads_scan": "library",
  "ads_cancel": "library",
  "pages_info": "library",
  "pages_copy_to": "library",
  "pages_open_copy_dir": "library",
  "progress_set": "library",
  "favorites_add": "library",
  "favorites_remove": "library",
  "favorites_list": "library",
  "favorites_of_edition": "library",
  "favorites_open": "library",
  "history_list": "library",
  "history_delete": "library",
  "history_clear": "library",
  "reading_tags_get": "library",
  "reading_tags_submit": "library",
  "reading_tags_management": "library",
  "reading_tags_configure": "library",
  "suggestions_summary": "library",
  "suggestions_list": "library",
  "suggestions_for_work": "library",
  "suggestions_accept": "library",
  "suggestions_accept_non_local": "library",
  "suggestions_reject": "library",
  "suggestions_accept_where": "library",
  "suggestions_rebuild": "library",
  "page_probe": "library",
  "covers_set_viewport": "library",
  "jobs_summary": "library",
  "jobs_set_paused": "library",
  "backup_settings": "library",
  "backup_configure": "library",
  "backup_create": "library",
  "backup_preview": "library",
  "backup_restore": "library",
  "backup_startup": "library",
  "backup_preferences": "library",
  "remote_permissions_get": "library",
  "remote_permissions_set": "library",
  "remote_status": "library",
  "remote_settings_set": "library",
  "remote_pin_reveal": "library",
  "remote_pin_regenerate": "library",
  "remote_pairing_create": "library",
  "remote_sessions_list": "library",
  "remote_sessions_revoke": "library",
  "settings_get": "library",
  "settings_set": "library",
  "duplicates_list": "library",
  "duplicates_ignore": "library",
  "duplicates_unignore": "library",
  "stats_overview": "library",
} as const satisfies Record<string, IpcScope>);

export const EVENT_SCOPES = Object.freeze({
  "update:progress": "process",
  "scan:progress": "library",
  "scan:finished": "library",
  "gloss:updated": "library",
  "favorites:changed": "library",
  "library:changed": "library",
  "suggestions:changed": "library",
  "thumb:ready": "library",
  "jobs:summary": "library",
  "volume:changed": "library",
  "app:services": "library",
  "app:close-requested": "window",
} as const satisfies Record<string, IpcScope>);

export const MANUAL_COMMAND_SCOPES = Object.freeze({
  "sync_caption": "window",
  "plugin:dialog|open": "window",
} as const satisfies Record<string, IpcScope>);

export const PROTOCOL_SCOPES = Object.freeze({
  "cover": "library",
  "page": "library",
  "thumb": "library",
} as const satisfies Record<string, IpcScope>);

export const commands = {
  libraryPrepare: (args: LibraryTarget): Promise<SwitchTicket> => call("library_prepare", { args }),
  windowBootstrap: (): Promise<DesktopBootstrap> => call("window_bootstrap"),
  librariesList: (): Promise<DesktopLibraries> => call("libraries_list"),
  librariesManage: (args: LibraryManagement): Promise<DesktopLibraries> => call("libraries_manage", { args }),
  libraryCommit: (args: SwitchTicket): Promise<LibraryContext> => call("library_commit", { args }),
  libraryCancel: (args: SwitchTicket): Promise<null> => call("library_cancel", { args }),
  libraryRelease: (args: LibraryTarget): Promise<boolean> => call("library_release", { args }),
  libraryDetachPreview: (args: DetachTarget): Promise<LibraryDetachPreview> => call("library_detach_preview", { args }),
  libraryDetach: (args: DetachConfirmation): Promise<null> => call("library_detach", { args }),
  partitionPreview: (args: PartitionRequest): Promise<PartitionPreview> => call("partition_preview", { args }),
  partitionConfirm: (args: PartitionConfirmation): Promise<PartitionTicket> => call("partition_confirm", { args }),
  partitionStatus: (): Promise<PartitionStatus | null> => call("partition_status"),
  partitionRestart: (args: PartitionTicket): Promise<null> => call("partition_restart", { args }),
  appInfo: (): Promise<AppInfo> => call("app_info"),
  appUpdateCheck: (): Promise<UpdateCheckResult> => call("app_update_check"),
  appUpdateCheckAutomatic: (): Promise<UpdateCheckResult | null> => call("app_update_check_automatic"),
  appUpdateInstall: (): Promise<null> => call("app_update_install"),
  appLog: (args: AppLogArgs): Promise<null> => call("app_log", { args }),
  appOpenLogs: (): Promise<null> => call("app_open_logs"),
  appOpenDataDir: (): Promise<null> => call("app_open_data_dir"),
  appWindowClose: (args: WindowCloseArgs): Promise<null> => call("app_window_close", { args }),
  appWindowDecorations: (args: WindowDecorationsArgs): Promise<null> => call("app_window_decorations", { args }),
  windowSetFullscreen: (args: SetFullscreenArgs): Promise<null> => call("window_set_fullscreen", { args }),
  windowIsFullscreen: (): Promise<boolean> => call("window_is_fullscreen"),
  rootsList: (): Promise<Array<RootDto>> => call("roots_list"),
  rootsAdd: (args: AddRootArgs): Promise<RootDto> => call("roots_add", { args }),
  rootsRestoreIndex: (args: RestoreIndexArgs): Promise<JobId> => call("roots_restore_index", { args }),
  rootsRemove: (args: RemoveRootArgs): Promise<null> => call("roots_remove", { args }),
  rootsPruneMissing: (args: PruneMissingArgs): Promise<PruneMissingResult> => call("roots_prune_missing", { args }),
  rootsRescan: (args: RescanArgs): Promise<JobId> => call("roots_rescan", { args }),
  volumesList: (): Promise<Array<VolumeDto>> => call("volumes_list"),
  collectionsList: (): Promise<Array<SmartCollection>> => call("collections_list"),
  collectionsCreate: (args: CollectionCreateArgs): Promise<CollectionArgs> => call("collections_create", { args }),
  collectionsUpdate: (args: CollectionUpdateArgs): Promise<null> => call("collections_update", { args }),
  collectionsDelete: (args: CollectionArgs): Promise<null> => call("collections_delete", { args }),
  collectionsMove: (args: CollectionMoveArgs): Promise<null> => call("collections_move", { args }),
  libraryQuery: (args: LibraryQuery): Promise<LibraryQueryResult> => call("library_query", { args }),
  libraryFacets: (args: LibraryQuery): Promise<LibraryFacets> => call("library_facets", { args }),
  glossSettingsGet: (): Promise<GlossSettings> => call("gloss_settings_get"),
  glossSettingsSet: (args: GlossSettings): Promise<GlossSettings> => call("gloss_settings_set", { args }),
  glossCacheClear: (): Promise<null> => call("gloss_cache_clear"),
  textGloss: (args: TextGlossArgs): Promise<Array<Array<Segment>>> => call("text_gloss", { args }),
  libraryCards: (args: CardsArgs): Promise<Array<WorkCard>> => call("library_cards", { args }),
  workGet: (args: WorkArgs): Promise<WorkDetail> => call("work_get", { args }),
  workSetNotes: (args: SetNotesArgs): Promise<WorkNotesDto> => call("work_set_notes", { args }),
  workSetRating: (args: SetRatingArgs): Promise<null> => call("work_set_rating", { args }),
  workAddTag: (args: AddTagArgs): Promise<WorkTagDto> => call("work_add_tag", { args }),
  workAddExistingTag: (args: AddExistingTagArgs): Promise<WorkTagDto> => call("work_add_existing_tag", { args }),
  workRemoveTag: (args: RemoveTagArgs): Promise<null> => call("work_remove_tag", { args }),
  seriesMembers: (args: SeriesMembersArgs): Promise<Array<WorkId>> => call("series_members", { args }),
  seriesDelete: (args: SeriesMembersArgs): Promise<null> => call("series_delete", { args }),
  seriesSetCover: (args: SeriesCoverArgs): Promise<null> => call("series_set_cover", { args }),
  seriesRename: (args: SeriesRenameArgs): Promise<SeriesRenameArgs> => call("series_rename", { args }),
  seriesList: (args: SeriesListArgs): Promise<Array<SeriesDto>> => call("series_list", { args }),
  workSetSeries: (args: WorkSetSeriesArgs): Promise<WorkSeriesDto> => call("work_set_series", { args }),
  workRemoveSeries: (args: WorkRemoveSeriesArgs): Promise<null> => call("work_remove_series", { args }),
  worksAddSeries: (args: WorksSeriesArgs): Promise<SeriesDto> => call("works_add_series", { args }),
  worksAddTag: (args: WorksTagArgs): Promise<TagDto> => call("works_add_tag", { args }),
  worksAddExistingTag: (args: WorksExistingTagArgs): Promise<TagDto> => call("works_add_existing_tag", { args }),
  worksRemoveTag: (args: WorksUntagArgs): Promise<null> => call("works_remove_tag", { args }),
  worksSetRating: (args: WorksRatingArgs): Promise<null> => call("works_set_rating", { args }),
  worksTagCounts: (args: WorksArgs): Promise<Array<TagCount>> => call("works_tag_counts", { args }),
  searchAssist: (args: SearchAssistArgs): Promise<SearchAssist> => call("search_assist", { args }),
  tagsList: (args: TagsListArgs): Promise<Array<TagDto>> => call("tags_list", { args }),
  tagsUsage: (args: TagsUsageArgs): Promise<TagUsagePage> => call("tags_usage", { args }),
  tagsCandidates: (args: TagsUsageArgs): Promise<TagCandidatePage> => call("tags_candidates", { args }),
  tagsDeletePreview: (args: TagSelection): Promise<TagDeletePreview> => call("tags_delete_preview", { args }),
  tagsDelete: (args: TagDeleteArgs): Promise<null> => call("tags_delete", { args }),
  tagsMerge: (args: TagsMergeArgs): Promise<number> => call("tags_merge", { args }),
  tagsRename: (args: TagsRenameArgs): Promise<TagDto> => call("tags_rename", { args }),
  offlinePacksList: (): Promise<Array<OfflinePackDto>> => call("offline_packs_list"),
  offlinePacksImport: (args: OfflinePackImportArgs): Promise<OfflinePackDto> => call("offline_packs_import", { args }),
  offlinePacksUninstall: (args: OfflinePackArgs): Promise<OfflinePackDto> => call("offline_packs_uninstall", { args }),
  pluginsList: (): Promise<PluginsStateDto> => call("plugins_list"),
  pluginsSetConfig: (args: PluginsSetConfigArgs): Promise<PluginsStateDto> => call("plugins_set_config", { args }),
  onlineSettingsGet: (): Promise<OnlineSettings> => call("online_settings_get"),
  onlineSettingsSet: (args: OnlineSettings): Promise<OnlineSettings> => call("online_settings_set", { args }),
  localImportStatus: (): Promise<LocalImportStatus> => call("local_import_status"),
  localImportSave: (args: LocalImportSettings): Promise<LocalImportStatus> => call("local_import_save", { args }),
  localImportDiscover: (args: LocalImportSelection): Promise<LocalImportDiscovery> => call("local_import_discover", { args }),
  localImportRecalculate: (args: LocalImportRecalculate): Promise<LocalImportDiscovery> => call("local_import_recalculate", { args }),
  localImportFolders: (args: LocalImportScope): Promise<Array<string>> => call("local_import_folders", { args }),
  localImportProgress: (): Promise<LocalImportProgress> => call("local_import_progress"),
  localImportCancelCheck: (args: LocalImportCancelCheck): Promise<null> => call("local_import_cancel_check", { args }),
  localImportExecute: (args: LocalImportExecute): Promise<LocalImportStarted> => call("local_import_execute", { args }),
  localImportPreview: (args: LocalImportScope): Promise<LocalImportSample> => call("local_import_preview", { args }),
  localImportStart: (args: LocalImportStart): Promise<LocalImportStarted> => call("local_import_start", { args }),
  localImportControl: (args: LocalImportControl): Promise<null> => call("local_import_control", { args }),
  localImportUndo: (args: LocalImportUndoArgs): Promise<LocalImportUndo> => call("local_import_undo", { args }),
  ehtagStatus: (): Promise<EhtagStatus> => call("ehtag_status"),
  ehtagUpdate: (): Promise<EhtagStatus> => call("ehtag_update"),
  tagsChange: (args: TagsChangeArgs): Promise<TagsChange> => call("tags_change", { args }),
  localVocabulary: (args: LocalMappingList): Promise<LocalVocabulary> => call("local_vocabulary", { args }),
  localMappingList: (args: LocalMappingList): Promise<Array<LocalMapping>> => call("local_mapping_list", { args }),
  localMappingSave: (args: LocalMappingSave): Promise<Array<LocalMapping>> => call("local_mapping_save", { args }),
  onlineTagsMapList: (args: OnlineListArgs): Promise<Array<OnlineTag>> => call("online_tags_map_list", { args }),
  metadataRefsList: (args: WorkArgs): Promise<Array<WorkOnlineRefDto>> => call("metadata_refs_list", { args }),
  metadataSearch: (args: MetadataSearchArgs): Promise<MetadataSearchResult> => call("metadata_search", { args }),
  metadataPreview: (args: MetadataPreviewArgs): Promise<MetadataPreviewDto> => call("metadata_preview", { args }),
  metadataApply: (args: MetadataApplyArgs): Promise<MetadataApplyResult> => call("metadata_apply", { args }),
  gallerySearch: (args: GallerySearchArgs): Promise<Array<GalleryCandidate>> => call("gallery_search", { args }),
  galleryFetch: (args: GalleryFetchArgs): Promise<boolean> => call("gallery_fetch", { args }),
  onlineTagsMapSet: (args: OnlineMapArgs): Promise<null> => call("online_tags_map_set", { args }),
  tagAliasesList: (): Promise<Array<TagAliasDto>> => call("tag_aliases_list"),
  tagAliasesUpsert: (args: TagAliasUpsertArgs): Promise<TagAliasDto> => call("tag_aliases_upsert", { args }),
  tagAliasesDelete: (args: TagAliasDeleteArgs): Promise<null> => call("tag_aliases_delete", { args }),
  foldersList: (args: FoldersArgs): Promise<Array<FolderNodeDto>> => call("folders_list", { args }),
  folderRuleSet: (args: FolderRuleArgs): Promise<JobId> => call("folder_rule_set", { args }),
  editionTrash: (args: EditionArgs): Promise<null> => call("edition_trash", { args }),
  editionOpen: (args: EditionArgs): Promise<OpenEditionResult> => call("edition_open", { args }),
  editionPreview: (args: EditionArgs): Promise<OpenEditionResult> => call("edition_preview", { args }),
  editionReveal: (args: EditionArgs): Promise<null> => call("edition_reveal", { args }),
  pagesReveal: (args: ProgressArgs): Promise<null> => call("pages_reveal", { args }),
  adsReasons: (args: EditionArgs): Promise<Array<AdReason>> => call("ads_reasons", { args }),
  adsRemovalPreview: (args: EditionArgs): Promise<AdRemoval> => call("ads_removal_preview", { args }),
  adsRemovePages: (args: AdRemoval): Promise<number> => call("ads_remove_pages", { args }),
  adsPages: (args: EditionArgs): Promise<Array<number>> => call("ads_pages", { args }),
  adsCheck: (args: EditionArgs): Promise<Array<number>> => call("ads_check", { args }),
  adsMark: (args: ProgressArgs): Promise<Array<number>> => call("ads_mark", { args }),
  adsUnmark: (args: ProgressArgs): Promise<Array<number>> => call("ads_unmark", { args }),
  adsSettings: (): Promise<AdSettings> => call("ads_settings"),
  adsEnable: (args: AdEnableArgs): Promise<null> => call("ads_enable", { args }),
  adsDelete: (args: AdDeleteArgs): Promise<null> => call("ads_delete", { args }),
  adsExport: (): Promise<string> => call("ads_export"),
  adsImport: (args: AdImportArgs): Promise<null> => call("ads_import", { args }),
  adsScan: (): Promise<null> => call("ads_scan"),
  adsCancel: (): Promise<null> => call("ads_cancel"),
  pagesInfo: (args: ProgressArgs): Promise<PageInfo> => call("pages_info", { args }),
  pagesCopyTo: (args: PageCopyArgs): Promise<PageCopyResult> => call("pages_copy_to", { args }),
  pagesOpenCopyDir: (args: PageCopyResult): Promise<null> => call("pages_open_copy_dir", { args }),
  progressSet: (args: ProgressArgs): Promise<null> => call("progress_set", { args }),
  favoritesAdd: (args: ProgressArgs): Promise<FavoriteDto> => call("favorites_add", { args }),
  favoritesRemove: (args: FavoriteArgs): Promise<null> => call("favorites_remove", { args }),
  favoritesList: (args: FavoritesListArgs): Promise<FavoritesPage> => call("favorites_list", { args }),
  favoritesOfEdition: (args: EditionArgs): Promise<Array<FavoritePage>> => call("favorites_of_edition", { args }),
  favoritesOpen: (args: FavoriteArgs): Promise<FavoriteTarget | null> => call("favorites_open", { args }),
  historyList: (args: HistoryArgs): Promise<HistoryPage> => call("history_list", { args }),
  historyDelete: (args: HistoryDeleteArgs): Promise<null> => call("history_delete", { args }),
  historyClear: (): Promise<null> => call("history_clear"),
  readingTagsGet: (args: WorkArgs): Promise<ReadingSnapshot> => call("reading_tags_get", { args }),
  readingTagsSubmit: (args: ReadingSubmitArgs): Promise<ReadingOutcome> => call("reading_tags_submit", { args }),
  readingTagsManagement: (): Promise<ReadingSettings> => call("reading_tags_management"),
  readingTagsConfigure: (args: ReadingConfigureArgs): Promise<ReadingSettings> => call("reading_tags_configure", { args }),
  suggestionsSummary: (): Promise<SuggestionsSummaryDto> => call("suggestions_summary"),
  suggestionsList: (args: SuggestionsListArgs): Promise<SuggestionsPage> => call("suggestions_list", { args }),
  suggestionsForWork: (args: WorkArgs): Promise<Array<SuggestionDto>> => call("suggestions_for_work", { args }),
  suggestionsAccept: (args: SuggestionIdsArgs): Promise<number> => call("suggestions_accept", { args }),
  suggestionsAcceptNonLocal: (args: SuggestionIdsArgs): Promise<number> => call("suggestions_accept_non_local", { args }),
  suggestionsReject: (args: SuggestionIdsArgs): Promise<number> => call("suggestions_reject", { args }),
  suggestionsAcceptWhere: (args: SuggestionsFilterArgs): Promise<number> => call("suggestions_accept_where", { args }),
  suggestionsRebuild: (): Promise<JobId> => call("suggestions_rebuild"),
  pageProbe: (args: PageProbeArgs): Promise<ErrorCode | null> => call("page_probe", { args }),
  coversSetViewport: (args: ViewportArgs): Promise<null> => call("covers_set_viewport", { args }),
  jobsSummary: (): Promise<JobsSummary> => call("jobs_summary"),
  jobsSetPaused: (args: PauseArgs): Promise<null> => call("jobs_set_paused", { args }),
  backupSettings: (): Promise<BackupSettings> => call("backup_settings"),
  backupConfigure: (args: BackupSettings): Promise<BackupSettings> => call("backup_configure", { args }),
  backupCreate: (args: UiPreferences): Promise<BackupFile> => call("backup_create", { args }),
  backupPreview: (args: BackupPath): Promise<BackupPreview> => call("backup_preview", { args }),
  backupRestore: (args: RestoreBackupArgs): Promise<null> => call("backup_restore", { args }),
  backupStartup: (): Promise<BackupStartup> => call("backup_startup"),
  backupPreferences: (args: UiPreferences): Promise<null> => call("backup_preferences", { args }),
  remotePermissionsGet: (): Promise<RemotePermissionsDto> => call("remote_permissions_get"),
  remotePermissionsSet: (args: RemotePermissionsArgs): Promise<RemotePermissionsDto> => call("remote_permissions_set", { args }),
  remoteStatus: (): Promise<RemoteServerStatus> => call("remote_status"),
  remoteSettingsSet: (args: RemoteSettingsArgs): Promise<RemoteSettingsResult> => call("remote_settings_set", { args }),
  remotePinReveal: (args: RemotePinRevealArgs): Promise<RemotePinResult> => call("remote_pin_reveal", { args }),
  remotePinRegenerate: (args: RemotePinRegenerateArgs): Promise<RemoteSettingsResult> => call("remote_pin_regenerate", { args }),
  remotePairingCreate: (args: RemotePairingArgs): Promise<RemotePairingDto> => call("remote_pairing_create", { args }),
  remoteSessionsList: (): Promise<Array<RemoteSessionDto>> => call("remote_sessions_list"),
  remoteSessionsRevoke: (args: RemoteRevokeArgs): Promise<number> => call("remote_sessions_revoke", { args }),
  settingsGet: (): Promise<Settings> => call("settings_get"),
  settingsSet: (args: Settings): Promise<Settings> => call("settings_set", { args }),
  duplicatesList: (args: DuplicatesListArgs): Promise<Array<DuplicateGroup>> => call("duplicates_list", { args }),
  duplicatesIgnore: (args: DuplicatesIgnoreArgs): Promise<null> => call("duplicates_ignore", { args }),
  duplicatesUnignore: (args: DuplicatesUnignoreArgs): Promise<null> => call("duplicates_unignore", { args }),
  statsOverview: (args: StatsArgs): Promise<StatsOverview> => call("stats_overview", { args }),
};

export const EVENTS = {
  updateProgress: "update:progress",
  scanProgress: "scan:progress",
  scanFinished: "scan:finished",
  glossUpdated: "gloss:updated",
  favoritesChanged: "favorites:changed",
  libraryChanged: "library:changed",
  suggestionsChanged: "suggestions:changed",
  thumbReady: "thumb:ready",
  jobsSummary: "jobs:summary",
  volumeChanged: "volume:changed",
  appServices: "app:services",
  appCloseRequested: "app:close-requested",
} as const;

export type EventPayloads = {
  [EVENTS.updateProgress]: UpdateProgressEvent;
  [EVENTS.scanProgress]: ScanProgress;
  [EVENTS.scanFinished]: ScanSummary;
  [EVENTS.glossUpdated]: GlossUpdated;
  [EVENTS.favoritesChanged]: null;
  [EVENTS.libraryChanged]: LibraryChanged;
  [EVENTS.suggestionsChanged]: SuggestionsChanged;
  [EVENTS.thumbReady]: ThumbReady;
  [EVENTS.jobsSummary]: JobsSummary;
  [EVENTS.volumeChanged]: VolumeDto;
  [EVENTS.appServices]: ServicesStatus;
  [EVENTS.appCloseRequested]: null;
};

export function onEvent<K extends keyof EventPayloads>(
  name: K,
  handler: (payload: EventPayloads[K]) => void,
): Promise<() => void> {
  return listenRaw(name, handler);
}
