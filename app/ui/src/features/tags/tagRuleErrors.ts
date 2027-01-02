import { isIpcError } from "../../ipc";

// 宿主按操作返回固定提示或带固定前缀的详情。只识别已核实的完整文案，
// 不能替换用户输入的关键词、标签名或拼接的冲突归属信息。
const conflictDetails = new Map([
  [
    "关联记录冲突：标签或名称对照已变化，请刷新后重新选择",
    "标签或名称规则已变化，请刷新后重新选择",
  ],
  [
    "标签或名称对照已变化，请刷新后重新选择",
    "标签或名称规则已变化，请刷新后重新选择",
  ],
  ["关联记录冲突：已有相同写法的别名", "已有相同写法的模糊关键词"],
  ["关联记录冲突：原词对照仍引用这个标签", "次级 Tag 仍引用这个标签"],
  [
    "关联记录冲突：别名、原词对照或原词偏好仍引用这个标签",
    "模糊关键词、次级 Tag 或原词偏好仍引用这个标签",
  ],
  [
    "这个名称已设为忽略，请先检查别名规则。",
    "这个名称已设为忽略，请先检查模糊关键词规则。",
  ],
  [
    "这个名称已作为其他标签的别名，请先检查别名规则。",
    "这个名称已作为其他标签的模糊关键词，请先检查模糊关键词规则。",
  ],
]);

export function tagRuleError(error: unknown) {
  if (!isIpcError(error)) return error;
  const { code, message, detail } = error;
  if (
    code === "invalid_argument" &&
    detail === "数据库参数无效：别名写法及目标名不能为空"
  )
    return {
      ...error,
      detail: "数据库参数无效：模糊关键词写法及目标名不能为空",
    };
  if (code !== "conflict" || !detail) return error;
  const text = conflictDetails.get(detail);
  if (!text) return error;
  return {
    ...error,
    message: message === detail ? text : message,
    detail: text,
  };
}
