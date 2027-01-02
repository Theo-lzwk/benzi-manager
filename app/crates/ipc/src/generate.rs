//! 从 Rust 契约生成统一的 TypeScript 文件。

use crate::{
    ErrorCode, IpcError, IpcScope, COMMANDS, EVENTS, MANUAL_COMMAND_SCOPES, PROTOCOL_SCOPES,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use ts_rs::{TypeVisitor, TS};

#[derive(Default)]
pub(crate) struct Declarations(BTreeMap<String, String>);

impl TypeVisitor for Declarations {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_some() {
            let name = T::name();
            if self.0.contains_key(&name) {
                return;
            }
            self.0.insert(name, T::decl());
        }

        T::visit_generics(self);
        T::visit_dependencies(self);
    }
}

pub(crate) fn collect_signature<T: TS + 'static>(declarations: &mut Declarations) {
    declarations.visit::<T>();
}

fn wrapper_name(wire_name: &str) -> String {
    let mut parts = wire_name.split(['_', ':', '-']);
    let mut name = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            name.push(first.to_ascii_uppercase());
            name.push_str(chars.as_str());
        }
    }
    name
}

fn scope_map(
    output: &mut String,
    name: &str,
    entries: impl Iterator<Item = (&'static str, IpcScope)>,
) -> Result<(), serde_json::Error> {
    output.push_str(&format!("export const {name} = Object.freeze({{\n"));
    for entry in entries {
        let key = serde_json::to_string(entry.0)?;
        let scope = serde_json::to_string(&entry.1)?;
        output.push_str(&format!("  {key}: {scope},\n"));
    }
    output.push_str("} as const satisfies Record<string, IpcScope>);\n\n");
    Ok(())
}

/// 返回仓库中生成文件的位置，与调用时的当前目录无关。
pub fn bindings_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/ipc/bindings.ts")
}

/// 按名称排序生成类型声明，并追加命令包装和事件映射。
///
/// # Errors
/// 错误码或归属无法序列化为 JSON 时返回错误。
pub fn bindings() -> Result<String, serde_json::Error> {
    let mut declarations = Declarations::default();
    declarations.visit::<IpcError>();
    declarations.visit::<IpcScope>();
    for command in COMMANDS {
        if let Some(args) = &command.args {
            (args.collect)(&mut declarations);
        }
        (command.returns.collect)(&mut declarations);
    }
    for event in EVENTS {
        (event.payload.collect)(&mut declarations);
    }

    let mut output = String::from(concat!(
        "// 自动生成，勿手改。\n",
        "// 在 app/ 下运行 cargo run -p benzi-ipc --bin gen-bindings\n\n",
        "import { call, listenRaw } from \"./runtime\";\n\n",
    ));
    for declaration in declarations.0.values() {
        output.push_str("export ");
        output.push_str(declaration);
        output.push_str("\n\n");
    }

    let codes = serde_json::to_string(&ErrorCode::ALL)?;
    output.push_str(&format!(
        "export const ERROR_CODES: readonly ErrorCode[] = {codes};\n\n"
    ));
    scope_map(
        &mut output,
        "COMMAND_SCOPES",
        COMMANDS.iter().map(|c| (c.name, c.scope)),
    )?;
    scope_map(
        &mut output,
        "EVENT_SCOPES",
        EVENTS.iter().map(|e| (e.name, e.scope)),
    )?;
    scope_map(
        &mut output,
        "MANUAL_COMMAND_SCOPES",
        MANUAL_COMMAND_SCOPES.iter().copied(),
    )?;
    scope_map(
        &mut output,
        "PROTOCOL_SCOPES",
        PROTOCOL_SCOPES.iter().copied(),
    )?;
    output.push_str("export const commands = {\n");
    for command in COMMANDS {
        let name = wrapper_name(command.name);
        let wire = command.name;
        let returns = command.return_type();
        let (params, payload) = match command.args_type() {
            Some(args) => (format!("args: {args}"), ", { args }"),
            None => (String::new(), ""),
        };
        output.push_str(&format!(
            "  {name}: ({params}): Promise<{returns}> => call(\"{wire}\"{payload}),\n"
        ));
    }

    output.push_str("};\n\nexport const EVENTS = {\n");
    for event in EVENTS {
        output.push_str(&format!(
            "  {}: \"{}\",\n",
            wrapper_name(event.name),
            event.name
        ));
    }

    output.push_str("} as const;\n\nexport type EventPayloads = {\n");
    for event in EVENTS {
        output.push_str(&format!(
            "  [EVENTS.{}]: {};\n",
            wrapper_name(event.name),
            event.payload_type()
        ));
    }
    output.push_str(concat!(
        "};\n\n",
        "export function onEvent<K extends keyof EventPayloads>(\n",
        "  name: K,\n",
        "  handler: (payload: EventPayloads[K]) => void,\n",
        "): Promise<() => void> {\n",
        "  return listenRaw(name, handler);\n",
        "}\n",
    ));
    Ok(output)
}
