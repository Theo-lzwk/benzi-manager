// Installed in the shared Git directory so switching to an older branch cannot undo the check.
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const [, , mode, arg] = process.argv;
if (mode === "check-install" && arg) process.chdir(arg);

function git(...args) {
  return execFileSync("git", ["--no-replace-objects", ...args], {
    encoding: "utf8", maxBuffer: 32 * 1024 * 1024,
  }).trimEnd();
}
function requireValid(ok, reason) {
  if (!ok) throw new Error(reason);
}

const marker = "benzi-identity.cjs";
function install(write) {
  const dir = git("rev-parse", "--path-format=absolute", "--git-path", "hooks");
  const shared = git("rev-parse", "--path-format=absolute", "--git-common-dir");
  requireValid(path.resolve(dir) === path.resolve(shared, "hooks"), "已有自定义 hooks，请先检查安装位置");
  const script = path.join(dir, marker);
  const files = ["reference-transaction", "pre-push"].map(name => [
    path.join(dir, name),
    '#!/bin/sh\nexec node "$(dirname "$0")/benzi-identity.cjs" ' + name + ' "$@"\n',
  ]);
  const source = fs.readFileSync(__filename, "utf8");
  for (const [file, content] of files) {
    if (fs.existsSync(file)) requireValid(fs.readFileSync(file, "utf8") === content, "已有其他钩子 " + file);
    else requireValid(write, "尚未安装署名检查");
  }
  if (write) {
    const person = git("log", "-1", "--format=%cn <%ce>", "refs/heads/main");
    for (const role of ["AUTHOR", "COMMITTER"]) {
      requireValid(git("var", "GIT_" + role + "_IDENT").startsWith(person + " "), "当前身份与已核验的 main 维护者不符");
    }
    fs.mkdirSync(dir, { recursive: true });
    git("config", "--local", "benzi.maintainer", person);
    fs.writeFileSync(script, source);
    for (const [file, content] of files) fs.writeFileSync(file, content, { mode: 0o755 });
  }
  requireValid(fs.readFileSync(script, "utf8") === source, "请重新安装署名检查");
  git("config", "--local", "--get", "benzi.maintainer");
}

function audit(ids) {
  if (!ids.length) return;
  const person = git("config", "--local", "--get", "benzi.maintainer");
  function check(id, author, committer, message) {
    requireValid(author === person && committer === person, id + " 署名与维护者不符");
    const text = message.normalize("NFKC");
    const credit = /^\s*(?:(?:[\w-]+-by|co[ -]?authored[ -]by|author|committer|model|共同作者|作者|署名|模型|生成工具)\s*:|(?:🤖\s*)?(?:generated|created|written|powered|assisted|developed|implemented|reviewed|made|coded)\s+(?:with|by|using)\b)/im;
    requireValid(!credit.test(text), id + " 含额外署名或自动生成尾注");
  }
  const tips = [];
  for (let id of new Set(ids)) {
    let type = git("cat-file", "-t", id);
    while (type === "tag") {
      const data = git("cat-file", "tag", id);
      const tagger = data.match(/^tagger (.+) \d+ [+-]\d+$/m)?.[1];
      check(id, tagger, tagger, data.slice(data.indexOf("\n\n") + 2));
      id = data.match(/^object ([a-f0-9]+)\n/)[1];
      type = git("cat-file", "-t", id);
    }
    if (type === "commit") tips.push(id);
  }
  if (!tips.length) return;
  const fields = git("log", "--no-show-signature", "--format=%H%x00%an <%ae>%x00%cn <%ce>%x00%B%x00", ...tips, "--").split("\0");
  for (let i = 0; i + 3 < fields.length; i += 4)
    check(fields[i].trim(), fields[i + 1], fields[i + 2], fields[i + 3]);
}

try {
  if (mode === "install" || mode === "check-install") install(mode === "install");
  else if (mode === "audit") audit(process.argv.slice(3).map(ref => git("rev-parse", "--verify", "--end-of-options", ref)));
  else if (mode === "pre-push" || (mode === "reference-transaction" && arg === "prepared")) {
    const ids = [];
    for (const line of fs.readFileSync(0, "utf8").split("\n")) {
      const [, id, ref] = line.split(" ");
      // Switching branches updates symbolic HEAD. The branch itself is checked on write.
      if (!id || id.startsWith("ref:") || /^0+$/.test(id)) continue;
      if (mode === "pre-push" || /^(HEAD|refs\/(?:heads|tags)\/)/.test(ref)) ids.push(id);
    }
    audit(ids);
  }
} catch (error) {
  console.error("署名检查失败", error.message);
  process.exitCode = 1;
}
