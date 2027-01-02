import { LibraryDefaults } from "../features/libraries/LibraryDefaults";
import { displayVersion } from "./displayVersion";

import { accentLabels } from "../theme/accent";
import { UpdateSection } from "./UpdateSection";
import { buildPerfSummary, resetPerfStats } from "../state/perfDiag";
import { SettingsSearch } from "./SettingsSearch";
import { useId, useState } from "react";
import { displayPath } from "../components/displays";
import { ConfirmDialog, errorMessage } from "../components/Feedback";
import {
  SettingsGroup,
  SettingsSubgroup,
  SettingsRow,
  SettingsSwitch,
} from "../components/SettingsCards";
import { refreshGloss } from "../components/GlossTitle";
import { PruneMissingButton } from "../features/roots/RootsPage";
import { useIpcEvent } from "../state/useIpcEvent";
import { commands, EVENTS, type GlossSource, type AppInfo } from "../ipc";
import { useFeedback } from "../state/feedback";
import {
  closeActionLabels,
  defaultListColumns,
  resetUiPrefs,
  uiPrefValues,
  useListColumns,
  usePreloadSeconds,
  useUiPref,
  type PrefName,
  type PrefValue,
} from "../state/uiPrefs";
import { useResource } from "../state/useResource";
import { RemoteSettingsGroup } from "./RemoteSettingsGroup";
import { BackupSettingsGroup } from "./BackupSettingsGroup";
import { Icon } from "../components/Icon";

import type { PluginsStateDto } from "../ipc";
import { OfflinePacksGroup } from "./OfflinePacksGroup";
import { OnlineSettingsGroup } from "./OnlineSettingsGroup";
import { BackendSettings } from "./BackendSettings";
import { readSettings } from "./settingsStorage";

function PrefControl<K extends PrefName>({
  name,
  label,
  description,
  labels,
}: {
  name: K;
  label: string;
  description: string;
  labels: Record<PrefValue<K>, string>;
}) {
  const id = useId();
  const [value, setValue] = useUiPref(name);
  const options: readonly PrefValue<K>[] = uiPrefValues[name];
  return (
    <SettingsRow
      title={label}
      description={description}
      pref={name}
      labelledBy={id}
      descriptionId={id + "-description"}
    >
      <div
        className="pref-options"
        role="group"
        aria-labelledby={id}
        aria-describedby={id + "-description"}
      >
        {options.map((option) => (
          <label key={option}>
            <input
              type="radio"
              name={id}
              value={option}
              checked={value === option}
              onChange={() => setValue(option)}
            />
            {name === "accent" && (
              <span
                aria-hidden="true"
                className="accent-swatch"
                style={{ backgroundColor: option }}
              />
            )}
            {labels[option]}
          </label>
        ))}
      </div>
    </SettingsRow>
  );
}

function PrefSwitch({
  name,
  label,
  description,
}: {
  name:
    | "app.autoCheckUpdate"
    | "sharpCorners"
    | "hideMissing"
    | "diag.perfEnabled"
    | "settings.treeStyle"
    | "edition.confirmDelete"
    | "ads.confirmDelete"
    | "duplicates.confirmDelete"
    | "display.titleOnly"
    | "display.fullTitles"
    | "search.expandIp"
    | "reader.coverAlone"
    | "reader.animation"
    | "reader.showAds"
    | "reader.pinned";
  label: string;
  description: string;
}) {
  const [value, setValue] = useUiPref(name);
  return (
    <SettingsRow title={label} description={description} pref={name}>
      <SettingsSwitch
        label={label}
        checked={value === "true"}
        onChange={(on) => setValue(on ? "true" : "false")}
      />
    </SettingsRow>
  );
}

