import { useState } from "react";
import { readSettings, updateSettings } from "../../app/settingsStorage";
import { ConfirmDialog } from "../../components/Feedback";
import { SettingsSwitch } from "../../components/SettingsCards";
import { commands, type TagNamespace } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { namespaces, tagNames } from "../detail/tagNames";
import { useSuggestionAction } from "../suggestions/suggestionActions";

// 这里只处理小批量已有建议。大库转到待确认页，避免无上限扫描或只接受不完整的快照。
async function existingIds(namespace: TagNamespace) {
  const ids = new Set<number>();
  let cursor: number | null = null;
  for (let page = 0; page < 10; page++) {
    const { works, next } = await commands.suggestionsList({
      namespace,
      highOnly: false,
      cursor,
      limit: 100,
    });
    for (const { items } of works) {
      for (const item of items) {
        if (
          item.namespace !== namespace ||
          !["filename", "title", "online"].includes(item.origin)
        )
          continue;
        if (!Number.isSafeInteger(item.id) || item.id <= 0) return null;
        ids.add(item.id);
        if (ids.size > 1000) return null;
      }
    }
    if (next === null) return [...ids];
    if (cursor !== null && next >= cursor) return null;
    cursor = next;
  }
  return null;
}

export function AutoAcceptSettings({ refresh }: { refresh: () => void }) {
  const settings = useResource(readSettings);
  const { report, notify } = useFeedback();
  const { busy, run } = useSuggestionAction();
  const [saving, setSaving] = useState(false);
  const [confirm, setConfirm] = useState<{
    namespace: TagNamespace;
    ids: number[];
  }>();
  const enabled = settings.value?.suggestAutoAccept;

  async function toggle(namespace: TagNamespace, enabled: boolean) {
    setSaving(true);
    try {
      const applied = await updateSettings((current) => ({
        ...current,
        suggestAutoAccept: namespaces.filter((name) =>
          name === namespace
            ? enabled
            : current.suggestAutoAccept.includes(name),
        ),
      }));
      settings.update(() => applied);
      if (enabled && applied.suggestAutoAccept.includes(namespace)) {
        const ids = await existingIds(namespace);
        if (!ids)
          notify("已有建议较多或列表已变化，请到「Tag 管理 → 待确认」处理。");
        else if (ids.length) setConfirm({ namespace, ids });
      }
    } catch (error) {
      report(error);
      settings.reload();
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="tag-settings-panel">
      <h3>文件名与在线建议</h3>
      <p className="tag-settings-hint">
        开关立即生效，自动接受此分类的新建议。本地元数据另按分类规则处理。
      </p>
      {enabled ? (
        <ul className="auto-accept-list">
          {namespaces.map((name) => (
            <li key={name}>
              <span>{tagNames[name]}</span>
              <SettingsSwitch
                label={tagNames[name]}
                checked={enabled.includes(name)}
                disabled={saving || busy || confirm !== undefined}
                onChange={(checked) => void toggle(name, checked)}
              />
            </li>
          ))}
        </ul>
      ) : settings.error ? (
        <button type="button" onClick={settings.reload}>
          重试读取设置
        </button>
      ) : (
        <p role="status">正在读取设置…</p>
      )}
      {confirm && (
        <ConfirmDialog
          title={`${tagNames[confirm.namespace]}的待确认建议`}
          message={`同时接受已查到的 ${confirm.ids.length} 条文件名与在线建议吗？本地元数据待选项不受影响。`}
          action="接受"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => {
            setConfirm(undefined);
            void run(
              // 后端在同一事务里再次检查来源。快照之后的新建议不在确认范围内。
              () => commands.suggestionsAcceptNonLocal({ ids: confirm.ids }),
              confirm.ids.length,
              refresh,
            );
          }}
        />
      )}
    </section>
  );
}
