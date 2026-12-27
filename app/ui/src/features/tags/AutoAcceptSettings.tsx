import { useState } from "react";
import { readSettings, updateSettings } from "../../app/settingsStorage";
import { ConfirmDialog } from "../../components/Feedback";
import { SettingsSwitch } from "../../components/SettingsCards";
import { commands, type TagNamespace } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { namespaces, tagNames } from "../detail/tagNames";
import { useSuggestionAction } from "../suggestions/suggestionActions";

export function AutoAcceptSettings({ refresh }: { refresh: () => void }) {
  const settings = useResource(readSettings);
  const { report } = useFeedback();
  const { busy, run } = useSuggestionAction();
  const [saving, setSaving] = useState(false);
  const [confirm, setConfirm] = useState<{
    namespace: TagNamespace;
    count: number;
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
        const summary = await commands.suggestionsSummary();
        const count =
          summary.byNamespace.find((row) => row.namespace === namespace)
            ?.count ?? 0;
        if (count > 0) setConfirm({ namespace, count });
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
      <h3>自动接受</h3>
      <p className="tag-settings-hint">
        开启后，自动接受该命名空间新识别的 Tag 建议。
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
          message={`同时接受现有的 ${confirm.count} 条吗？`}
          action="接受"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => {
            setConfirm(undefined);
            void run(
              () =>
                commands.suggestionsAcceptWhere({
                  namespace: confirm.namespace,
                  highOnly: false,
                }),
              confirm.count,
              refresh,
            );
          }}
        />
      )}
    </section>
  );
}
