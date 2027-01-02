use crate::{
    error::{database, error, io as io_error},
    paths, reveal,
    state::Service,
};
use benzi_core::{
    db::repo::EditionId,
    error::ErrorCode,
    pages::{self, ImageMime, RawPage},
    query,
};
use benzi_ipc::{IpcError, PageCopyArgs, PageCopyResult, PageFormat, PageInfo, ProgressArgs};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

impl Service {
    pub(crate) fn raw_page(
        &self,
        args: ProgressArgs,
        mode: pages::PageRead,
    ) -> Result<RawPage, IpcError> {
        let source = self
            .db
            .read(|conn| query::edition_source(conn, EditionId(args.edition_id.0)))
            .map_err(database)?
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let location = self.edition_location(&source)?;
        pages::read_raw_page_cached(&location, args.page, mode, &self.catalogs)
            .map_err(|e| error(e.code()))
    }
    pub(crate) fn pages_info(&self, args: ProgressArgs) -> Result<PageInfo, IpcError> {
        self.raw_page(args, pages::PageRead::Header).map(info)
    }
    pub(crate) fn pages_copy_to(&self, args: PageCopyArgs) -> Result<PageCopyResult, IpcError> {
        let page = self.raw_page(
            ProgressArgs {
                edition_id: args.edition_id,
                page: args.page,
            },
            pages::PageRead::Full,
        )?;
        let gate = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        // 同备份与根管理，先取本库清单锁，再持有登记写锁到文件落盘。
        let registry = self.catalog.guard()?;
        let mut roots = gate.copy_roots(&self.db, self.probe.as_ref())?;
        roots.extend(registry.protected_roots(&self.record)?);
        copy_to(&page, Path::new(&args.dir), &roots)
    }
    pub(crate) fn pages_open_copy_dir(&self, args: PageCopyResult) -> Result<(), IpcError> {
        let path = fs::canonicalize(args.path).map_err(io_error)?;
        if !path.is_file() {
            return Err(error(ErrorCode::InvalidArgument));
        }
        reveal::data_dir(
            path.parent()
                .ok_or_else(|| error(ErrorCode::InvalidArgument))?,
        )
    }
}

fn info(page: RawPage) -> PageInfo {
    let format = match ImageMime::detect(&page.bytes) {
        Some(ImageMime::Jpeg) => PageFormat::Jpeg,
        Some(ImageMime::Png) => PageFormat::Png,
        Some(ImageMime::Gif) => PageFormat::Gif,
        Some(ImageMime::WebP) => PageFormat::Webp,
        Some(ImageMime::Bmp) => PageFormat::Bmp,
        None if matches!(page.bytes.get(4..12), Some(b"ftypavif" | b"ftypavis")) => {
            PageFormat::Avif
        }
        None => PageFormat::Unknown,
    };
    PageInfo {
        name: page.name,
        bytes: page.size,
        format,
        modified_at: page.modified_at,
    }
}

fn copy_to(page: &RawPage, dir: &Path, roots: &[PathBuf]) -> Result<PageCopyResult, IpcError> {
    if !dir.is_absolute() {
        return Err(error(ErrorCode::InvalidArgument));
    }
    let dir = fs::canonicalize(dir).map_err(io_error)?;
    if !dir.is_dir() {
        return Err(error(ErrorCode::InvalidArgument));
    }
    for root in roots {
        if paths::within(&dir, root)
            || paths::within(
                Path::new(&paths::display_path(&dir)),
                Path::new(&paths::display_path(root)),
            )
        {
            return Err(error(ErrorCode::TargetInLibrary));
        }
        match fs::canonicalize(root) {
            Ok(real) if paths::physical_within(&dir, &real)? => {
                return Err(error(ErrorCode::TargetInLibrary))
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(io_error(e)),
        }
    }
    let invalid = || error(ErrorCode::InvalidArgument);
    let name = page.name.rsplit(['/', '\\']).next().ok_or_else(invalid)?;
    if name.contains([':', '\0']) || Path::new(name).file_name() != Some(name.as_ref()) {
        return Err(invalid());
    }
    let (stem, ext) = name.rsplit_once('.').ok_or_else(invalid)?;
    for i in 1..=u32::MAX {
        let file = if i == 1 {
            dir.join(name)
        } else {
            dir.join(format!("{stem} ({i}).{ext}"))
        };
        let mut output = match OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error(e)),
        };
        if let Err(e) = output
            .write_all(&page.bytes)
            .and_then(|_| output.sync_all())
        {
            drop(output);
            fs::remove_file(&file).map_err(io_error)?;
            return Err(io_error(e));
        }
        return Ok(PageCopyResult {
            path: paths::display_path(&file),
        });
    }
    Err(error(ErrorCode::AlreadyExists))
}

#[cfg(test)]
mod tests;
