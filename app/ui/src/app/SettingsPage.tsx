import { useId, useState } from "react";
import { displayPath } from "../components/displays";
import { ConfirmDialog, errorMessage } from "../components/Feedback";
import { commands, type AppInfo } from "../ipc";
import { useFeedback } from "../state/feedback";
import {
  closeActionLabels,
  defaultListColumns,
  resetUiPrefs,
  uiPrefValues,
  useListColumns,
  useUiPref,
  type PrefName,
  type PrefValue,
} from "../state/uiPrefs";
import { useResource } from "../state/useResource";
import { BackendSettings } from "./BackendSettings";

function PrefControl<K extends PrefName>({
  name,
  label,
  labels,
}: {
  name: K;
  label: string;
  labels: Record<PrefValue<K>, string>;
}) {
  const id = useId();
  const [value, setValue] = useUiPref(name);
  const options: readonly PrefValue<K>[] = uiPrefValues[name];
  return (
    <fieldset className="pref-control" data-pref={name}>
      <legend>{label}</legend>
      <div className="pref-options">
        {options.map((option) => (
          <label key={option}>
            <input
              type="radio"
              name={id}
              value={option}
              checked={value === option}
              onChange={() => setValue(option)}
            />
            {labels[option]}
          </label>
        ))}
      </div>
    </fieldset>
  );
}

export function SettingsPage({
  info,
  onReset,
}: {
  info?: AppInfo;
  onReset: () => void;
}) {
  const settings = useResource(commands.settingsGet);
  const { report } = useFeedback();
  const [confirm, setConfirm] = useState(false);
  const [, setColumns] = useListColumns();
  const logsDirectory =
    info &&
    displayPath(
      info.dataDir.replace(/[\\/]+$/, "") +
        (info.dataDir.includes("\\") ? "\\logs" : "/logs"),
    );
  const logs = (
    <>
      {logsDirectory && <p className="path">{logsDirectory}</p>}
      <button
        type="button"
        onClick={() => void commands.appOpenLogs().catch(report)}
      >
        打开日志文件夹
      </button>
    </>
  );

  return (
    <section className="content-page settings-page">
      <div className="page-heading">
        <h2>设置</h2>
      </div>
      <section className="settings-group">
        <h3>常规</h3>
        <PrefControl
          name="theme"
          label="主题"
          labels={{ dark: "深色", light: "浅色" }}
        />
        <PrefControl
          name="closeAction"
          label="关闭窗口时"
          labels={closeActionLabels}
        />
      </section>
      <section className="settings-group">
        <h3>资料库显示</h3>
        <PrefControl
          name="coverFit"
          label="封面显示方式"
          labels={{ crop: "裁切", contain: "完整" }}
        />
        <PrefControl
          name="gridDensity"
          label="封面密度"
          labels={{ auto: "自动", "5": "5", "6": "6", "8": "8" }}
        />
        <div className="settings-field" data-pref="listColumns">
          <span>列表列</span>
          <button type="button" onClick={() => setColumns(defaultListColumns)}>
            恢复默认列
          </button>
        </div>
      </section>
      <section className="settings-group">
        <h3>阅读器</h3>
        <PrefControl
          name="reader.direction"
          label="阅读方向"
          labels={{ ltr: "从左到右", rtl: "从右到左" }}
        />
        <PrefControl
          name="reader.fit"
          label="适应方式"
          labels={{
            window: "适应窗口",
            width: "适应宽度",
            original: "原始大小",
          }}
        />
        <PrefControl
          name="reader.spread"
          label="页面布局"
          labels={{ single: "单页", double: "双页" }}
        />
        <PrefControl
          name="reader.coverAlone"
          label="封面单独"
          labels={{ true: "开启", false: "关闭" }}
        />
        <PrefControl
          name="reader.animation"
          label="翻页动画"
          labels={{ true: "开启", false: "关闭" }}
        />
        <PrefControl
          name="reader.pinned"
          label="固定工具栏"
          labels={{ true: "开启", false: "关闭" }}
        />
      </section>
      {settings.value ? (
        <BackendSettings initial={settings.value} logs={logs} />
      ) : settings.error ? (
        <>
          <div role="alert">
            <p>{errorMessage(settings.error)}</p>
            <button type="button" onClick={settings.reload}>
              重试
            </button>
          </div>
          <section className="settings-group">
            <h3>日志</h3>
            {logs}
          </section>
        </>
      ) : (
        <p role="status" className="loading">
          正在读取设置…
        </p>
      )}
      <section className="settings-group">
        <h3>关于</h3>
        <dl className="settings-about">
          <dt>版本</dt>
          <dd>{info?.version ?? __APP_VERSION__}</dd>
          <dt>数据目录</dt>
          <dd className="path">{info ? displayPath(info.dataDir) : "—"}</dd>
          <dt>数据库版本</dt>
          <dd>{info?.schemaVersion ?? "—"}</dd>
        </dl>
      </section>
      <button type="button" onClick={() => setConfirm(true)}>
        恢复界面偏好默认值
      </button>
      {confirm && (
        <ConfirmDialog
          title="恢复界面偏好默认值"
          message="主题、资料库显示、筛选和阅读器等界面偏好将恢复默认值。"
          action="恢复默认值"
          onCancel={() => setConfirm(false)}
          onConfirm={() => {
            resetUiPrefs();
            onReset();
            setConfirm(false);
          }}
        />
      )}
    </section>
  );
}
