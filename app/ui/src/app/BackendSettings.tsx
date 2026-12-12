import { AdPreferences } from "../features/ads/Ads";
import { useEffect, useRef, useState, type ReactNode } from "react";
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

const hearts = [0, 1, 2] as const;
const heartFields = ["heart-1", "heart-2", "heart-3"] as const;
type Field = keyof ReturnType<typeof makeDraft>;
type FieldErrors = Partial<Record<Field, string>>;
type Feedback = { errors: FieldErrors; saved: Partial<Record<Field, number>> };
const indexCopyLabel = "在资料库中保存索引副本";
const indexCopyDescription = "library-index-copy-description";

function groupFor(field: Field) {
  if (field === "libraryIndexCopy") return "library-storage";
  if (field === "logLevel") return "logs";
  if (field.startsWith("heart-")) return "ratings";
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
    "heart-1": String(settings.heartRatings[0] / 2),
    "heart-2": String(settings.heartRatings[1] / 2),
    "heart-3": String(settings.heartRatings[2] / 2),
    logLevel: settings.logLevel,
  };
}

function Saved() {
  const [visible, setVisible] = useState(true);
  useEffect(() => {
    const timer = setTimeout(() => setVisible(false), 1500);
    return () => clearTimeout(timer);
  }, []);
  return visible ? (
    <span className="setting-saved" role="status">
      已保存
    </span>
  ) : null;
}