function PreloadControl() {
  const [seconds, setSeconds] = usePreloadSeconds();
  // 编辑 30、50 等数值时，首位命中预设也要保留输入框。
  const [draft, setDraft] = useState<string>();
  const custom = draft !== undefined || ![-1, 0, 3, 5].includes(seconds);
  return (
    <>
      <select
        id="preload-seconds"
        value={custom ? "custom" : seconds}
        onChange={({ currentTarget }) => {
          setDraft(undefined);
          setSeconds(
            currentTarget.value === "custom" ? 10 : Number(currentTarget.value),
          );
        }}
      >
        <option value="-1">立刻加载</option>
        <option value="0">永不加载</option>
        <option value="3">3 秒</option>
        <option value="5">5 秒</option>
        <option value="custom">自定义</option>
      </select>
      {custom && (
        <input
          className="preload-custom"
          type="number"
          aria-label="自定义预加载秒数"
          min={1}
          max={300}
          value={draft ?? seconds}
          onChange={({ currentTarget }) => {
            setDraft(currentTarget.value);
            if (currentTarget.validity.valid && currentTarget.valueAsNumber > 0)
              setSeconds(currentTarget.valueAsNumber);
          }}
          onBlur={() => setDraft(undefined)}
        />
      )}
    </>
  );
}

