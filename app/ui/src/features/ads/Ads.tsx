import { Icon } from "../../components/Icon";
import { Modal } from "../../components/Feedback";
import { useAdRemoval } from "./useAdRemoval";
import { useContext, useEffect, useCallback, useRef, useState } from "react";
import {
  SearchingSettings,
  SettingsGroup,
  SettingsSubgroup,
  SettingsRow,
  SettingsSwitch,
} from "../../components/SettingsCards";
import { commands, pageUrl, type EditionId } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { useSettingsGroup } from "../../state/uiPrefs";

export function HiddenAds({
  editionId,
  allowRemoval = false,
  rev,
  onLoad,
  onChange,
}: {
  editionId: EditionId;
  allowRemoval?: boolean;
  rev: string;
  onLoad?: (id: EditionId, result: number[] | (() => void)) => void;
  onChange?: (id: EditionId, pages: number[]) => void;
}) {
  const { report } = useFeedback();
  const load = useCallback(
    () => commands.adsReasons({ editionId }),
    [editionId],
  );
  const pages = useResource(load);
  const removal = useAdRemoval(
    editionId,
    () => {
      pages.update(() => []);
      onChange?.(editionId, []);
    },
    undefined,
    pages.reload,
  );
  useEffect(() => {
    if (pages.value)
      onLoad?.(
        editionId,
        pages.value.map(({ page }) => page),
      );
    else if (pages.error) onLoad?.(editionId, pages.reload);
  }, [editionId, pages.value, pages.error, pages.reload, onLoad]);
  if (!pages.value?.length) return null;
  async function reject(page: number) {
    try {
      const remaining = await commands.adsUnmark({ editionId, page });
      pages.update(
        () => pages.value?.filter(({ page }) => remaining.includes(page)) ?? [],
      );
      onChange?.(editionId, remaining);
    } catch (error) {
      report(error);
    }
  }
  return (
    <details>
      <summary>已隐藏 {pages.value.length} 页广告</summary>
      {allowRemoval && (
        <>
          <button
            className="danger"
            style={{ marginBlock: 10 }}
            type="button"
            disabled={removal.busy}
            onClick={removal.start}
          >
            删除广告页
          </button>
          {removal.dialog}
        </>
      )}
      <div style={{ display: "flex", gap: 12, flexWrap: "wrap" }}>
        {pages.value.map(({ page, reason }) => (
          <div key={page}>
            <img
              loading="lazy"
              width={96}
              height={128}
              style={{ objectFit: "contain", display: "block" }}
              src={pageUrl(editionId, page, rev)}
              alt={`第 ${page + 1} 页`}
            />
            <div>
              {
                {
                  qr: "二维码",
                  filename: "文件名",
                  run: "前后都是广告",
                  signature: "指纹",
                  manual: "手工标记",
                }[reason]
              }
            </div>
            <button
              type="button"
              disabled={removal.busy}
              onClick={() => void reject(page)}
            >
              不是广告
            </button>
          </div>
        ))}
      </div>
    </details>
  );
}

export function AdPreferences() {
  const searching = useContext(SearchingSettings);
  const [expanded] = useSettingsGroup("ads");
  return (
    <SettingsGroup
      id="ads"
      icon="blockedImage"
      title="广告页"
      description="自动识别、检查作品和管理指纹库"
    >
      {(expanded || searching) && <AdControls />}
    </SettingsGroup>
  );
}

