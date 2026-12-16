//! 来源设置的 IPC 转换。域名和能力只能来自编译进宿主的注册表。
use super::{database, error, net, now_ms, ErrorCode, IpcError, Service};
use benzi_core::{
    online,
    plugins::{self, Config, Source},
};
use benzi_ipc::{PluginSourceDto, PluginsSetConfigArgs, PluginsStateDto};

impl Service {
    pub(super) fn plugin_settings(&self) -> Result<(bool, Config), IpcError> {
        self.db
            .read(|c| Ok((online::settings(c)?.enabled, plugins::config(c)?)))
            .map_err(database)
    }
    pub(crate) fn plugins_list(&self) -> Result<PluginsStateDto, IpcError> {
        let (online_enabled, c) = self.plugin_settings()?;
        let plugins = c
            .sources
            .into_iter()
            .filter_map(|s| {
                let i = plugins::find(&s.id)?.info();
                Some(PluginSourceDto {
                    id: s.id,
                    name: i.name.into(),
                    description: i.description.into(),
                    supported_kinds: i
                        .supported_kinds
                        .iter()
                        .map(|k| k.as_str().into())
                        .collect(),
                    allowed_hosts: i.allowed_hosts.iter().map(|h| h.to_string()).collect(),
                    supports_search: i.supports_search,
                    supports_direct_lookup: i.supports_direct_lookup,
                    offline: i.offline,
                    enabled: s.enabled,
                })
            })
            .collect();
        Ok(PluginsStateDto {
            online_enabled,
            timeout_secs: c.timeout_secs,
            proxy_url: c.proxy_url,
            plugins,
        })
    }
    pub(crate) fn plugins_set_config(
        &self,
        args: PluginsSetConfigArgs,
    ) -> Result<PluginsStateDto, IpcError> {
        let config = Config {
            sources: args
                .sources
                .into_iter()
                .map(|s| Source {
                    id: s.id,
                    enabled: s.enabled,
                })
                .collect(),
            timeout_secs: args.timeout_secs,
            proxy_url: args
                .proxy_url
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
        }
        .normalized();
        net::validate(&config).map_err(|_| error(ErrorCode::InvalidArgument))?;
        self.db
            .write(move |tx| plugins::save_config(tx, &config, now_ms()))
            .map_err(database)?;
        self.plugins_list()
    }
}
