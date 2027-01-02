import { useLayoutEffect, useRef, useState } from "react";
import { toIpcError, type TagNamespace } from "../../ipc";
import { tagRuleError } from "../tags/tagRuleErrors";
import { departing } from "../../state/departure";
import { inspectCreation, type Addition } from "./tagAddition";
import { displayTagName, namespaces, tagNames } from "./tagNames";

type Snapshot = Awaited<ReturnType<typeof inspectCreation>>;

type Props = {
  name: string;
  scope: TagNamespace | null;
  cancel: () => void;
  submit: (choice: Addition) => void;
};

// 切换字面或前缀后重挂核对，旧的分类、请求和确认不能跨模式继续。
export function NewTagReview({
  name,
  scope,
  literal,
  ...actions
}: Props & { literal?: string }) {
  const [full, setFull] = useState(!name);
  return (
    <div className="new-tag-review" role="group" aria-label="核对新标签">
      {literal && name && (
        <label>
          新建写法
          <select
            value={full ? "literal" : "prefix"}
            onChange={(e) => setFull(e.target.value === "literal")}
          >
            <option value="prefix">分类前缀（只用冒号后）</option>
            <option value="literal">完整写法（含冒号）</option>
          </select>
        </label>
      )}
      <Check
        key={full ? "literal" : "prefix"}
        {...actions}
        name={full && literal ? literal : name}
        scope={full ? null : scope}
        alternate={full ? name : literal}
      />
    </div>
  );
}
function Check({
  name,
  alternate,
  scope,
  cancel,
  submit,
}: Props & { alternate?: string }) {
  const [category, choose] = useState(scope);
  const [preview, show] = useState<Snapshot>();
  const [problem, warn] = useState("");
  const [checking, setChecking] = useState(true);
  const [retry, reload] = useState(0);
  const live = useRef(false);
  const categoryField = useRef<HTMLSelectElement>(null);
  const back = useRef<HTMLButtonElement>(null);
  const checkingAgain = useRef(false);
  const same = preview?.formal.find((t) => t.namespace === category);

  function failure(error: unknown) {
    const err = toIpcError(tagRuleError(error));
    warn(
      "未能核对同名、模糊关键词和原词。" +
        ((err.code === "conflict" && err.detail) || err.message),
    );
    show(undefined);
    setChecking(false);
  }

  useLayoutEffect(() => {
    live.current = true;
    categoryField.current?.focus();
    let active = true;
    void inspectCreation(name, alternate).then(
      (result) => {
        if (!active) return;
        show(result);
        setChecking(false);
      },
      (error) => {
        if (active) failure(error);
      },
    );
    return () => {
      active = false;
      live.current = false;
    };
  }, [name, alternate, retry]);

  async function confirm() {
    if (
      !category ||
      !preview ||
      same ||
      checking ||
      checkingAgain.current ||
      departing()
    )
      return;
    checkingAgain.current = true;
    back.current?.focus({ preventScroll: true });
    setChecking(true);
    try {
      const latest = await inspectCreation(name, alternate);
      if (!live.current) return;
      if (latest.stamp !== preview.stamp || departing()) {
        show(latest);
        warn("标签、规则或窗口状态已变化，请重新核对。");
        return;
      }
      submit({ kind: "create", tag: { name, namespace: category } });
    } catch (error) {
      if (live.current) failure(error);
    } finally {
      checkingAgain.current = false;
      if (live.current) setChecking(false);
    }
  }

  return (
    <>
      <strong>新建「{name}」</strong>
      <label>
        新建分类
        <select
          ref={categoryField}
          disabled={checking && !!preview}
          value={category ?? ""}
          onChange={(e) =>
            choose(namespaces.find((n) => n === e.target.value) ?? null)
          }
        >
          <option value="">请选择分类</option>
          {namespaces.map((n) => (
            <option key={n} value={n}>
              {tagNames[n]}
            </option>
          ))}
        </select>
      </label>
      {checking && <span role="status">正在核对同名、模糊关键词和原词…</span>}
      {problem && <span role="alert">{problem}</span>}
      {preview && preview.warnings.length > 0 && (
        <div className="tag-warning-list" tabIndex={0}>
          {preview.warnings.map((message, i) => (
            <div key={i}>{message}</div>
          ))}
        </div>
      )}
      {same ? (
        <strong>
          此分类已有「{displayTagName(same.namespace, same.name)}
          」，请返回选择已有标签。
        </strong>
      ) : (
        !!preview?.warnings.length && (
          <span>仍要单独新建？本次不会修改原有规则。</span>
        )
      )}
      <div className="tag-add-actions">
        <button ref={back} type="button" onClick={cancel}>
          取消新建
        </button>
        {!preview && !checking ? (
          <button
            type="button"
            onClick={() => {
              warn("");
              setChecking(true);
              reload((x) => x + 1);
            }}
          >
            重试核对
          </button>
        ) : (
          <button
            type="button"
            data-tag-direct-write=""
            className="primary"
            disabled={!preview || checking || !category || !!same}
            onClick={() => void confirm()}
          >
            确认新建{category && " · " + tagNames[category]}
          </button>
        )}
      </div>
    </>
  );
}
