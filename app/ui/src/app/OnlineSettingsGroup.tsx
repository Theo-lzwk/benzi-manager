import { useState, useContext, type ReactNode } from "react";
import {
  SettingsGroup,
  SettingsSubgroup,
  SearchingSettings,
  SettingsRow,
  SettingsSwitch,
} from "../components/SettingsCards";
import { Icon } from "../components/Icon";
import { commands, type OnlineSettings } from "../ipc";
import { useFeedback } from "../state/feedback";
import { useResource } from "../state/useResource";

export function Vocabulary({ disabled }: { disabled: boolean }) {
  const status = useResource(commands.ehtagStatus);
  const [busy, setBusy] = useState(false);
  const { report } = useFeedback();
  const info = status.value;
  async function download() {
    setBusy(true);
    try {
      const result = await commands.ehtagUpdate();
      status.update(() => result);
    } catch (e) {
      report(e);
      status.reload();
    } finally {
      setBusy(false);
    }
  }
  return (
    <SettingsRow
      title="中文 Tag 词表"
      description="Tag 词表来自 EhTagTranslation 项目（CC BY-NC-SA 3.0）"
    >
      <div className="vocabulary-status">
        <span role="status">
          {info?.failed ? "下载失败 " : ""}
          {info?.version
            ? "版本 " +
              info.version +
              " · " +
              new Date(info.downloadedAt ?? 0).toLocaleString()
            : info?.failed
              ? ""
              : info
                ? "未下载"
                : status.error
                  ? "读取失败"
                  : "读取中…"}
        </span>
        <button
          type="button"
          disabled={disabled || busy || !info}
          onClick={() => void download()}
        >
          <Icon name={info?.version ? "refresh" : "arrowDown"} />
          {busy ? "下载中…" : info?.version ? "更新" : "下载"}
        </button>
        {status.error && (
          <button type="button" onClick={status.reload}>
            <Icon name="refresh" />
            重试读取词表
          </button>
        )}
      </div>
    </SettingsRow>
  );
}
export function OnlineSettingsGroup({
  children,
}: {
  children?: (onlineEnabled: boolean | undefined) => ReactNode;
}) {
  const searching = useContext(SearchingSettings);
  const resource = useResource(commands.onlineSettingsGet);
  const s = resource.value;
  const { report } = useFeedback();
  const [busy, setBusy] = useState(false);
  async function save(change: Partial<OnlineSettings>) {
    if (!s) return;
    setBusy(true);
    try {
      const result = await commands.onlineSettingsSet({ ...s, ...change });
      resource.update(() => result);
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <SettingsGroup
      id="online"
      icon="settings"
      title="在线 Tag"
      description="E-Hentai 查找与中文 Tag 词表"
    >
      <SettingsSubgroup
        id="online"
        summary="允许在线查找 Tag"
        parent={
          <SettingsRow
            title="允许在线查找 Tag"
            description="打开后，可以在作品详情里从 E-Hentai 查找 Tag。只在你点按钮时联网，只发送作品标题或画廊链接。"
          >
            {resource.error ? (
              <button type="button" onClick={resource.reload}>
                重试读取设置
              </button>
            ) : (
              <SettingsSwitch
                label="允许在线查找 Tag"
                checked={!!s?.enabled}
                disabled={!s || busy}
                onChange={(enabled) => void save({ enabled })}
              />
            )}
          </SettingsRow>
        }
      >
        {s && (s.enabled || searching) && (
          <>
            <Vocabulary disabled={!s.enabled} />
            <SettingsRow
              title="新 Tag 名称"
              description="没有中文译名时使用原始英文名"
              htmlFor="online-name"
            >
              <select
                id="online-name"
                disabled={busy || !s.enabled}
                value={s.newTagName}
                onChange={(e) => void save({ newTagName: e.target.value })}
              >
                <option value="zh">优先用中文名</option>
                <option value="raw">新 Tag 用原始英文名</option>
              </select>
            </SettingsRow>
            <SettingsRow
              title="内容 Tag 上限"
              description="每次查找最多导入的内容 Tag 数"
              htmlFor="online-limit"
            >
              <select
                id="online-limit"
                disabled={busy || !s.enabled}
                value={s.contentLimit}
                onChange={(e) =>
                  void save({ contentLimit: Number(e.target.value) })
                }
              >
                {[5, 10, 15, 0].map((n) => (
                  <option key={n} value={n}>
                    {n || "全部"}
                  </option>
                ))}
              </select>
            </SettingsRow>
          </>
        )}
        {children?.(s?.enabled)}
      </SettingsSubgroup>
    </SettingsGroup>
  );
}
