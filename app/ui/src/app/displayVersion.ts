// 本地试用只替换界面标识。正式发版时清空试用号，继续读取包版本。
export const trialVersion: string = "0.4.5.1 试用";

export function displayVersion(version?: string) {
  return "v" + (trialVersion || version || __APP_VERSION__);
}