export function AdControls() {
  const settings = useResource(commands.adsSettings);
  const { report, notify } = useFeedback();
  const [showSignatures, setShowSignatures] = useState(false);
  const file = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  async function run(task: () => Promise<unknown>, message?: string) {
    setBusy(true);
    try {
      await task();
      settings.reload();
      if (message) notify(message);
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }
  async function download() {
    const json = await commands.adsExport();
    const a = document.createElement("a");
    a.href = URL.createObjectURL(
      new Blob([json], { type: "application/json" }),
    );
    a.download = "ad-signatures.json";
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }
  if (!settings.value)
    return <p role="status">{settings.error?.message ?? "正在读取指纹库…"}</p>;
  const { enabled, qr, signatures } = settings.value;
  return (
    <>
      <SettingsSubgroup
        id="ads"
        summary="自动识别广告页"
        parent={
          <SettingsRow
            title="自动识别广告页"
            description="扫描或打开作品时检查前 3 页和后 10 页。隐藏广告页不会修改文件。"
          >
            <SettingsSwitch
              label="自动识别广告页"
              checked={enabled}
              disabled={busy}
              onChange={(enabled) =>
                void run(() => commands.adsEnable({ enabled, qr }))
              }
            />
          </SettingsRow>
        }
      >
        <SettingsRow
          title="用二维码识别广告页"
          description="在末尾 10 页检查二维码，跳过白名单网站。"
        >
          <SettingsSwitch
            label="用二维码识别广告页"
            checked={qr}
            disabled={busy}
            onChange={(qr) =>
              void run(() => commands.adsEnable({ enabled, qr }))
            }
          />
        </SettingsRow>
        <SettingsRow
          title="检查全部作品"
          description="可在状态栏暂停或继续后台任务。"
        >
          <button
            type="button"
            disabled={busy}
            onClick={() => void run(commands.adsScan, "已安排检查")}
          >
            检查全部作品
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void run(commands.adsCancel, "已取消检查")}
          >
            取消检查
          </button>
        </SettingsRow>
        <SettingsRow
          title={`指纹库（${signatures.length}）`}
          trailing={
            <button
              className="icon-action"
              aria-label="显示更多"
              title="显示更多"
              type="button"
              disabled={!signatures.length}
              onClick={() => setShowSignatures(true)}
            >
              <Icon name="next" />
            </button>
          }
          description="导入时按汉化组名称匹配，删除指纹不会取消手工标记。"
        >
          <button
            type="button"
            disabled={busy}
            onClick={() => void run(download)}
          >
            导出指纹库
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => file.current?.click()}
          >
            导入指纹库
          </button>
          <input
            hidden
            ref={file}
            aria-label="指纹库 JSON"
            type="file"
            accept=".json,application/json"
            onChange={(event) => {
              const selected = event.target.files?.[0];
              event.target.value = "";
              if (selected)
                void run(
                  async () =>
                    commands.adsImport({ json: await selected.text() }),
                  "已导入指纹库",
                );
            }}
          />
        </SettingsRow>
      </SettingsSubgroup>
      {showSignatures && (
        <Modal
          title="广告页指纹库"
          className="signature-dialog"
          onClose={() => setShowSignatures(false)}
        >
          <header>
            <h2>广告页指纹库</h2>
            <button
              className="icon-action"
              aria-label="关闭"
              title="关闭"
              type="button"
              onClick={() => setShowSignatures(false)}
            >
              <Icon name="close" />
            </button>
          </header>
          {!signatures.length && <p>暂无指纹</p>}
          <ul>
            {signatures.map((s) => (
              <li key={s.id}>
                {s.sampleEditionId !== null && s.samplePage !== null && (
                  <img
                    loading="lazy"
                    width={60}
                    height={80}
                    style={{ objectFit: "contain" }}
                    alt="样例页"
                    src={pageUrl(
                      s.sampleEditionId,
                      s.samplePage,
                      s.createdAt.toString(16),
                    )}
                  />
                )}
                <div>
                  <strong>{s.group ?? "未关联汉化组"}</strong>
                  <p>
                    命中 {s.hits} 次 · {new Date(s.createdAt).toLocaleString()}
                  </p>
                </div>
                <button
                  className="icon-action danger"
                  aria-label="删除"
                  title="删除"
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await commands.adsDelete({ id: s.id });
                      settings.update((current) => ({
                        ...current,
                        signatures: current.signatures.filter(
                          ({ id }) => id !== s.id,
                        ),
                      }));
                    })
                  }
                >
                  <Icon name="trash" />
                </button>
              </li>
            ))}
          </ul>
        </Modal>
      )}
    </>
  );
}
