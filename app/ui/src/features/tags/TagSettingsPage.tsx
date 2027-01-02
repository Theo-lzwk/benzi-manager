import type { PrepareRemoval } from "../library/useLibraryFilters";
import { BlockContext, useBlockWrites, type BlockWrites } from "./BlockWrites";
import {
  useCallback,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import { Icon } from "../../components/Icon";
import { useNameSearch, usePageState } from "../../state/pageMemory";
import { commands, type TagDto, type WorkId } from "../../ipc";
import { useResource } from "../../state/useResource";
import { ExistingTags } from "./ExistingTags";
import { LocalImportPanel } from "./LocalImportPanel";
import { OnlineMappings } from "./OnlineMappings";
import { TagAliases } from "./TagAliases";
import { invalidatePreview } from "./PreviewSession";
import { LocalMappings } from "./LocalMappings";
import { Vocabulary } from "../../app/OnlineSettingsGroup";
import { ReadingManagement } from "./ReadingManagement";

const tabs = [
  "自动打 Tag",
  "阅读中标签",
  "词库与规则",
  "待确认",
  "任务记录",
] as const;
export type TagTab = (typeof tabs)[number] | "已有 Tag";

const sections = {
  名称对照表: ["Tag管理", "tag"],
  屏蔽管理: ["屏蔽管理", "block"],
  中文词表: ["中文词表", "article"],
  在线对照: ["在线对照", "onlineLookup"],
} as const;
export type DictionarySection =
  keyof typeof sections | "已有 Tag" | "别名" | "已屏蔽";

type Props = {
  openReadingLink: (section?: "名称对照表" | "屏蔽管理") => void;
  returnToReading: () => boolean;
  onFilterTag: (tag: TagDto) => void;
  libraryRevision: number;
  refreshSuggestions: () => void;
  prepareRemoval?: PrepareRemoval;
  pendingCount?: number;
  pendingPage?: ReactNode;
  initialQuery?: string;
  selected?: WorkId[];
};

export function TagSettingsPage({
  writes,
  ...props
}: Props & { writes?: BlockWrites }) {
  const session = useBlockWrites(writes);
  return (
    <BlockContext.Provider value={session}>
      <Settings {...props} session={session} />
    </BlockContext.Provider>
  );
}

function Settings({
  openReadingLink,
  returnToReading,
  onFilterTag,
  libraryRevision,
  refreshSuggestions,
  prepareRemoval,
  pendingCount = 0,
  pendingPage,
  initialQuery,
  selected = [],
  session,
}: Props & { session: BlockWrites }) {
  const { saving, reading, rawRevision } = useSyncExternalStore(
    session.subscribe,
    session.get,
  );
  const setNameSearch = useNameSearch();
  const [storedTab, setTab] = usePageState("tagTab", "自动打 Tag");
  const tab = storedTab === "已有 Tag" ? "词库与规则" : storedTab;
  const [dictionary, setDictionary] = usePageState("tagDictionary", "已有 Tag");
  function openNameView(
    view: "名称对照表" | "已有 Tag" | "别名",
    query?: string,
  ) {
    if (query !== undefined && view !== "已有 Tag") setNameSearch(view, query);
    setDictionary(view);
  }
  const [revision, setRevision] = useState(0);
  const currentSection =
    dictionary === "别名" || dictionary === "已有 Tag"
      ? "名称对照表"
      : dictionary === "已屏蔽"
        ? "屏蔽管理"
        : dictionary;
  function showReading() {
    if (!returnToReading()) setTab("阅读中标签");
  }
  const needAliases =
    tab === "词库与规则" &&
    (dictionary === "已有 Tag" || dictionary === "别名");
  const loadAliases = useCallback(
    async () => (needAliases ? commands.tagAliasesList() : undefined),
    [needAliases],
  );
  const aliases = useResource(loadAliases, revision + libraryRevision);
  function changed() {
    invalidatePreview();
    refreshSuggestions();
    setRevision((current) => current + 1);
  }
  return (
    <section className="content-page tag-settings-page">
      <div className="page-heading">
        <h2>Tag 管理</h2>
      </div>
      <nav aria-label="Tag 功能" className="tag-tabs">
        {tabs.map((name) => (
          <button
            key={name}
            aria-current={tab === name ? "page" : undefined}
            onClick={name === "阅读中标签" ? showReading : () => setTab(name)}
          >
            {name}
            {name === "待确认" && pendingCount > 0 && (
              <span className="pending-count">{pendingCount}</span>
            )}
          </button>
        ))}
      </nav>
      {tab === "待确认" && pendingPage}
      {tab === "阅读中标签" && (
        <ReadingManagement
          revision={libraryRevision + revision}
          openRules={() => openReadingLink()}
          openDictionary={openReadingLink}
          changed={refreshSuggestions}
        />
      )}
      {tab === "自动打 Tag" &&
      (saving || reading?.command.kind === "unblock") ? (
        <p role="status">
          正在保存规则，完成后将读取最新设置。
          <button onClick={() => setTab("任务记录")}>查看任务记录</button>
        </p>
      ) : (
        (tab === "自动打 Tag" || tab === "任务记录") && (
          <LocalImportPanel
            rawRevision={rawRevision}
            initialQuery={initialQuery}
            selected={selected}
            records={tab === "任务记录"}
            showDictionary={() => {
              setDictionary("中文词表");
              setTab("词库与规则");
            }}
            showRecords={() => setTab("任务记录")}
            refreshSuggestions={refreshSuggestions}
            revision={revision}
            changed={changed}
          />
        )
      )}
      {tab === "词库与规则" && (
        <>
          <nav aria-label="词库与规则" className="tag-presets dictionary-tabs">
            {(Object.keys(sections) as (keyof typeof sections)[]).map((key) => {
              const [label, icon] = sections[key];
              return (
                <button
                  aria-pressed={currentSection === key}
                  key={key}
                  onClick={() => {
                    if (key === "屏蔽管理" && dictionary === "已屏蔽") return;
                    setDictionary(key === "名称对照表" ? "已有 Tag" : key);
                  }}
                >
                  <Icon name={icon} />
                  {label}
                </button>
              );
            })}
          </nav>
          {(dictionary === "名称对照表" || dictionary === "别名") && (
            <div className="name-switch">
              <button onClick={() => openNameView("已有 Tag")}>
                <Icon name="previous" />
                已有 Tag
              </button>
              <strong>
                {dictionary === "别名" ? "模糊关键词" : "次级 Tag"}
              </strong>
              <button
                onClick={() =>
                  openNameView(dictionary === "别名" ? "名称对照表" : "别名")
                }
              >
                {dictionary === "别名" ? "次级 Tag" : "模糊关键词"}
              </button>
              {dictionary === "名称对照表" && (
                <button
                  className="raw-block-link"
                  onClick={() => setDictionary("已屏蔽")}
                >
                  <Icon name="block" />
                  原词屏蔽
                </button>
              )}
            </div>
          )}
          {(dictionary === "名称对照表" || currentSection === "屏蔽管理") && (
            <LocalMappings
              writes={session}
              refreshSuggestions={refreshSuggestions}
              onFilterTag={onFilterTag}
              blocks={
                currentSection === "屏蔽管理"
                  ? {
                      changed: refreshSuggestions,
                    }
                  : undefined
              }
              revision={revision + libraryRevision}
              changed={changed}
            />
          )}
          {dictionary === "中文词表" && <Dictionary />}
          {dictionary === "别名" && (
            <TagAliases
              aliases={aliases.value}
              failed={!!aliases.error}
              reload={aliases.reload}
              changed={changed}
            />
          )}
          {dictionary === "在线对照" &&
            (saving ? (
              <p role="status">正在保存原词规则，完成后将读取在线对照。</p>
            ) : (
              <OnlineMappings
                revision={revision + libraryRevision}
                changed={changed}
              />
            ))}
        </>
      )}
      {tab === "词库与规则" && dictionary === "已有 Tag" && (
        <ExistingTags
          writes={session}
          refreshSuggestions={refreshSuggestions}
          openNameView={openNameView}
          prepareRemoval={prepareRemoval}
          onFilterTag={onFilterTag}
          aliases={aliases.value}
          revision={revision + libraryRevision + rawRevision}
          changed={changed}
        />
      )}
    </section>
  );
}

function Dictionary() {
  const online = useResource(commands.onlineSettingsGet);
  return (
    <section className="tag-settings-panel vocabulary-panel">
      <Vocabulary disabled={!online.value?.enabled} />
      {!online.value?.enabled && (
        <p className="tag-settings-hint">
          已有词表可离线使用。如需下载，请先在设置中允许在线查找 Tag。
        </p>
      )}
    </section>
  );
}
