//! 只对窗口暴露展示信息和宿主生成的身份，不传出布局、保留根或数据库路径。
use super::*;
use benzi_ipc::{
    DesktopLibraries, DesktopLibrary, LibraryAppearance, LibraryContext, LibraryEdit,
    LibraryPreset, LibraryStartup,
};

impl From<LibraryPreset> for Preset {
    fn from(value: LibraryPreset) -> Self {
        match value {
            LibraryPreset::Doujin => Self::Doujin,
            LibraryPreset::Manga => Self::Manga,
            LibraryPreset::Ebook => Self::Ebook,
        }
    }
}

impl Record {
    pub(crate) fn appearance(&self) -> LibraryAppearance {
        LibraryAppearance {
            display_name: self.display_name.clone(),
            preset: match self.preset {
                Preset::Doujin => LibraryPreset::Doujin,
                Preset::Manga => LibraryPreset::Manga,
                Preset::Ebook => LibraryPreset::Ebook,
            },
            icon: self.icon.clone(),
            theme: self.theme.clone(),
        }
    }
}

impl Registry {
    pub(crate) fn require_revision(&self, revision: u64) -> Result<()> {
        if self.revision != revision {
            return Err(error(ErrorCode::Conflict));
        }
        Ok(())
    }

    pub(crate) fn only_library(&self) -> bool {
        self.libraries.len() == 1
    }

    pub(crate) fn menu(
        &self,
        context: Option<LibraryContext>,
        inspect: impl Fn(&Record) -> Result<(u64, bool)>,
    ) -> Result<DesktopLibraries> {
        let mut libraries = Vec::with_capacity(self.libraries.len());
        for record in &self.libraries {
            let (work_count, offline, unavailable) = match inspect(record) {
                Ok((n, offline)) => (Some(n.to_string()), offline, None),
                Err(e) => (None, false, Some(e)),
            };
            libraries.push(DesktopLibrary {
                library_uid: record.library_uid.clone(),
                data_generation: record.data_generation.to_string(),
                appearance: record.appearance(),
                order: u32::try_from(record.order).map_err(|_| recovery("排序值过大"))?,
                work_count,
                offline,
                unavailable,
            });
        }
        libraries.sort_by_key(|item| item.order);
        Ok(DesktopLibraries {
            revision: self.revision.to_string(),
            context,
            startup: match &self.startup {
                Startup::Last => LibraryStartup::Last,
                Startup::Choose => LibraryStartup::Choose,
                Startup::Fixed(uid) => LibraryStartup::Fixed(uid.clone()),
            },
            last_uid: self.last_uid.clone(),
            libraries,
        })
    }
}

impl Catalog {
    pub(crate) fn edit(&self, revision: u64, operation: LibraryEdit) -> Result<()> {
        if let LibraryEdit::Create(fields) = operation {
            return self
                .create(
                    revision,
                    fields.display_name,
                    fields.preset.into(),
                    fields.icon,
                    fields.theme,
                )
                .map(drop);
        }
        let mut index = self.guard()?;
        index.require_revision(revision)?;
        let mut next = index.clone();
        match operation {
            LibraryEdit::Create(_) => return Err(error(ErrorCode::InvalidArgument)),
            LibraryEdit::Update {
                library_uid,
                appearance,
            } => {
                let item = next
                    .libraries
                    .iter_mut()
                    .find(|item| item.library_uid == library_uid)
                    .ok_or_else(|| error(ErrorCode::NotFound))?;
                if appearance.display_name.trim().is_empty() || appearance.icon.trim().is_empty() {
                    return Err(error(ErrorCode::InvalidArgument));
                }
                item.display_name = appearance.display_name;
                item.preset = appearance.preset.into();
                item.icon = appearance.icon;
                item.theme = appearance.theme;
            }
            LibraryEdit::Reorder(uids) => {
                let mut by_uid: HashMap<_, _> = next
                    .libraries
                    .drain(..)
                    .map(|r| (r.library_uid.clone(), r))
                    .collect();
                if by_uid.len() != uids.len() {
                    return Err(error(ErrorCode::InvalidArgument));
                }
                for (order, uid) in uids.into_iter().enumerate() {
                    let mut item = by_uid
                        .remove(&uid)
                        .ok_or_else(|| error(ErrorCode::InvalidArgument))?;
                    item.order = order;
                    next.libraries.push(item);
                }
            }
            LibraryEdit::Startup(startup) => {
                next.startup = match startup {
                    LibraryStartup::Last => Startup::Last,
                    LibraryStartup::Choose => Startup::Choose,
                    LibraryStartup::Fixed(uid) => {
                        let record = next.find(&uid).ok_or_else(|| error(ErrorCode::NotFound))?;
                        record.check_pending(&self.data)?;
                        Startup::Fixed(uid)
                    }
                };
            }
        }
        index.publish_metadata(next)
    }

    /// 无运行对象时沿用拒写式预检，禁止尝试再打开写库或触发扫描。
    pub(crate) fn inspect_closed<T>(
        &self,
        record: &Record,
        read: impl FnOnce(&rusqlite::Connection, &[RegisteredRoot]) -> Result<T>,
    ) -> Result<T> {
        let index = self.guard()?;
        if index.holds(&record.library_uid) || index.find(&record.library_uid) != Some(record) {
            return Err(error(ErrorCode::Busy));
        }
        record.check_pending(&self.data)?;
        let dir = record.directory(&self.data)?;
        paths::inspect_source(&dir, |conn| {
            crate::libraries::verify_binding(conn, record)?;
            let roots = checked_roots(conn, &dir, &self.data, self.probe.as_ref())?;
            read(conn, &roots)
        })
    }

    pub(crate) fn offline(&self, roots: &[RegisteredRoot]) -> Result<bool> {
        if roots.is_empty() {
            return Ok(false);
        }
        let mounted = self
            .probe
            .mounted_volumes()
            .map_err(crate::error::platform)?;
        for root in roots {
            if ownership::current(root, &mounted, false)?.is_none_or(|path| !path.is_dir()) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
