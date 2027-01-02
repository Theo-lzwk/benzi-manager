//! 请求身份只能由 Tauri 注入。先判定实际注册命令的归属，再核对窗口和选择。
use super::*;
use crate::{
    management::{Confirmations, Management},
    selection::{Context, Document, Request, MAIN},
};
use tauri::{
    ipc::{CommandArg, CommandItem, Invoke, InvokeError},
    WebviewWindow,
};

const HEADER: &str = "x-benzi-context";

fn conflict() -> IpcError {
    error(CoreCode::Conflict)
}

pub(super) struct Caller<R: Runtime> {
    pub(super) window: WebviewWindow<R>,
    expected: Option<Context>,
}

impl<R: Runtime> Caller<R> {
    fn parse(command: CommandItem<'_, R>, scope: IpcScope) -> Result<Self, InvokeError> {
        let message = command.message;
        let window = WebviewWindow::from_command(command)?;
        if window.label() != MAIN || command_scope(message.command()) != Some(scope) {
            return Err(conflict().into());
        }
        if message.command() == "window_bootstrap" {
            return Ok(Self {
                window,
                expected: None,
            });
        }
        // 显式传 null 表示启动时尚未选择；漏传、多个头、未知字段和数值型代次一律拒绝。
        let mut values = message.headers().get_all(HEADER).iter();
        let bytes = values.next().ok_or_else(conflict)?.as_bytes();
        if values.next().is_some() {
            return Err(conflict().into());
        }
        let wire: Option<LibraryContext> =
            serde_json::from_slice(bytes).map_err(|_| error(CoreCode::InvalidArgument))?;
        let expected = wire.map(Context::try_from).transpose()?;
        Ok(Self { window, expected })
    }

