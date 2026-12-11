import { useState, type ReactNode } from "react";
import { ConfirmDialog, errorMessage } from "../components/Feedback";
import { Heart } from "../components/Rating";
import {
  SettingsGroup,
  SettingsRow,
  SettingsSwitch,
} from "../components/SettingsCards";
import { commands, toIpcError, type Settings } from "../ipc";
import { useFeedback } from "../state/feedback";
import { expandSettingsGroups } from "../state/uiPrefs";
import { readSettings, updateSettings } from "./settingsStorage";

const scanFields = [
  {
    name: "scanThreads",
    label: "扫描线程数",
    description: "并行扫描作品的线程数",
    min: 1,
    max: 64,
    auto: true,
  },
  {
    name: "thumbThreads",
    label: "封面线程数",
    description: "并行生成封面的线程数",
    min: 1,
    max: 64,
    auto: true,
  },
  {
    name: "watchQuietSecs",
    label: "监控静默秒数",
    description: "文件停止变化后，等待多久开始处理",
    min: 1,
    max: 60,
    auto: false,
  },
  {
    name: "thumbSize",
    label: "封面尺寸",
    description: "生成封面图片的尺寸（像素）",
    min: 128,
    max: 1024,
    auto: false,
  },
  {
    name: "thumbQuality",
    label: "封面质量",
    description: "数值越高，生成的封面越清晰",
    min: 1,
    max: 100,
    auto: false,
  },
] as const;
const threadCounts = Array.from({ length: 64 }, (_, index) => index + 1);

const settingKeys = {
  "library.index_copy": "libraryIndexCopy",
  "scan.threads": "scanThreads",
  "thumbs.threads": "thumbThreads",
  "scan.watch_quiet_secs": "watchQuietSecs",
  "thumbs.size": "thumbSize",
  "thumbs.quality": "thumbQuality",
  "folders.heart_ratings": "heartRatings",
  "log.level": "logLevel",
} as const satisfies Record<string, keyof Settings>;

type ScanField = (typeof scanFields)[number]["name"];
const hearts = [0, 1, 2] as const;
const heartFields = ["heart-1", "heart-2", "heart-3"] as const;
type Field = keyof Settings | (typeof heartFields)[number];
type FieldErrors = Partial<Record<Field, string>>;
type BackendDraft = Omit<Settings, "suggestAutoAccept">;
const indexCopyLabel = "在资料库中保存索引副本";
const indexCopyDescription = "library-index-copy-description";

function groupFor(field: Field) {
  if (field === "libraryIndexCopy") return "library-storage";
  if (field === "logLevel") return "logs";
  if (field === "heartRatings" || field.startsWith("heart-")) return "ratings";
  return "scan";
}

function makeDraft(settings: Settings) {
  return {
    libraryIndexCopy: settings.libraryIndexCopy ?? false,
    scanThreads: String(settings.scanThreads ?? ""),
    thumbThreads: String(settings.thumbThreads ?? ""),
    watchQuietSecs: String(settings.watchQuietSecs),
    thumbSize: String(settings.thumbSize),
    thumbQuality: String(settings.thumbQuality),
    heartRatings: settings.heartRatings.map((score) => String(score / 2)),
    logLevel: settings.logLevel,
  };
}

function fieldError(field: Field, errors: FieldErrors) {
  return (
    errors[field] && (
      <p role="alert" className="text-danger" id={field + "-error"}>
        {errors[field]}
      </p>
    )
  );
}

function inputError(field: Field, errors: FieldErrors) {
  return {
    "aria-invalid": errors[field] ? true : undefined,
    "aria-describedby": errors[field] ? field + "-error" : undefined,
  };
}

function SettingField({
  name,
  label,
  description,
  errors,
  children,
}: {
  name: Field;
  label: ReactNode;
  description: string;
  errors: FieldErrors;
  children: ReactNode;
}) {
  return (
    <SettingsRow title={label} description={description} htmlFor={name}>
      {children}
      {fieldError(name, errors)}
    </SettingsRow>
  );
}

