//! 只允许当前 Windows 用户在本机解封口令。
use std::io::{Error, ErrorKind, Result};

#[cfg(windows)]
mod dpapi {
    use super::*;
    use windows::{
        core::{PCWSTR, PSTR},
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::Cryptography::*,
        },
    };
    fn transform(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
        if bytes.is_empty() || bytes.len() > 16384 {
            return Err(ErrorKind::InvalidData.into());
        }
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: 输入只读且在调用期间有效，系统分配的结果复制后以 LocalFree 释放。
        unsafe {
            let result = if encrypt {
                CryptProtectData(
                    &input,
                    PCWSTR::null(),
                    None,
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    None,
                    None,
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            };
            result.map_err(|e| Error::from_raw_os_error(e.code().0 & 0xffff))?;
            if output.pbData.is_null() {
                return Err(ErrorKind::InvalidData.into());
            }
            let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            Ok(data)
        }
    }
    pub(super) fn encode(plain: &str) -> Result<String> {
        let data = transform(plain.as_bytes(), true)?;
        let mut out = vec![0; data.len().div_ceil(3) * 4 + 1];
        let mut len = out.len() as u32;
        // SAFETY: 为每三个字节分配四个字符并预留终止符，传入真实容量。
        unsafe {
            CryptBinaryToStringA(
                &data,
                CRYPT_STRING(CRYPT_STRING_BASE64.0 | CRYPT_STRING_NOCRLF),
                Some(PSTR(out.as_mut_ptr())),
                &mut len,
            )
            .ok()
        }
        .map_err(|_| Error::from(ErrorKind::InvalidData))?;
        out.truncate(len as usize);
        String::from_utf8(out).map_err(|_| ErrorKind::InvalidData.into())
    }
    pub(super) fn decode(blob: &str) -> Option<String> {
        if blob.is_empty() || blob.len() > 16384 {
            return None;
        }
        let mut data = vec![0; blob.len()];
        let mut len = data.len() as u32;
        // SAFETY: 解码结果不长于输入，容量通过 len 传给系统。
        unsafe {
            CryptStringToBinaryA(
                blob.as_bytes(),
                CRYPT_STRING_BASE64,
                Some(data.as_mut_ptr()),
                &mut len,
                None,
                None,
            )
        }
        .ok()?;
        data.truncate(len as usize);
        String::from_utf8(transform(&data, false).ok()?).ok()
    }
}
/// 返回 DPAPI 密文的 Base64 表示，不支持的平台拒绝保护。
pub fn protect_secret(plain: &str) -> Result<String> {
    #[cfg(windows)]
    {
        dpapi::encode(plain)
    }
    #[cfg(not(windows))]
    {
        let _ = plain;
        Err(Error::from(ErrorKind::Unsupported))
    }
}
/// 旧配置、损坏或跨用户密文均不可揭示。
pub fn unprotect_secret(blob: &str) -> Result<Option<String>> {
    #[cfg(windows)]
    {
        Ok(dpapi::decode(blob))
    }
    #[cfg(not(windows))]
    {
        let _ = blob;
        Ok(None)
    }
}
#[cfg(all(test, windows))]
#[test]
fn secret_roundtrip() {
    let result = protect_secret("测试123456");
    // 受限测试账户可能缺少用户配置文件，系统返回 ERROR_FILE_NOT_FOUND。
    if matches!(&result,Err(e) if e.kind()==ErrorKind::NotFound) {
        assert_eq!(unprotect_secret("broken").unwrap(), None);
        eprintln!("DPAPI 用户配置不可用，未执行密文往返");
        return;
    }
    let blob = result.unwrap();
    assert!(!blob.contains("123456"));
    assert_eq!(
        unprotect_secret(&blob).unwrap().as_deref(),
        Some("测试123456")
    );
    assert_eq!(unprotect_secret("broken").unwrap(), None);
}