    fn with_manager<T>(
        &self,
        document: Document,
        f: impl FnOnce(&Management<'_>) -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let state = self.window.state::<AppState>();
        let confirmations = self.window.state::<Confirmations>();
        let manager = Management::acquire(
            &state,
            self.window.label(),
            self.expected.as_ref(),
            document,
            &confirmations,
        )?;
        f(&manager)
    }

    async fn manage<T: Send + 'static>(
        self,
        name: &'static str,
        document: Document,
        operation: impl FnOnce(&Management<'_>) -> Result<T, IpcError> + Send + 'static,
    ) -> Result<T, IpcError> {
        background(move || {
            let result = self.with_manager(document, |manager| {
                let result = operation(manager)?;
                if name == "library_commit"
                    || (name == "library_detach"
                        && self
                            .window
                            .state::<AppState>()
                            .desktop()?
                            .context(self.window.label())?
                            != self.expected)
                {
                    self.window.state::<Arc<Credentials>>().clear();
                }
                Ok(result)
            })?;
            if name == "partition_restart" {
                restart(self.window.app_handle());
            }
            Ok(result)
        })
        .await
    }
}

/// 重启前先在管理锁和所有请求之外排空跨库写入、远程、索引副本、监控和调度器。
/// 即使前端取消异步等待，已经签发的操作仍由工作线程请求重启。
pub(super) fn restart<R: Runtime>(app: &tauri::AppHandle<R>) {
    app.state::<AppState>().shutdown();
    #[cfg(not(test))]
    app.request_restart();
}

/// 旧同库命令本身已显式请求恢复并重启。消费窗口票据后释放自己的写屏障，
/// 取得管理锁再核验原选择，与三段式入口使用相同的最后提交和启动重验。
pub(super) fn restore<R: Runtime>(
    app: tauri::AppHandle<R>,
    bound: Bound,
    mut args: RestoreBackupArgs,
) -> Result<(), IpcError> {
    let host = app.state::<AppState>();
    let document = host.desktop()?.document(MAIN)?;
    bound.receipt.consume_backup(&mut args)?;
    let expected = bound.receipt.context;
    drop(bound.request);
    {
        let confirmations = app.state::<Confirmations>();
        let manager = Management::acquire(&host, MAIN, Some(&expected), document, &confirmations)?;
        let service = host
            .running_library(&expected.library_uid)?
            .ok_or_else(conflict)?;
        let plan = service.backup_plan(args)?;
        manager.submit_plan(crate::partition::Plan::Restore(Box::new(plan)))?;
    }
    restart(&app);
    Ok(())
}

impl<'a, R: Runtime> CommandArg<'a, R> for Caller<R> {
    fn from_command(command: CommandItem<'a, R>) -> Result<Self, InvokeError> {
        let name = command.message.command();
        let scope = command_scope(name)
            .filter(|s| matches!(s, IpcScope::Window | IpcScope::Process))
            .ok_or_else(conflict)?;
        let caller = Self::parse(command, scope)?;
        if name != "window_bootstrap" {
            let host = caller.window.state::<AppState>();
            match host
                .desktop()
                .and_then(|s| s.context(caller.window.label()))
            {
                Ok(context) if context != caller.expected => return Err(conflict().into()),
                // 故障页只能用显式无库身份调用已有的进程/窗口功能。管理入口另经 acquire。
                Err(e) if caller.expected.is_some() => return Err(e.into()),
                _ => {}
            }
        }
        Ok(caller)
    }
}

pub(super) struct Bound {
    pub(super) request: Request,
    pub(super) receipt: Receipt,
}

impl<'a, R: Runtime> CommandArg<'a, R> for Bound {
    fn from_command(command: CommandItem<'a, R>) -> Result<Self, InvokeError> {
        let name = command.message.command();
        let caller = Caller::parse(command, IpcScope::Library)?;
        let host = caller.window.state::<AppState>();
        let selection = host.desktop()?;
        let context = caller.expected.ok_or_else(conflict)?;
        // 未明确证明只读的操作一律获得两级写保护。
        let write = !matches!(
            name,
            "app_info" | "settings_get" | "library_query" | "library_facets" | "page_probe"
        );
        let request = selection.request(caller.window.label(), &context, write)?;
        let store = caller.window.state::<Arc<Credentials>>().inner().clone();
        Ok(Self {
            request,
            receipt: Receipt::new(context, store),
        })
    }
}

impl Bound {
    pub(super) async fn run<T: Send + 'static>(
        self,
        operation: impl FnOnce(Operation<'_>) -> Result<T, IpcError> + Send + 'static,
    ) -> Result<T, IpcError> {
        // 不将 service.clone() 单独交给工作线程。取消外层等待不能让写屏障提前释放。
        background(move || {
            self.request.run(|service| {
                operation(Operation {
                    service,
                    receipt: &self.receipt,
                })
            })
        })
        .await
    }
}

fn management_input<R: Runtime, A>(
    invoke: &Invoke<R>,
    name: &'static str,
    parse: impl FnOnce(CommandItem<'_, R>) -> Result<A, InvokeError>,
) -> Result<(Caller<R>, Document, A), InvokeError> {
    // 在解析参数、等待登记锁之前记下文档。仍先返回原有的窗口和上下文错误。
    let view = invoke.message.webview_ref();
    let document = view
        .state::<AppState>()
        .desktop()
        .and_then(|w| w.document(view.label()));
    let item = || CommandItem {
        plugin: None,
        name,
        key: "args",
        message: &invoke.message,
        acl: &invoke.acl,
    };
    let caller = Caller::from_command(item())?;
    Ok((caller, document?, parse(item())?))
}

pub(super) fn dispatch<R: Runtime, A: Send + 'static, T: serde::Serialize + Send + 'static>(
    invoke: Invoke<R>,
    name: &'static str,
    parse: impl FnOnce(CommandItem<'_, R>) -> Result<A, InvokeError>,
    operation: impl FnOnce(&Management<'_>, A) -> Result<T, IpcError> + Send + 'static,
) {
    let input = management_input(&invoke, name, parse);
    invoke.resolver.respond_async(async move {
        let (caller, document, args) = input?;
        caller
            .manage(name, document, move |m| operation(m, args))
            .await
            .map_err(InvokeError::from)
    });
}

/// 在 Tauri 收到请求时登记意图，避免异步任务调度颠倒连选顺序。开库时不持管理锁。
pub(super) fn prepare<R: Runtime>(invoke: Invoke<R>) {
    let begin = || -> Result<_, InvokeError> {
        let (caller, document, args) = management_input(&invoke, "library_prepare", |item| {
            LibraryTarget::from_command(item)
        })?;
        let ticket = caller.with_manager(document, |m| m.begin(args))?;
        Ok((caller.window, ticket))
    };
    let intent = begin();
    invoke.resolver.respond_async(async move {
        let (window, ticket) = intent?;
        background(move || {
            let host = window.state::<AppState>();
            host.desktop()?.prepare(window.label(), ticket, &host)?;
            Ok(SwitchTicket {
                ticket: ticket.to_string(),
            })
        })
        .await
        .map_err(InvokeError::from)
    });
}
