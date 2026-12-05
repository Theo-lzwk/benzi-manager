import { displayPath } from "../components/displays";
import { errorMessage } from "../components/Feedback";
import { commands, type AppInfo } from "../ipc";
import { useFeedback } from "../state/feedback";
import { closeActionLabels, useUiPref } from "../state/uiPrefs";
import { useResource } from "../state/useResource";

export function SettingsPage({ info }: { info?: AppInfo }) {
  const settings = useResource(commands.settingsGet);
  const { report } = useFeedback();
  const [closeAction, setCloseAction] = useUiPref("closeAction");
  const logsDirectory =
    info &&
    displayPath(
      info.dataDir.replace(/[\\/]+$/, "") +
        (info.dataDir.includes("\\") ? "\\logs" : "/logs"),
    );
  return (
    <section className="content-page">
      <div className="page-heading">
        <h2>设置</h2>
      </div>
      <dl className="settings-list">
        <dt>
          <label htmlFor="close-action">关闭窗口时</label>
        </dt>
        <dd>
          <select
            id="close-action"
            value={closeAction}
            onChange={(event) => {
              const action = event.target.value;
              if (action === "ask" || action === "tray" || action === "exit")
                setCloseAction(action);
            }}
          >
            <option value="ask">{closeActionLabels.ask}</option>
            <option value="tray">{closeActionLabels.tray}</option>
            <option value="exit">{closeActionLabels.exit}</option>
          </select>
        </dd>
      </dl>
      {info && (
        <dl className="settings-list">
          <dt>数据目录</dt>
          <dd className="path">{displayPath(info.dataDir)}</dd>
          <dt>数据库版本</dt>
          <dd>{info.schemaVersion}</dd>
          <dt>日志目录</dt>
          <dd>
            <div className="path">{logsDirectory}</div>
            <button
              type="button"
              onClick={() => void commands.appOpenLogs().catch(report)}
            >
              打开日志文件夹
            </button>
          </dd>
        </dl>
      )}
      {settings.value ? (
        <dl className="settings-list">
          <dt>扫描线程数</dt>
          <dd>{settings.value.scanThreads ?? "自动"}</dd>
          <dt>缩略图线程数</dt>
          <dd>{settings.value.thumbThreads ?? "自动"}</dd>
          <dt>监控防抖时间</dt>
          <dd>{settings.value.watchQuietSecs} 秒</dd>
          <dt>缩略图尺寸</dt>
          <dd>{settings.value.thumbSize} px</dd>
        </dl>
      ) : (
        <p role="status" className="loading">
          {settings.error ? errorMessage(settings.error) : "正在读取设置…"}
        </p>
      )}
    </section>
  );
}