export function BackendSettings({
  initial,
  logs,
}: {
  initial: Settings;
  logs: ReactNode;
}) {
  const [effective, setEffective] = useState(initial);
  const [draft, setDraft] = useState(() => makeDraft(initial));
  const [errors, setErrors] = useState<FieldErrors>({});
  const [failure, setFailure] = useState<string>();
  const [saved, setSaved] = useState(false);
  const [saving, setSaving] = useState(false);
  const [confirm, setConfirm] = useState<BackendDraft>();
  const [rebuilding, setRebuilding] = useState(false);
  const { notify, report } = useFeedback();

  async function rebuildSuggestions() {
    setRebuilding(true);
    try {
      await commands.suggestionsRebuild();
      notify("已开始重新识别");
    } catch (error) {
      report(error);
    } finally {
      setRebuilding(false);
    }
  }

  function clearError(field: Field) {
    setSaved(false);
    setFailure(undefined);
    setErrors((errors) => ({ ...errors, [field]: undefined }));
  }

  function changeScanField(name: ScanField, value: string) {
    setDraft((current) => ({ ...current, [name]: value }));
    clearError(name);
  }

  function restore() {
    setDraft(makeDraft(effective));
    setErrors({});
    setFailure(undefined);
    setSaved(false);
  }

  async function save(args: BackendDraft) {
    setConfirm(undefined);
    setSaving(true);
    try {
      const applied = await updateSettings((current) => ({
        ...args,
        suggestAutoAccept: current.suggestAutoAccept,
      }));
      setEffective(applied);
      setDraft(makeDraft(applied));
      setSaved(true);
    } catch (failure) {
      const error = toIpcError(failure);
      const key = error.detail?.trim();
      const field =
        key && Object.hasOwn(settingKeys, key)
          ? settingKeys[key as keyof typeof settingKeys]
          : undefined;
      const message = field ? undefined : errorMessage(error);
      if (field) {
        expandSettingsGroups([groupFor(field)]);
        setErrors({ [field]: error.message });
      } else setFailure(message);
      try {
        // 只更新「还原」的依据，保留用户输入，错误提示才能对上那一项的值。
        setEffective(await readSettings());
      } catch (refreshError) {
        const refreshMessage = `重新读取设置失败（${errorMessage(toIpcError(refreshError))}）`;
        setFailure(message ? `${message}。${refreshMessage}` : refreshMessage);
      }
    } finally {
      setSaving(false);
    }
  }

  function submit() {
    setSaved(false);
    setFailure(undefined);
    const errors: FieldErrors = {};
    const numbers: Record<ScanField, number> = {
      scanThreads: 0,
      thumbThreads: 0,
      watchQuietSecs: 0,
      thumbSize: 0,
      thumbQuality: 0,
    };
    for (const { name, min, max, auto } of scanFields) {
      const raw = draft[name];
      const value = Number(raw);
      numbers[name] = value;
      if (auto && raw === "") continue;
      if (!raw || !Number.isInteger(value) || value < min || value > max)
        errors[name] = `请输入 ${min}–${max} 的整数`;
    }
    const heartRatings: Settings["heartRatings"] = [0, 0, 0];
    for (const index of hearts) {
      const raw = draft.heartRatings[index];
      const units = Number(raw) * 2;
      heartRatings[index] = units;
      if (!raw || !Number.isInteger(units) || units < 0 || units > 20)
        errors[heartFields[index]] = "请输入 0–10 分，步长为 0.5 分";
    }
    setErrors(errors);
    const invalid = Object.keys(errors) as Field[];
    if (invalid.length) {
      expandSettingsGroups(invalid.map(groupFor));
      return;
    }
    const args: BackendDraft = {
      ...numbers,
      libraryIndexCopy: draft.libraryIndexCopy,
      scanThreads: draft.scanThreads === "" ? null : numbers.scanThreads,
      thumbThreads: draft.thumbThreads === "" ? null : numbers.thumbThreads,
      heartRatings,
      logLevel: draft.logLevel,
    };
    if (
      args.thumbSize !== effective.thumbSize ||
      args.thumbQuality !== effective.thumbQuality
    )
      setConfirm(args);
    else void save(args);
  }

  return (
    <>
      <form
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          if (!saving && !confirm) submit();
        }}
      >
        <SettingsGroup
          id="library-storage"
          icon="folder"
          title="资料库"
          toggleLabel="资料库设置"
          description="索引副本"
        >
          <SettingsRow
            title={indexCopyLabel}
            description="在每个根目录下建隐藏文件夹 .benzi 保存评分、标签和指纹。数据目录丢失后重新添加根目录时可以恢复。这是程序唯一会写入资料库的地方。"
            descriptionId={indexCopyDescription}
          >
            <SettingsSwitch
              label={indexCopyLabel}
              checked={draft.libraryIndexCopy}
              disabled={saving}
              aria-invalid={errors.libraryIndexCopy ? true : undefined}
              aria-describedby={
                errors.libraryIndexCopy
                  ? `${indexCopyDescription} libraryIndexCopy-error`
                  : indexCopyDescription
              }
              onChange={(libraryIndexCopy) => {
                setDraft((current) => ({ ...current, libraryIndexCopy }));
                clearError("libraryIndexCopy");
              }}
            />
            {fieldError("libraryIndexCopy", errors)}
          </SettingsRow>
        </SettingsGroup>
        <SettingsGroup
          id="ratings"
          icon="folder"
          title="文件夹评分"
          description="设置心形标记对应的作品评分"
        >
          {hearts.map((index) => {
            const name = heartFields[index];
            return (
              <SettingField
                key={name}
                name={name}
                errors={errors}
                description={`文件夹标有 ${index + 1} 颗心时使用的分数`}
                label={
                  <span className="settings-hearts">
                    <span className="visually-hidden">
                      {index + 1} 颗心对应分数
                    </span>
                    {hearts.slice(0, index + 1).map((heart) => (
                      <Heart key={heart} fill={1} />
                    ))}
                  </span>
                }
              >
                <input
                  id={name}
                  type="number"
                  min={0}
                  max={10}
                  step={0.5}
                  value={draft.heartRatings[index]}
                  disabled={saving}
                  {...inputError(
                    errors.heartRatings ? "heartRatings" : name,
                    errors,
                  )}
                  onChange={(event) => {
                    const value = event.currentTarget.value;
                    setDraft((current) => ({
                      ...current,
                      heartRatings: current.heartRatings.map((score, i) =>
                        i === index ? value : score,
                      ),
                    }));
                    clearError(name);
                    setErrors((errors) => ({
                      ...errors,
                      heartRatings: undefined,
                    }));
                  }}
                />
              </SettingField>
            );
          })}
          {fieldError("heartRatings", errors)}
        </SettingsGroup>
        <SettingsGroup
          id="scan"
          icon="search"
          title="扫描与封面"
          description="扫描性能、封面生成和标签识别"
        >
          {scanFields.map(({ name, label, description, min, max, auto }) => (
            <SettingField
              key={name}
              name={name}
              label={label}
              description={description}
              errors={errors}
            >
              {auto ? (
                <select
                  id={name}
                  value={draft[name]}
                  disabled={saving}
                  {...inputError(name, errors)}
                  onChange={(event) =>
                    changeScanField(name, event.currentTarget.value)
                  }
                >
                  <option value="">自动</option>
                  {threadCounts.map((count) => (
                    <option key={count} value={count}>
                      {count}
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  id={name}
                  type="number"
                  min={min}
                  max={max}
                  step={1}
                  value={draft[name]}
                  disabled={saving}
                  {...inputError(name, errors)}
                  onChange={(event) =>
                    changeScanField(name, event.currentTarget.value)
                  }
                />
              )}
            </SettingField>
          ))}
          <SettingsRow
            title="重新识别标签"
            description="按内置词典重新识别全部作品的标签建议，已拒绝的不会再出现"
            descriptionId="rebuild-suggestions-description"
          >
            <button
              type="button"
              aria-describedby="rebuild-suggestions-description"
              disabled={rebuilding}
              onClick={() => void rebuildSuggestions()}
            >
              重新识别标签
            </button>
          </SettingsRow>
        </SettingsGroup>
        <SettingsGroup
          id="logs"
          icon="file"
          title="日志"
          description="日志详细程度和存放位置"
        >
          <SettingField
            name="logLevel"
            label="日志级别"
            description="详细级别会记录更多诊断信息"
            errors={errors}
          >
            <select
              id="logLevel"
              value={draft.logLevel}
              disabled={saving}
              {...inputError("logLevel", errors)}
              onChange={(event) => {
                const logLevel =
                  event.currentTarget.value === "debug" ? "debug" : "info";
                setDraft((current) => ({ ...current, logLevel }));
                clearError("logLevel");
              }}
            >
              <option value="info">普通</option>
              <option value="debug">详细</option>
            </select>
          </SettingField>
          {logs}
        </SettingsGroup>
        <div className="settings-actions">
          <button type="submit" className="primary" disabled={saving}>
            保存
          </button>
          <button type="button" disabled={saving} onClick={restore}>
            还原
          </button>
          {saving && <span role="status">正在保存…</span>}
          {saved && <span role="status">设置已保存</span>}
          {failure && (
            <span role="alert" className="text-danger">
              {failure}
            </span>
          )}
        </div>
      </form>
      {confirm && (
        <ConfirmDialog
          title="重新生成封面"
          message="所有封面会重新生成，可能需要几分钟。继续吗？"
          action="继续"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => void save(confirm)}
        />
      )}
    </>
  );
}
