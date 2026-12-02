//! S002 第 7.2 节定义的版本 1 指纹。
use crate::{
    pages::{list_folder_pages, zip_index, PageFile, ZipIndex},
    scan::ScanError,
};
use std::{fs::File, io::Read, path::Path};
use twox_hash::XxHash3_128;

pub const FP_ALGO: i64 = 1;

/// 计算文件夹版本的指纹，不包含目录路径。
pub fn folder_fp(dir: &Path) -> Result<[u8; 16], ScanError> {
    hash_pages(dir, &mut list_folder_pages(dir)?)
}

pub(crate) fn hash_pages(dir: &Path, pages: &mut [PageFile]) -> Result<[u8; 16], ScanError> {
    pages.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let mut hash = XxHash3_128::new();
    hash.write(b"BZFP1F");
    let count = u32::try_from(pages.len()).map_err(|_| ScanError::Invalid)?;
    hash.write(&count.to_le_bytes());
    for page in pages.iter() {
        let len = u32::try_from(page.name.len()).map_err(|_| ScanError::Invalid)?;
        hash.write(&len.to_le_bytes());
        hash.write(page.name.as_bytes());
        hash.write(&page.size.to_le_bytes());
    }
    for page in pages
        .first()
        .into_iter()
        .chain(pages.last().filter(|_| pages.len() > 1))
    {
        let mut data = vec![0; page.size.min(65536) as usize];
        File::open(dir.join(&page.name))?.read_exact(&mut data)?;
        hash.write(&(data.len() as u32).to_le_bytes());
        hash.write(&data);
    }
    Ok(hash.finish_128().to_be_bytes())
}

/// 复用扫描时读取的中央目录，避免第二次打开压缩包。
pub fn index_fp(index: &ZipIndex) -> [u8; 16] {
    let mut hash = XxHash3_128::new();
    hash.write(b"BZFP1Z");
    hash.write(&index.file_size.to_le_bytes());
    hash.write(&(index.central_bytes.len() as u64).to_le_bytes());
    hash.write(&index.central_bytes);
    hash.finish_128().to_be_bytes()
}

/// 计算 ZIP 或 CBZ 的指纹。
pub fn zip_fp(path: &Path) -> Result<[u8; 16], ScanError> {
    Ok(index_fp(&zip_index(path)?))
}