export function SettingsPage({
  updates,
  info,
  onOpenTags,
  onReset,
}: {
  info?: AppInfo;
  updates?: React.ReactNode;
  onOpenTags?: (tab?: "阅读中标签") => void;
  onReset: () => void;
}) {
  const settings = useResource(readSettings);
  const roots = useResource(commands.rootsList);
  useIpcEvent(EVENTS.libraryChanged, roots.reload);
  const missingCount = roots.value?.reduce(
    (sum, root) => sum + root.missingCount,
    0,
  );
  const gloss = useResource(commands.glossSettingsGet);
  const [enabled, setEnabled] = useUiPref("display.katakanaGloss");
  const [treeStyle] = useUiPref("settings.treeStyle");
  const [busy, setBusy] = useState(false);
  const source = gloss.value?.source ?? "google";
  async function saveGloss(on: boolean, next: GlossSource) {
    setBusy(true);
    try {
      const saved = await commands.glossSettingsSet({
        enabled: on,
        source: next,
      });
      gloss.update(() => saved);
      setEnabled(saved.enabled ? "true" : "false");
      refreshGloss();
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  async function clearGloss() {
    setBusy(true);
    try {
      await commands.glossCacheClear();
      refreshGloss();
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  const { report, notify } = useFeedback();
  const [confirm, setConfirm] = useState(false);
  const [, setColumns] = useListColumns();
  const logsDirectory =
    info &&
    displayPath(
      info.dataDir.replace(/[\\/]+$/, "") +
        (info.dataDir.includes("\\") ? "\\logs" : "/logs"),
    );
  async function copySummary() {
    try {
      await navigator.clipboard.writeText(buildPerfSummary());
      notify("已复制匿名性能摘要");
    } catch {
      report(new Error("复制匿名性能摘要失败，请检查剪贴板权限"));
    }
  }
  const logs = (
    <>
      <SettingsSubgroup
        id="perf"
        summary="本地性能诊断"
        parent={
          <PrefSwitch
            name="diag.perfEnabled"
            label="本地性能诊断"
            description="仅在本地内存统计耗时与缓存命中，不含标题、路径或文件名，默认关闭。"
          />
        }
      >
        <SettingsRow
          title="性能统计"
          description="摘要仅包含匿名统计和运行环境信息。"
        >
          <button type="button" onClick={copySummary}>
            复制匿名性能摘要
          </button>
          <button
            type="button"
            onClick={() => {
              resetPerfStats();
              notify("已重置性能统计");
            }}
          >
            重置统计
          </button>
        </SettingsRow>
      </SettingsSubgroup>
      <SettingsRow
        title="日志文件夹"
        description={
          logsDirectory ? (
            <span className="path">{logsDirectory}</span>
          ) : (
            "查看应用日志文件"
          )
        }
      >
        <button
          type="button"
          onClick={() => void commands.appOpenLogs().catch(report)}
        >
          打开日志文件夹
        </button>
      </SettingsRow>
    </>
  );

  return (
    <section data-tree-style={treeStyle} className="content-page settings-page">
      <SettingsSearch>
        <SettingsGroup
          id="general"
          icon="settings"
          title="常规"
          description="主题、外观材质和窗口关闭行为"
        >
          <LibraryDefaults />
          <PrefControl
            name="theme"
            label="主题"
            description="选择应用的配色"
            labels={{ dark: "深色", light: "浅色" }}
          />
          <PrefControl
            name="accent"
            label="主题色"
            description="用于按钮、图标和选中项，默认为活力黄"
            labels={accentLabels}
          />
          <PrefControl
            name="surfaceStyle"
            label="外观材质"
            description="亚克力实时透出并模糊后方窗口与桌面，云母随桌面壁纸取色；柔光渐变保留内置渐变玻璃效果"
            labels={{
              acrylic: "亚克力玻璃",
              mica: "云母玻璃",
              gradient: "柔光渐变",
              solid: "纯色",
            }}
          />
          <PrefSwitch
            name="sharpCorners"
            label="FCK 圆角"
            description="将软件内所有圆角（含窗口四角）统一改为直角"
          />
          <PrefControl
            name="closeAction"
            label="关闭窗口时"
            description="选择关闭主窗口后的操作"
            labels={closeActionLabels}
          />
          <PrefSwitch
            name="settings.treeStyle"
            label="分组引导线缩进"
            description="子设置项缩进并显示左侧细引导线，关闭则使用紧凑平铺布局"
          />{" "}
        </SettingsGroup>
        <SettingsGroup
          id="library"
          icon="library"
          title="资料库显示"
          description="封面墙和列表的显示选项"
        >
          <PrefSwitch
            name="hideMissing"
            label="隐藏失效文件"
            description="开启后资料库默认不显示已丢失的文件，清除筛选时仍保持隐藏；可在筛选栏主动切换到「失效」查看。"
          />
          <SettingsRow
            title="清理失效记录及缩略图"
            description="从索引中移除已丢失的文件记录并清理其缩略图缓存，不会修改硬盘上的任何文件。"
          >
            {missingCount !== undefined ? (
              <PruneMissingButton
                rootId={null}
                count={missingCount}
                reload={roots.reload}
              />
            ) : roots.error ? (
              <button type="button" onClick={roots.reload}>
                重试读取失效记录
              </button>
            ) : (
              "正在读取…"
            )}
          </SettingsRow>
          <PrefSwitch
            name="ads.confirmDelete"
            label="删除广告页前确认"
            description="删除广告页前显示版本路径、页码和回收方式。"
          />
          <PrefSwitch
            name="duplicates.confirmDelete"
            label="删除重复作品前确认"
            description="移到 Windows 回收站前显示版本信息并请求确认。"
          />
          <PrefSwitch
            name="edition.confirmDelete"
            label="移到回收站前确认"
            description="关闭后按 Delete 键或菜单移到回收站将不再弹窗确认（文件仍会移入 Windows 回收站）"
          />
          <PrefControl
            name="duplicates.size"
            label="对比缩略图大小"
            description="重复作品对比视图的页面缩略图大小"
            labels={{ small: "小", medium: "中", large: "大" }}
          />
          <PrefControl
            name="coverFit"
            label="封面显示方式"
            description="裁切封面以填满方格，或显示完整封面"
            labels={{ crop: "裁切", contain: "完整" }}
          />
          <PrefControl
            name="gridDensity"
            label="封面密度"
            description="设置封面墙每行显示的封面数"
            labels={{ auto: "自动", "5": "5", "6": "6", "8": "8" }}
          />
          <SettingsRow
            title="详情页预加载缩略图"
            htmlFor="preload-seconds"
            description="在详情页停留指定秒数后，后台加载当前版本的全部缩略图。"
          >
            <PreloadControl />
          </SettingsRow>
          <PrefSwitch
            name="display.titleOnly"
            label="净化标题（隐藏括号内 Tag）"
            description="隐藏资料库与最近看过的封面卡片底栏，保留封面和标题。"
          />
          <PrefSwitch
            name="display.fullTitles"
            label="显示完整标题"
            description="封面墙标题最多显示 6 行，列表标题最多显示 3 行。"
          />
          <PrefSwitch
            name="search.expandIp"
            label="搜索包括关联原作"
            description="例如搜『明日方舟』也会找到 Arknights、アークナイツ、Arknights: Endfield，以及你给 Tag 加的其他名字。"
          />
          <SettingsSubgroup
            id="gloss"
            summary="片假名终结者"
            parent={
              <SettingsRow
                keywords="注音 Google"
                pref="display.katakanaGloss"
                title="片假名终结者"
                description="在标题里的片假名上方用小字标出英文意思，只用于显示，不影响 Tag 和搜索。"
              >
                {gloss.error ? (
                  <button type="button" onClick={gloss.reload}>
                    重试读取注音设置
                  </button>
                ) : (
                  <SettingsSwitch
                    label="片假名终结者"
                    checked={enabled === "true"}
                    disabled={!gloss.value || busy}
                    onChange={(on) => void saveGloss(on, source)}
                  />
                )}
              </SettingsRow>
            }
          >
            <SettingsRow
              keywords="片假名"
              title="注音来源"
              description={
                source === "google"
                  ? "只把标题里的片假名词发给 Google 翻译，查过的词保存在本机，不会重复发送。没有网络时改用本地词典。"
                  : "使用本机的 JMdict 词典。"
              }
            >
              <select
                aria-label="注音来源"
                disabled={!gloss.value || busy || enabled !== "true"}
                value={source}
                onChange={(e) =>
                  void saveGloss(
                    true,
                    e.target.value === "google" ? "google" : "dictionary",
                  )
                }
              >
                <option value="dictionary">本地词典（离线）</option>
                <option value="google">Google 翻译（联网）</option>
              </select>
            </SettingsRow>
            <SettingsRow
              title="注音缓存"
              description="清除后，再次使用 Google 翻译时会重新查询。"
            >
              <button
                type="button"
                disabled={busy}
                onClick={() => void clearGloss()}
              >
                清除注音缓存
              </button>
            </SettingsRow>
          </SettingsSubgroup>
          <SettingsRow
            title="列表列"
            description="恢复资料库列表的默认列和顺序"
            pref="listColumns"
          >
            <button
              type="button"
              onClick={() => setColumns(defaultListColumns)}
            >
              恢复默认列
            </button>
          </SettingsRow>
        </SettingsGroup>
        <SettingsGroup
          id="reader"
          icon="doublePage"
          title="阅读器"
          description="翻页方向、缩放和页面布局"
        >
          <PrefControl
            name="reader.direction"
            label="阅读方向"
            description="设置阅读顺序和翻页方向"
            labels={{ ltr: "从左到右", rtl: "从右到左" }}
          />
          <PrefControl
            name="reader.fit"
            label="适应方式"
            description="设置页面图片在窗口中的缩放方式"
            labels={{
              window: "适应窗口",
              width: "适应宽度",
              original: "原始大小",
            }}
          />
          <PrefControl
            name="reader.spread"
            label="页面布局"
            description="每次显示一页或两页"
            labels={{ single: "单页", double: "双页" }}
          />
          <PrefSwitch
            name="reader.coverAlone"
            label="封面单独"
            description="双页阅读时，封面独占一页"
          />
          <PrefSwitch
            name="reader.animation"
            label="翻页动画"
            description="翻页时显示过渡动画"
          />
          <PrefSwitch
            name="reader.showAds"
            label="显示广告页"
            description="翻页和页数统计包含标为广告的页面"
          />
          <PrefSwitch
            name="reader.pinned"
            label="固定工具栏"
            description="普通阅读时始终显示工具栏"
          />
          <PrefControl
            name="reader.sideButtons"
            label="鼠标侧键"
            description="返回时后退键关闭当前层，翻页时两个侧键跟随阅读方向"
            labels={{ back: "返回", page: "翻页" }}
          />
        </SettingsGroup>
        {onOpenTags && (
          <SettingsGroup
            id="tags"
            icon="tag"
            title="Tag 管理"
            description="本地元数据、阅读中标签与批次撤销"
          >
            <SettingsRow
              title="本地元数据"
              description="从作品附带文件提取 Tag，可先抽样查看差异"
            >
              <button type="button" onClick={() => onOpenTags()}>
                打开 Tag 设置
              </button>
            </SettingsRow>
            <SettingsRow
              title="阅读中标签"
              description="管理本库的阅读模式、自动采纳授权、常用和屏蔽"
            >
              <button type="button" onClick={() => onOpenTags("阅读中标签")}>
                管理阅读标签
              </button>
            </SettingsRow>
          </SettingsGroup>
        )}
        <OnlinePermissions />
        <OfflinePacksGroup />
        <RemoteSettingsGroup />
        <BackupSettingsGroup />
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
            <SettingsGroup
              id="logs"
              icon="file"
              title="日志"
              description="日志详细程度和存放位置"
            >
              {logs}
            </SettingsGroup>
          </>
        ) : (
          <p role="status" className="loading">
            正在读取设置…
          </p>
        )}
        <SettingsGroup
          id="about"
          icon="alert"
          title="关于与更新"
          description="应用版本、数据目录和数据库版本"
        >
          <SettingsRow
            title="词典"
            description="片假名释义来自 JMdict（EDRDG），CC BY-SA 4.0"
          >
            {null}
          </SettingsRow>
          <SettingsRow title="版本" description="当前应用版本">
            {displayVersion(info?.version)}
          </SettingsRow>
          <SettingsRow title="数据目录" description="设置与数据库的存放位置">
            <span className="path">
              {info ? displayPath(info.dataDir) : "—"}
            </span>
            <button
              type="button"
              onClick={() => void commands.appOpenDataDir().catch(report)}
            >
              打开目录
            </button>
          </SettingsRow>
          <SettingsRow title="运行模式" description="当前应用的部署方式">
            {info?.installMode === "installed"
              ? "安装版"
              : info?.installMode === "portable"
                ? "便携版"
                : "—"}
          </SettingsRow>
          <PrefSwitch
            name="app.autoCheckUpdate"
            label="启动时自动检查更新"
            description="启动后访问 GitHub 检查新版本，手动确认后才会下载。"
          />
          <SettingsRow title="软件更新" description="检查并安装正式版本">
            {updates ?? <UpdateSection />}
          </SettingsRow>
          <SettingsRow title="数据库版本" description="当前数据库结构版本">
            {info?.schemaVersion ?? "—"}
          </SettingsRow>
        </SettingsGroup>
      </SettingsSearch>
      <button
        type="button"
        disabled={busy || !gloss.value}
        onClick={() => setConfirm(true)}
      >
        恢复界面偏好默认值
      </button>
      {confirm && (
        <ConfirmDialog
          title="恢复界面偏好默认值"
          message="将重置本库的显示、筛选和阅读偏好，清除本库的主题覆盖并关闭本库注音。删除和标签操作将重新要求确认。全局设置和其他资料库保持不变。"
          action="恢复默认值"
          onCancel={() => setConfirm(false)}
          onConfirm={async () => {
            setConfirm(false);
            if (enabled === "true" || gloss.value?.enabled) {
              setBusy(true);
              try {
                const saved = await commands.glossSettingsSet({
                  enabled: false,
                  source,
                });
                gloss.update(() => saved);
              } catch (e) {
                report(e);
                return;
              } finally {
                setBusy(false);
              }
            }
            resetUiPrefs();
            refreshGloss();
            onReset();
          }}
        />
      )}
    </section>
  );
}

function OnlinePermissions() {
  const resource = useResource(commands.pluginsList);
  return (
    <OnlineSettingsGroup>
      {(onlineEnabled) =>
        resource.value ? (
          <PluginEditor
            initial={resource.value}
            onlineEnabled={onlineEnabled}
            onSave={(saved) => resource.update(() => saved)}
          />
        ) : resource.error ? (
          <button onClick={resource.reload}>重试读取来源</button>
        ) : null
      }
    </OnlineSettingsGroup>
  );
}

function validProxy(value: string) {
  if (!value) return true;
  try {
    const url = new URL(value);
    return (
      /^https?:\/\/[^/\s]/i.test(value) &&
      !/[\s\\?#]/.test(value) &&
      !!url.hostname &&
      !url.username &&
      !url.password &&
      url.pathname === "/" &&
      url.port !== "0"
    );
  } catch {
    return false;
  }
}
function PluginEditor({
  initial,
  onlineEnabled,
  onSave,
}: {
  initial: PluginsStateDto;
  onlineEnabled: boolean | undefined;
  onSave: (state: PluginsStateDto) => void;
}) {
  const [sources, setSources] = useState(initial.plugins);
  const [timeout, setTimeoutValue] = useState(String(initial.timeoutSecs));
  const [proxy, setProxy] = useState(initial.proxyUrl ?? "");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const { report } = useFeedback();
  const seconds = Number(timeout);
  const invalid =
    !Number.isInteger(seconds) || seconds < 5 || seconds > 60
      ? "请求超时须为 5 到 60 秒的整数"
      : !validProxy(proxy.trim())
        ? "代理地址须为 HTTP 或 HTTPS 地址，例如 http://127.0.0.1:8080"
        : "";
  function move(index: number, delta: number) {
    const next = [...sources];
    const [item] = next.splice(index, 1);
    next.splice(index + delta, 0, item);
    setSources(next);
    setMessage("");
  }
  async function save() {
    setBusy(true);
    setMessage("");
    try {
      const saved = await commands.pluginsSetConfig({
        sources: sources.map(({ id, enabled }) => ({ id, enabled })),
        timeoutSecs: seconds,
        proxyUrl: proxy.trim() || null,
      });
      setSources(saved.plugins);
      setTimeoutValue(String(saved.timeoutSecs));
      setProxy(saved.proxyUrl ?? "");
      onSave(saved);
      setMessage("来源设置已保存");
    } catch (e) {
      report(e);
      setMessage("保存失败，请检查来源设置后重试");
    } finally {
      setBusy(false);
    }
  }
  return (
    <fieldset className="plugin-editor" disabled={busy}>
      <legend>来源权限与优先级</legend>
      {onlineEnabled === false && <p>已关闭联网，不会向任何来源发请求</p>}
      {sources.map((p, i) => (
        <SettingsRow
          key={p.id}
          title={p.name}
          description={
            <>
              <span className="plugin-capabilities">
                {p.supportsSearch && <span>搜索</span>}
                {p.supportsDirectLookup && <span>直查</span>}
              </span>
              {p.offline ? (
                "仅本地查询（不联网），不受联网总开关限制"
              ) : (
                <>允许域名 · {p.allowedHosts.join("、")}</>
              )}
            </>
          }
        >
          <SettingsSwitch
            label={p.name}
            checked={p.enabled}
            onChange={(enabled) => {
              setSources(
                sources.map((s) => (s.id === p.id ? { ...s, enabled } : s)),
              );
              setMessage("");
            }}
          />
          <button
            type="button"
            className="icon-action"
            aria-label={"上移 " + p.name}
            title={"上移 " + p.name}
            disabled={i === 0}
            onClick={() => move(i, -1)}
          >
            <Icon name="arrowUp" />
          </button>
          <button
            type="button"
            className="icon-action"
            aria-label={"下移 " + p.name}
            title={"下移 " + p.name}
            disabled={i === sources.length - 1}
            onClick={() => move(i, 1)}
          >
            <Icon name="arrowDown" />
          </button>
        </SettingsRow>
      ))}
      <SettingsRow
        title="请求超时（秒）"
        description="5 到 60 秒"
        htmlFor="plugin-timeout"
      >
        <input
          id="plugin-timeout"
          type="number"
          min={5}
          max={60}
          value={timeout}
          onChange={(e) => {
            setTimeoutValue(e.target.value);
            setMessage("");
          }}
        />
      </SettingsRow>
      <SettingsRow
        title="本地代理地址"
        description="支持 HTTP 或 HTTPS，留空直连"
        htmlFor="plugin-proxy"
      >
        <input
          id="plugin-proxy"
          placeholder="http://127.0.0.1:8080"
          value={proxy}
          onChange={(e) => {
            setProxy(e.target.value);
            setMessage("");
          }}
        />
      </SettingsRow>
      <div className="plugin-save">
        {invalid ? (
          <span role="alert">{invalid}</span>
        ) : (
          <span role="status">{message}</span>
        )}
        <button type="button" disabled={!!invalid} onClick={() => void save()}>
          保存来源设置
        </button>
      </div>
    </fieldset>
  );
}
