use super::BackupError;
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const MAX_JSON_BYTES: u64 = 32 * 1024 * 1024;

fn invalid(_: zip::result::ZipError) -> BackupError {
    BackupError::Invalid
}

pub(super) fn pack(stage: &Path, contents: &[String], out: &mut File) -> Result<(), BackupError> {
    let mut zip = ZipWriter::new(out);
    for name in std::iter::once("manifest.json").chain(contents.iter().map(String::as_str)) {
        let mut source = File::open(stage.join(name))?;
        let size = source.metadata()?.len();
        if name.ends_with(".json") && size > MAX_JSON_BYTES {
            return Err(BackupError::Invalid);
        }
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(size >= u32::MAX as u64);
        zip.start_file(name, options).map_err(invalid)?;
        io::copy(&mut source, &mut zip)?;
    }
    zip.finish().map_err(invalid)?;
    Ok(())
}

pub(super) fn unpack(path: &Path, stage: &Path) -> Result<Vec<String>, BackupError> {
    let mut zip = ZipArchive::new(File::open(path)?).map_err(invalid)?;
    if !(4..=5).contains(&zip.len()) {
        return Err(BackupError::Invalid);
    }
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(invalid)?;
        let name = entry.name().to_owned();
        let size = entry.size();
        match name.as_str() {
            "library.db" | "thumbs.db" => (),
            "manifest.json" | "roots.json" | "ui-prefs.json" if size <= MAX_JSON_BYTES => (),
            _ => return Err(BackupError::Invalid),
        }
        let mut out = File::create_new(stage.join(&name))?;
        // 读取至 EOF 触发 ZIP 的 CRC 校验。
        if io::copy(&mut entry.by_ref().take(size.saturating_add(1)), &mut out)? != size {
            return Err(BackupError::Invalid);
        }
        names.push(name);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_json_larger_than_restore_limit() {
        let dir = tempfile::tempdir().unwrap();
        File::create(dir.path().join("manifest.json"))
            .unwrap()
            .set_len(MAX_JSON_BYTES + 1)
            .unwrap();
        let mut out = tempfile::tempfile().unwrap();
        assert!(matches!(
            pack(dir.path(), &[], &mut out),
            Err(BackupError::Invalid)
        ));
    }
}