function feedbackFor(field: Field, { errors, saved }: Feedback) {
  if (errors[field])
    return (
      <p role="alert" className="text-danger" id={field + "-error"}>
        {errors[field]}
      </p>
    );
  if (saved[field]) return <Saved key={saved[field]} />;
  return null;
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
  feedback,
  children,
}: {
  name: Field;
  label: ReactNode;
  description: string;
  feedback: Feedback;
  children: ReactNode;
}) {
  return (
    <SettingsRow title={label} description={description} htmlFor={name}>
      {children}
      {feedbackFor(name, feedback)}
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
  // 暂存每项输入。较早的请求完成时只同步已生效值，不覆盖更新的输入。
  const [edits, setEdits] = useState<Partial<ReturnType<typeof makeDraft>>>({});
  const draft = { ...makeDraft(effective), ...edits };
  const [errors, setErrors] = useState<FieldErrors>({});
  const [saved, setSaved] = useState<Feedback["saved"]>({});
  const feedback = { errors, saved };
  const versions = useRef(new Map<Field, number>());
  const pending = useRef(new Map<Field, number>());
  const dirty = useRef(new Set<Field>());
  const [confirm, setConfirm] = useState<{
    name: "thumbSize" | "thumbQuality";
    value: number;
  }>();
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

  function change<K extends Field>(name: K, value: (typeof draft)[K]) {
    versions.current.set(name, (versions.current.get(name) ?? 0) + 1);
    setEdits((old) => ({ ...old, [name]: value }));
    setErrors((old) => ({ ...old, [name]: undefined }));
    setSaved((old) => ({ ...old, [name]: undefined }));
  }

  function discard(name: Field) {
    setEdits((old) => {
      const next = { ...old };
      delete next[name];
      return next;
    });
  }

  async function save(name: Field, edit: (current: Settings) => Settings) {
    const version = versions.current.get(name) ?? 0;
    pending.current.set(name, version);
    try {
      const applied = await updateSettings(edit);
      setEffective(applied);
      if (versions.current.get(name) === version) {
        discard(name);
        setSaved((old) => ({ ...old, [name]: version }));
      }
    } catch (failure) {
      const error = toIpcError(failure);
      let message = errorMessage(error);
      // 后端可能已写盘，随后才报告服务更新失败。
      try {
        setEffective(await readSettings());
      } catch (refreshError) {
        message +=
          "。重新读取设置失败（" +
          errorMessage(toIpcError(refreshError)) +
          "）";
      }
      if (versions.current.get(name) === version) {
        discard(name);
        expandSettingsGroups([groupFor(name)]);
        setErrors((old) => ({ ...old, [name]: message }));
      } else report(failure);
    } finally {
      if (pending.current.get(name) === version) pending.current.delete(name);
    }
  }

  function numberInput(name: Field, min: number, max: number, heart?: number) {
    function commit() {
      if (!dirty.current.delete(name)) return;
      const raw = draft[name];
      const value = Number(raw);
      if (
        !raw ||
        !Number.isInteger(heart === undefined ? value : value * 2) ||
        value < min ||
        value > max
      ) {
        setErrors((old) => ({
          ...old,
          [name]:
            heart === undefined
              ? `请输入 ${min}–${max} 的整数`
              : "请输入 0–10 分，步长为 0.5 分",
        }));
        return;
      }
      if (name === "thumbSize" || name === "thumbQuality") {
        // 同一项还有写入排队时，当前生效值可能马上被替换。
        if (!pending.current.has(name) && value === effective[name])
          discard(name);
        else setConfirm({ name, value });
        return;
      }
      void save(name, (current) => {
        if (heart === undefined) return { ...current, [name]: value };
        const heartRatings: Settings["heartRatings"] = [
          ...current.heartRatings,
        ];
        heartRatings[heart] = value * 2;
        return { ...current, heartRatings };
      });
    }
    return {
      ...inputError(name, errors),
      onChange: (event: React.ChangeEvent<HTMLInputElement>) => {
        dirty.current.add(name);
        change(name, event.currentTarget.value);
      },
      onBlur: commit,
      onKeyDown: (event: React.KeyboardEvent<HTMLInputElement>) => {
        if (event.key === "Enter" && !event.nativeEvent.isComposing) {
          event.preventDefault();
          commit();
        }
      },
    };
  }
  return (
    <>
      <AdPreferences />
      <SettingsGroup
        id="library-storage"
        icon="folder"
        title="资料库"
        toggleLabel="资料库设置"
        description="索引副本"
      >
        <SettingsRow
          title={indexCopyLabel}
          description={
            <>
              在每个根目录下建隐藏文件夹 .benzi
              保存评分、标签和指纹。数据目录丢失后重新添加根目录时可以恢复。这是程序唯一会写入资料库的地方。
              <br />
              打开后会立即写入，可以在『根目录』页看到每个根目录的保存时间。
            </>
          }
          descriptionId={indexCopyDescription}
        >
          <SettingsSwitch
            label={indexCopyLabel}
            checked={draft.libraryIndexCopy}

            aria-invalid={errors.libraryIndexCopy ? true : undefined}
            aria-describedby={
              errors.libraryIndexCopy
                ? `${indexCopyDescription} libraryIndexCopy-error`
                : indexCopyDescription
            }
            onChange={(libraryIndexCopy) => {
              change("libraryIndexCopy", libraryIndexCopy);
              void save("libraryIndexCopy", (current) => ({
                ...current,
                libraryIndexCopy,
              }));
            }}
          />
          {feedbackFor("libraryIndexCopy", feedback)}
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
              feedback={feedback}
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
                value={draft[name]}
                {...numberInput(name, 0, 10, index)}
              />
            </SettingField>
          );
        })}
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
            feedback={feedback}
          >
            {auto ? (
              <select
                id={name}
                value={draft[name]}

                {...inputError(name, errors)}
                onChange={(event) => {
                  const raw = event.currentTarget.value;
                  change(name, raw);
                  void save(name, (current) => ({
                    ...current,
                    [name]: raw === "" ? null : Number(raw),
                  }));
                }}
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

                {...numberInput(name, min, max)}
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
          feedback={feedback}
        >
          <select
            id="logLevel"
            value={draft.logLevel}

            {...inputError("logLevel", errors)}
            onChange={(event) => {
              const logLevel =
                event.currentTarget.value === "debug" ? "debug" : "info";
              change("logLevel", logLevel);
              void save("logLevel", (current) => ({ ...current, logLevel }));
            }}
          >
            <option value="info">普通</option>
            <option value="debug">详细</option>
          </select>
        </SettingField>
        {logs}
      </SettingsGroup>

      {confirm && (
        <ConfirmDialog
          title="重新生成封面"
          message="所有封面会重新生成，可能需要几分钟。继续吗？"
          action="继续"
          onCancel={() => {
            discard(confirm.name);
            setConfirm(undefined);
          }}
          onConfirm={() => {
            setConfirm(undefined);
            void save(confirm.name, (current) => ({
              ...current,
              [confirm.name]: confirm.value,
            }));
          }}
        />
      )}
    </>
  );
}
