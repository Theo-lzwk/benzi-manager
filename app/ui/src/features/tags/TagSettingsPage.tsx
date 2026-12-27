import { useState } from "react";
import { usePageState } from "../../state/pageMemory";
import { commands, type TagDto, type WorkId } from "../../ipc";
import { useResource } from "../../state/useResource";
import { ExistingTags } from "./ExistingTags";
import { LocalImportPanel } from "./LocalImportPanel";
import { OnlineMappings } from "./OnlineMappings";
import { TagAliases } from "./TagAliases";
import { invalidatePreview } from "./PreviewSession";
import { LocalMappings } from "./LocalMappings";
import { Vocabulary } from "../../app/OnlineSettingsGroup";

const tabs = ["自动打 Tag", "已有 Tag", "词库与规则", "任务记录"] as const;
export type TagTab = (typeof tabs)[number];

export function TagSettingsPage({
  onFilterTag,
  libraryRevision,
  refreshSuggestions,
  initialQuery,
  selected = [],
}: {
  onFilterTag: (tag: TagDto) => void;
  libraryRevision: number;
  refreshSuggestions: () => void;
  initialQuery?: string;
  selected?: WorkId[];
}) {
  const [dictionary, setDictionary] = usePageState(
    "tagDictionary",
    "名称对照表",
  );
  const [revision, setRevision] = useState(0);
  const [tab, setTab] = usePageState("tagTab", "自动打 Tag");
  const aliases = useResource(commands.tagAliasesList, revision);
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
            onClick={() => setTab(name)}
          >
            {name}
          </button>
        ))}
      </nav>
      {(tab === "自动打 Tag" || tab === "任务记录") && (
        <LocalImportPanel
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
      )}
      {tab === "词库与规则" && (
        <>
          <div className="tag-presets dictionary-tabs">
            {["名称对照表", "已屏蔽", "别名", "中文词表", "在线对照"].map(
              (name) => (
                <button
                  aria-pressed={dictionary === name}
                  key={name}
                  onClick={() => setDictionary(name)}
                >
                  {name}
                </button>
              ),
            )}
          </div>
          {(dictionary === "名称对照表" || dictionary === "已屏蔽") && (
            <LocalMappings
              key={dictionary}
              onFilterTag={onFilterTag}
              blockedOnly={dictionary === "已屏蔽"}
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
          {dictionary === "在线对照" && (
            <OnlineMappings
              revision={revision + libraryRevision}
              changed={changed}
            />
          )}
        </>
      )}
      {tab === "已有 Tag" && (
        <ExistingTags
          onFilterTag={onFilterTag}
          aliases={aliases.value}
          revision={revision + libraryRevision}
          changed={changed}
        />
      )}
    </section>
  );
}

function Dictionary() {
  const online = useResource(commands.onlineSettingsGet);
  return (
    <section className="tag-settings-panel">
      <Vocabulary disabled={!online.value?.enabled} />
      {!online.value?.enabled && (
        <p className="tag-settings-hint">
          已有词表可离线使用。如需下载，请先在设置中允许在线查找 Tag。
        </p>
      )}
    </section>
  );
}
