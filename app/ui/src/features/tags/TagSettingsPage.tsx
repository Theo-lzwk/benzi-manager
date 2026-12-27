import { useState } from "react";
import { commands, type TagDto } from "../../ipc";
import { useResource } from "../../state/useResource";
import { AutoAcceptSettings } from "./AutoAcceptSettings";
import { ExistingTags } from "./ExistingTags";
import { OnlineMappings } from "./OnlineMappings";
import { TagAliases } from "./TagAliases";

export function TagSettingsPage({
  onFilterTag,
  libraryRevision,
  refreshSuggestions,
}: {
  onFilterTag: (tag: TagDto) => void;
  libraryRevision: number;
  refreshSuggestions: () => void;
}) {
  const [revision, setRevision] = useState(0);
  const aliases = useResource(commands.tagAliasesList, revision);
  function changed() {
    setRevision((current) => current + 1);
  }
  return (
    <section className="content-page tag-settings-page">
      <div className="page-heading">
        <h2>Tag 设置</h2>
      </div>
      <AutoAcceptSettings refresh={refreshSuggestions} />
      <OnlineMappings revision={revision + libraryRevision} changed={changed} />
      <TagAliases
        aliases={aliases.value}
        failed={!!aliases.error}
        reload={aliases.reload}
        changed={changed}
      />
      <ExistingTags
        onFilterTag={onFilterTag}
        aliases={aliases.value}
        revision={revision + libraryRevision}
        changed={changed}
      />
    </section>
  );
}
