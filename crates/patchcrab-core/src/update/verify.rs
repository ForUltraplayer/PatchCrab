//! @file verify.rs
//! @brief SHA-256 검증(불일치 삭제) · Mark of the Web · 서명자 비교 · 안전 ZIP 해제

use crate::{PatchCrabError, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ZipLimits {
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_ratio: u64,
}

impl Default for ZipLimits {
    fn default() -> Self {
        Self {
            max_files: 20_000,
            max_total_bytes: 2 * 1024 * 1024 * 1024, // 2 GiB
            max_ratio: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SignerInfo {
    pub subject: Option<String>,
    pub trusted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SignerComparison {
    Matches { signer: String },
    Mismatch { old_signer: String, new_signer: String },
    UnsignedNew { old_signer: String },
    NotSigned,
    Skipped,
}

pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 기대한 SHA-256과 다르면 다운로드된 파일을 즉시 삭제하고 오류를 반환한다.
pub fn verify_sha256_or_delete(
    file_path: &Path,
    actual_sha256: &str,
    expected_sha256: &str,
) -> Result<()> {
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256.trim()) {
        let _ = fs::remove_file(file_path);
        return Err(PatchCrabError::InvalidInput(msg!(HashMismatchDeleted, expected = expected_sha256.trim().to_ascii_lowercase(), actual = actual_sha256.to_ascii_lowercase())));
    }
    Ok(())
}

/// 다운로드한 설치 파일에 NTFS `Zone.Identifier` (Mark of the Web)를 기록한다. Linux에서는 확장 속성을 쓴다.
pub fn write_zone_identifier(file_path: &Path, referrer_url: &str, host_url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let ads_path = format!("{}:Zone.Identifier", file_path.to_string_lossy());
        let content = format!(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl={referrer_url}\r\nHostUrl={host_url}\r\n"
        );
        fs::write(ads_path, content)?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        // 확장 속성을 지원하지 않는 디스크에는 적지 못한다. 출처를 적지 못해도 업데이트에는 문제가 없다.
        crate::detect::zone::write_attributes(file_path, referrer_url, host_url);
        Ok(())
    }
}

/// 기존 실행 파일과 새로 받은 실행 파일/설치 파일의 Authenticode 서명자를 비교한다.
pub fn compare_signers(existing_exe: Option<&Path>, downloaded_file: &Path) -> SignerComparison {
    let ext = downloaded_file
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "exe" | "msi") {
        return SignerComparison::Skipped;
    }
    let Some(old_path) = existing_exe.filter(|p| p.is_file()) else {
        return SignerComparison::Skipped;
    };
    let old_sig = read_authenticode_signer(old_path);
    let new_sig = read_authenticode_signer(downloaded_file);
    match (old_sig.subject, new_sig.subject) {
        (Some(old_s), Some(new_s)) if old_sig.trusted => {
            if old_s.eq_ignore_ascii_case(&new_s) && new_sig.trusted {
                SignerComparison::Matches { signer: new_s }
            } else {
                SignerComparison::Mismatch {
                    old_signer: old_s,
                    new_signer: new_s,
                }
            }
        }
        (Some(old_s), None) if old_sig.trusted => SignerComparison::UnsignedNew { old_signer: old_s },
        _ => SignerComparison::NotSigned,
    }
}

#[cfg(windows)]
pub fn read_authenticode_signer(path: &Path) -> SignerInfo {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::Cryptography::{
        CERT_CONTEXT, CERT_FIND_SUBJECT_CERT, CERT_INFO, CERT_NAME_SIMPLE_DISPLAY_TYPE,
        CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED, CERT_QUERY_FORMAT_FLAG_BINARY,
        CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_INFO, CMSG_SIGNER_INFO_PARAM, CertCloseStore,
        CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW,
        CryptMsgClose, CryptMsgGetParam, CryptQueryObject, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE, WinVerifyTrust,
    };

    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();

    let trusted = unsafe {
        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: wide.as_ptr(),
            hFile: std::ptr::null_mut(),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..std::mem::zeroed()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        status == 0
    };

    let subject = unsafe {
        let mut enc_type = 0u32;
        let mut content_type = 0u32;
        let mut format_type = 0u32;
        let mut store: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut msg: *mut core::ffi::c_void = std::ptr::null_mut();
        let ok = CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide.as_ptr().cast(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            &mut enc_type,
            &mut content_type,
            &mut format_type,
            &mut store,
            &mut msg,
            std::ptr::null_mut(),
        );
        if ok == 0 || msg.is_null() || store.is_null() {
            if !msg.is_null() {
                CryptMsgClose(msg);
            }
            if !store.is_null() {
                CertCloseStore(store, 0);
            }
            return SignerInfo {
                subject: None,
                trusted: false,
            };
        }

        let mut signer_size = 0u32;
        let mut out_subject = None;
        if CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            std::ptr::null_mut(),
            &mut signer_size,
        ) != 0
            && signer_size > 0
        {
            let mut buf = vec![0u8; signer_size as usize];
            if CryptMsgGetParam(
                msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                buf.as_mut_ptr().cast(),
                &mut signer_size,
            ) != 0
            {
                let signer_info = &*(buf.as_ptr().cast::<CMSG_SIGNER_INFO>());
                let mut cert_info: CERT_INFO = std::mem::zeroed();
                cert_info.Issuer = signer_info.Issuer;
                cert_info.SerialNumber = signer_info.SerialNumber;
                let cert_ctx: *mut CERT_CONTEXT = CertFindCertificateInStore(
                    store,
                    X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                    0,
                    CERT_FIND_SUBJECT_CERT,
                    (&cert_info as *const CERT_INFO).cast(),
                    std::ptr::null(),
                );
                if !cert_ctx.is_null() {
                    let mut name_buf = vec![0u16; 512];
                    let len = CertGetNameStringW(
                        cert_ctx,
                        CERT_NAME_SIMPLE_DISPLAY_TYPE,
                        0,
                        std::ptr::null(),
                        name_buf.as_mut_ptr(),
                        name_buf.len() as u32,
                    );
                    if len > 1 {
                        out_subject = Some(String::from_utf16_lossy(&name_buf[..(len - 1) as usize]));
                    }
                    CertFreeCertificateContext(cert_ctx);
                }
            }
        }
        CryptMsgClose(msg);
        CertCloseStore(store, 0);
        out_subject
    };

    SignerInfo { subject, trusted }
}

#[cfg(not(windows))]
pub fn read_authenticode_signer(_path: &Path) -> SignerInfo {
    SignerInfo {
        subject: None,
        trusted: false,
    }
}

/// 서명한 뒤에 내용이 바뀐 파일인지. 신뢰하지 않는 인증서로 서명한 것과 구분한다.
#[cfg(windows)]
pub(crate) fn is_changed_after_signing(path: &Path) -> bool {
    const TRUST_E_BAD_DIGEST: u32 = 0x8009_6010;
    path.is_file() && trust_status(path).0 as u32 == TRUST_E_BAD_DIGEST
}

#[cfg(not(windows))]
pub(crate) fn is_changed_after_signing(_path: &Path) -> bool {
    false
}

/// `WinVerifyTrust`의 결과와 그때의 마지막 오류 번호
#[cfg(windows)]
fn trust_status(path: &Path) -> (i32, u32) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE, WinVerifyTrust,
    };
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x0000_1000;

    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();
    unsafe {
        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: wide.as_ptr(),
            hFile: std::ptr::null_mut(),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
            ..std::mem::zeroed()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let st = WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        let err = GetLastError();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        (st, err)
    }
}

/// 실행 파일의 Authenticode 서명 상태를 `valid` / `unsigned` / `unchecked` 코드로 구분한다.
/// 서명 검증은 만든 곳을 확인하는 정보이며 네트워크 조회 없이 로컬 캐시만 사용한다.
#[cfg(windows)]
pub fn inspect_authenticode_signature(path: Option<&Path>) -> crate::model::SignatureInfo {
    use crate::model::{SignatureInfo, SignatureReasonCode, SignatureStatus};
    const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100u32 as i32;
    const TRUST_E_SUBJECT_FORM_UNKNOWN: u32 = 0x800B_0003;
    const TRUST_E_PROVIDER_UNKNOWN: u32 = 0x800B_0001;
    const TRUST_E_ACTION_UNKNOWN: u32 = 0x800B_0002;

    let Some(path) = path else {
        return SignatureInfo {
            status: SignatureStatus::Unchecked,
            signer: None,
            reason_code: Some(SignatureReasonCode::NoExecutable),
        };
    };
    if !path.is_file() {
        return SignatureInfo {
            status: SignatureStatus::Unchecked,
            signer: None,
            reason_code: Some(SignatureReasonCode::FileMissing),
        };
    }

    let (status, last_err) = trust_status(path);

    if status == 0 {
        let signer = read_authenticode_signer_subject_only(path);
        return SignatureInfo {
            status: SignatureStatus::Valid,
            signer,
            reason_code: None,
        };
    }

    if status == TRUST_E_NOSIGNATURE {
        if matches!(
            last_err,
            TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN | TRUST_E_ACTION_UNKNOWN
        ) {
            return SignatureInfo {
                status: SignatureStatus::Unchecked,
                signer: None,
                reason_code: Some(SignatureReasonCode::VerifyError),
            };
        }
        let embedded = read_authenticode_signer_subject_only(path);
        if embedded.is_some() {
            return SignatureInfo {
                status: SignatureStatus::Unchecked,
                signer: embedded,
                reason_code: Some(SignatureReasonCode::VerifyError),
            };
        }
        return inspect_catalog_signature(path);
    }

    SignatureInfo {
        status: SignatureStatus::Unchecked,
        signer: read_authenticode_signer_subject_only(path),
        reason_code: Some(SignatureReasonCode::SignatureNotValid),
    }
}

#[cfg(windows)]
struct CatAdminGuard(isize);

#[cfg(windows)]
impl Drop for CatAdminGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = windows_sys::Win32::Security::Cryptography::Catalog::CryptCATAdminReleaseContext(
                    self.0, 0,
                );
            }
        }
    }
}

#[cfg(windows)]
fn inspect_catalog_signature(path: &Path) -> crate::model::SignatureInfo {
    use crate::model::{SignatureInfo, SignatureReasonCode, SignatureStatus};
    use std::ffi::{OsStr, OsString};
    use std::io::{Seek, SeekFrom};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_NOT_FOUND, GetLastError, HANDLE,
    };
    use windows_sys::Win32::Security::Cryptography::Catalog::{
        CATALOG_INFO, CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
        CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
        CryptCATCatalogInfoFromContext,
    };
    use windows_sys::Win32::Security::Cryptography::{
        CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
    };
    use windows_sys::Win32::Security::WinTrust::{
        DRIVER_ACTION_VERIFY, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO,
        WINTRUST_DATA, WINTRUST_DATA_0, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_CATALOG,
        WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
        WinVerifyTrust,
    };

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => {
            return SignatureInfo {
                status: SignatureStatus::Unchecked,
                signer: None,
                reason_code: Some(SignatureReasonCode::VerifyError),
            };
        }
    };
    let file_handle = file.as_raw_handle() as HANDLE;
    let wide_file_path: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();

    let mut saw_invalid_catalog = false;
    let mut last_invalid_signer: Option<String> = None;
    let mut saw_api_error = false;

    for alg in ["SHA256", "SHA1"] {
        if file.seek(SeekFrom::Start(0)).is_err() {
            saw_api_error = true;
            continue;
        }
        let alg_wide: Vec<u16> = OsStr::new(alg).encode_wide().chain([0]).collect();
        let mut h_cat_admin: isize = 0;
        let acquired = unsafe {
            CryptCATAdminAcquireContext2(
                &mut h_cat_admin,
                &DRIVER_ACTION_VERIFY,
                alg_wide.as_ptr(),
                std::ptr::null(),
                0,
            )
        };
        if acquired == 0 || h_cat_admin == 0 {
            saw_api_error = true;
            continue;
        }
        let guard = CatAdminGuard(h_cat_admin);

        let mut hash_len = 0u32;
        let size_ok = unsafe {
            CryptCATAdminCalcHashFromFileHandle2(
                guard.0,
                file_handle,
                &mut hash_len,
                std::ptr::null_mut(),
                0,
            )
        };
        let size_err = unsafe { GetLastError() };
        if (size_ok == 0 && size_err != ERROR_INSUFFICIENT_BUFFER) || hash_len == 0 {
            saw_api_error = true;
            continue;
        }
        let mut hash = vec![0u8; hash_len as usize];
        let hash_ok = unsafe {
            CryptCATAdminCalcHashFromFileHandle2(
                guard.0,
                file_handle,
                &mut hash_len,
                hash.as_mut_ptr(),
                0,
            )
        };
        if hash_ok == 0 {
            saw_api_error = true;
            continue;
        }
        hash.truncate(hash_len as usize);

        let mut member_tag = String::with_capacity(hash.len() * 2);
        for b in &hash {
            member_tag.push_str(&format!("{b:02X}"));
        }
        let member_tag_wide: Vec<u16> = OsStr::new(&member_tag).encode_wide().chain([0]).collect();

        let mut prev_cat: isize = 0;
        loop {
            let h_cat_info = unsafe {
                CryptCATAdminEnumCatalogFromHash(
                    guard.0,
                    hash.as_ptr(),
                    hash.len() as u32,
                    0,
                    &mut prev_cat,
                )
            };
            if h_cat_info == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_NOT_FOUND {
                    saw_api_error = true;
                }
                break;
            }
            prev_cat = h_cat_info;

            let mut cat_info = CATALOG_INFO {
                cbStruct: std::mem::size_of::<CATALOG_INFO>() as u32,
                wszCatalogFile: [0u16; 260],
            };
            if unsafe { CryptCATCatalogInfoFromContext(h_cat_info, &mut cat_info, 0) } == 0 {
                saw_api_error = true;
                continue;
            }

            let st = unsafe {
                let mut wtc = WINTRUST_CATALOG_INFO {
                    cbStruct: std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32,
                    dwCatalogVersion: 0,
                    pcwszCatalogFilePath: cat_info.wszCatalogFile.as_ptr(),
                    pcwszMemberTag: member_tag_wide.as_ptr(),
                    pcwszMemberFilePath: wide_file_path.as_ptr(),
                    hMemberFile: file_handle,
                    pbCalculatedFileHash: hash.as_mut_ptr(),
                    cbCalculatedFileHash: hash.len() as u32,
                    pcCatalogContext: std::ptr::null_mut(),
                    hCatAdmin: guard.0,
                };
                let mut data = WINTRUST_DATA {
                    cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
                    dwUIChoice: WTD_UI_NONE,
                    fdwRevocationChecks: WTD_REVOKE_NONE,
                    dwUnionChoice: WTD_CHOICE_CATALOG,
                    Anonymous: WINTRUST_DATA_0 {
                        pCatalog: &mut wtc,
                    },
                    dwStateAction: WTD_STATEACTION_VERIFY,
                    dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
                    ..std::mem::zeroed()
                };
                let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
                let status = WinVerifyTrust(
                    std::ptr::null_mut(),
                    &mut action,
                    (&mut data as *mut WINTRUST_DATA).cast(),
                );
                data.dwStateAction = WTD_STATEACTION_CLOSE;
                let _ = WinVerifyTrust(
                    std::ptr::null_mut(),
                    &mut action,
                    (&mut data as *mut WINTRUST_DATA).cast(),
                );
                status
            };

            let nul = cat_info
                .wszCatalogFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(cat_info.wszCatalogFile.len());
            let cat_path = PathBuf::from(OsString::from_wide(&cat_info.wszCatalogFile[..nul]));
            let signer = read_signer_subject_with_flags(
                &cat_path,
                CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED | CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            );
            if st == 0 {
                unsafe {
                    let _ = CryptCATAdminReleaseCatalogContext(guard.0, h_cat_info, 0);
                }
                return SignatureInfo {
                    status: SignatureStatus::Valid,
                    signer,
                    reason_code: None,
                };
            }
            saw_invalid_catalog = true;
            if signer.is_some() {
                last_invalid_signer = signer;
            }
        }
    }

    if saw_invalid_catalog {
        return SignatureInfo {
            status: SignatureStatus::Unchecked,
            signer: last_invalid_signer,
            reason_code: Some(SignatureReasonCode::SignatureNotValid),
        };
    }
    if saw_api_error {
        return SignatureInfo {
            status: SignatureStatus::Unchecked,
            signer: None,
            reason_code: Some(SignatureReasonCode::VerifyError),
        };
    }
    SignatureInfo {
        status: SignatureStatus::Unsigned,
        signer: None,
        reason_code: None,
    }
}

#[cfg(windows)]
fn read_authenticode_signer_subject_only(path: &Path) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED;
    read_signer_subject_with_flags(path, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED)
}

#[cfg(windows)]
fn read_signer_subject_with_flags(path: &Path, content_flags: u32) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::Cryptography::{
        CERT_CONTEXT, CERT_FIND_SUBJECT_CERT, CERT_INFO, CERT_NAME_SIMPLE_DISPLAY_TYPE,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_INFO,
        CMSG_SIGNER_INFO_PARAM, CertCloseStore, CertFindCertificateInStore,
        CertFreeCertificateContext, CertGetNameStringW, CryptMsgClose, CryptMsgGetParam,
        CryptQueryObject, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };
    let wide: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();
    unsafe {
        let mut enc_type = 0u32;
        let mut content_type = 0u32;
        let mut format_type = 0u32;
        let mut store: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut msg: *mut core::ffi::c_void = std::ptr::null_mut();
        let ok = CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide.as_ptr().cast(),
            content_flags,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            &mut enc_type,
            &mut content_type,
            &mut format_type,
            &mut store,
            &mut msg,
            std::ptr::null_mut(),
        );
        if ok == 0 || msg.is_null() || store.is_null() {
            if !msg.is_null() {
                CryptMsgClose(msg);
            }
            if !store.is_null() {
                CertCloseStore(store, 0);
            }
            return None;
        }
        let mut signer_size = 0u32;
        let mut out_subject = None;
        if CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            std::ptr::null_mut(),
            &mut signer_size,
        ) != 0
            && signer_size > 0
        {
            let mut buf = vec![0u8; signer_size as usize];
            if CryptMsgGetParam(
                msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                buf.as_mut_ptr().cast(),
                &mut signer_size,
            ) != 0
            {
                let signer_info = &*(buf.as_ptr().cast::<CMSG_SIGNER_INFO>());
                let mut cert_info: CERT_INFO = std::mem::zeroed();
                cert_info.Issuer = signer_info.Issuer;
                cert_info.SerialNumber = signer_info.SerialNumber;
                let cert_ctx: *mut CERT_CONTEXT = CertFindCertificateInStore(
                    store,
                    X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                    0,
                    CERT_FIND_SUBJECT_CERT,
                    (&cert_info as *const CERT_INFO).cast(),
                    std::ptr::null(),
                );
                if !cert_ctx.is_null() {
                    let mut name_buf = vec![0u16; 512];
                    let len = CertGetNameStringW(
                        cert_ctx,
                        CERT_NAME_SIMPLE_DISPLAY_TYPE,
                        0,
                        std::ptr::null(),
                        name_buf.as_mut_ptr(),
                        name_buf.len() as u32,
                    );
                    if len > 1 {
                        out_subject =
                            Some(String::from_utf16_lossy(&name_buf[..(len - 1) as usize]));
                    }
                    CertFreeCertificateContext(cert_ctx);
                }
            }
        }
        CryptMsgClose(msg);
        CertCloseStore(store, 0);
        out_subject
    }
}

#[cfg(not(windows))]
pub fn inspect_authenticode_signature(path: Option<&Path>) -> crate::model::SignatureInfo {
    use crate::model::{SignatureInfo, SignatureReasonCode, SignatureStatus};
    if path.is_none() {
        return SignatureInfo {
            status: SignatureStatus::Unchecked,
            signer: None,
            reason_code: Some(SignatureReasonCode::NoExecutable),
        };
    }
    SignatureInfo {
        status: SignatureStatus::Unchecked,
        signer: None,
        reason_code: Some(SignatureReasonCode::UnsupportedPlatform),
    }
}

/// 경로 탈출(`..`, 절대 경로, 드라이브, 심볼릭 링크)과 비정상 크기(압축 폭탄)를 차단하며 ZIP을 해제한다.
/// 단일 최상위 래퍼 폴더만 있을 때는 그 폴더 경로를 반환해 기존 설치 구조에 바로 덮어쓸 수 있게 한다.
pub fn extract_zip_safely(zip_path: &Path, dest_dir: &Path, limits: &ZipLimits) -> Result<PathBuf> {
    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir)?;
    }
    fs::create_dir_all(dest_dir)?;

    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PatchCrabError::InvalidInput(msg!(ZipOpenFailed, detail = e)))?;

    if archive.len() > limits.max_files {
        let _ = fs::remove_dir_all(dest_dir);
        return Err(PatchCrabError::InvalidInput(msg!(ZipTooManyFiles, max = limits.max_files)));
    }

    let mut total_written = 0u64;
    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::InvalidInput(msg!(ZipEntryUnreadable, detail = e)));
            }
        };

        let raw_name = match entry.name() {
            Ok(name) => name.to_string(),
            Err(e) => {
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::InvalidInput(msg!(ZipNameUnreadable, detail = e)));
            }
        };
        if has_unsafe_zip_path(&raw_name) {
            let _ = fs::remove_dir_all(dest_dir);
            return Err(PatchCrabError::InvalidInput(msg!(ZipPathEscape, path = raw_name)));
        }

        // UNIX 심볼릭 링크 항목 차단
        if entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170000) == 0o120000)
        {
            let _ = fs::remove_dir_all(dest_dir);
            return Err(PatchCrabError::InvalidInput(msg!(ZipSymlink, path = raw_name)));
        }

        let Some(rel_path) = entry.enclosed_name() else {
            let _ = fs::remove_dir_all(dest_dir);
            return Err(PatchCrabError::InvalidInput(msg!(ZipPathInvalid, path = raw_name)));
        };

        let declared_size = entry.size();
        let compressed_size = entry.compressed_size();
        if declared_size > limits.max_total_bytes
            || (compressed_size > 0
                && declared_size > 1_048_576
                && declared_size / compressed_size > limits.max_ratio)
        {
            let _ = fs::remove_dir_all(dest_dir);
            return Err(PatchCrabError::InvalidInput(
                msg!(ZipEntryTooLarge),
            ));
        }

        let out_path = dest_dir.join(&rel_path);
        if entry.is_dir() {
            if let Err(e) = fs::create_dir_all(&out_path) {
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::Io(e));
            }
            continue;
        }
        if let Some(parent) = out_path.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::Io(e));
            }
            if has_symlink_component(dest_dir, parent) {
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::InvalidInput(
                    msg!(ZipSymlinkPath),
                ));
            }
        }

        let mut out_file = match File::create(&out_path) {
            Ok(f) => f,
            Err(e) => {
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::Io(e));
            }
        };
        let mut buf = vec![0u8; 32768];
        loop {
            let n = match entry.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    drop(out_file);
                    let _ = fs::remove_dir_all(dest_dir);
                    return Err(PatchCrabError::Io(e));
                }
            };
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            if total_written > limits.max_total_bytes {
                drop(out_file);
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::InvalidInput(
                    msg!(ZipTotalTooLarge),
                ));
            }
            if let Err(e) = out_file.write_all(&buf[..n]) {
                drop(out_file);
                let _ = fs::remove_dir_all(dest_dir);
                return Err(PatchCrabError::Io(e));
            }
        }
        #[cfg(not(windows))]
        crate::update::archive::set_zip_mode(&out_path, entry.unix_mode())?;
    }
    if cfg!(not(windows)) {
        return program_root(dest_dir);
    }

    // 단일 최상위 래퍼 폴더만 있으면 해당 폴더를 유효 루트로 반환한다.
    let top_entries: Vec<PathBuf> = fs::read_dir(dest_dir)?
        .flatten()
        .map(|e| e.path())
        .collect();
    if top_entries.len() == 1 && top_entries[0].is_dir() {
        Ok(top_entries[0].clone())
    } else {
        Ok(dest_dir.to_path_buf())
    }
}

#[cfg(not(windows))]
use crate::update::archive::program_root;

#[cfg(windows)]
fn program_root(dest_dir: &Path) -> Result<PathBuf> {
    Ok(dest_dir.to_path_buf())
}

fn has_unsafe_zip_path(raw: &str) -> bool {
    if raw.contains('\0') || raw.contains(':') {
        return true;
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return true;
    }
    let norm = raw.replace('\\', "/");
    for comp in Path::new(&norm).components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return true;
        }
    }
    norm.split('/').any(|seg| seg == "..")
}

fn has_symlink_component(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return true;
    };
    let mut cur = root.to_path_buf();
    for part in rel.components() {
        cur.push(part);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn make_zip(path: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
        let f = File::create(path).unwrap();
        let mut zw = ZipWriter::new(f);
        for (name, data, mode) in entries {
            let mut opts = SimpleFileOptions::default();
            if let Some(m) = mode {
                opts = opts.unix_permissions(*m);
            }
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn blocks_zip_slip_symlinks_and_oversized_payloads() {
        let tmp = tempfile::tempdir().unwrap();
        let stage = tmp.path().join("stage");

        let slip = tmp.path().join("slip.zip");
        make_zip(&slip, &[("../evil.txt", b"bad", None)]);
        assert!(extract_zip_safely(&slip, &stage, &ZipLimits::default()).is_err());
        assert!(!tmp.path().join("evil.txt").exists());

        let abs = tmp.path().join("abs.zip");
        make_zip(&abs, &[("C:/evil.txt", b"bad", None)]);
        assert!(extract_zip_safely(&abs, &stage, &ZipLimits::default()).is_err());

        let sym = tmp.path().join("sym.zip");
        {
            let f = File::create(&sym).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
                .unwrap();
            zw.finish().unwrap();
        }
        assert!(extract_zip_safely(&sym, &stage, &ZipLimits::default()).is_err());

        let big = tmp.path().join("big.zip");
        make_zip(&big, &[("App/big.bin", &vec![0u8; 4096], None)]);
        let tiny_limit = ZipLimits {
            max_files: 100,
            max_total_bytes: 1024,
            max_ratio: 1000,
        };
        assert!(extract_zip_safely(&big, &stage, &tiny_limit).is_err());
        assert!(!stage.exists());

        let good = tmp.path().join("good.zip");
        make_zip(&good, &[("MyApp-v2/app.exe", b"ok", None)]);
        let eff = extract_zip_safely(&good, &stage, &ZipLimits::default()).unwrap();
        assert_eq!(eff, stage.join("MyApp-v2"));
        assert_eq!(fs::read(eff.join("app.exe")).unwrap(), b"ok");
    }

    #[test]
    fn deletes_file_on_sha256_mismatch() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("pkg.exe");
        fs::write(&f, b"tampered").unwrap();
        let err = verify_sha256_or_delete(&f, &"a".repeat(64), &"b".repeat(64));
        assert!(err.is_err());
        assert!(!f.exists());
    }

    #[cfg(windows)]
    #[test]
    fn compares_real_windows_embedded_signed_exe_against_copy_unsigned_and_other_signer() {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge_proxy.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\pwahelper.exe",
            r"C:\Windows\System32\appverif.exe",
        ];
        let mut found: Vec<(PathBuf, SignerInfo)> = Vec::new();
        for raw in candidates {
            let p = Path::new(raw);
            if p.is_file() {
                let info = read_authenticode_signer(p);
                if info.trusted && info.subject.is_some() {
                    found.push((p.to_path_buf(), info));
                }
            }
        }
        assert!(
            !found.is_empty(),
            "테스트 PC에서 embedded Authenticode 서명된 Windows 실행 파일을 찾지 못함"
        );

        let tmp = tempfile::tempdir().unwrap();
        let copy_a = tmp.path().join("signed_a.exe");
        let copy_b = tmp.path().join("signed_b.exe");
        fs::copy(&found[0].0, &copy_a).unwrap();
        fs::copy(&found[0].0, &copy_b).unwrap();

        let same = compare_signers(Some(&copy_a), &copy_b);
        assert!(matches!(same, SignerComparison::Matches { .. }), "got {same:?}");

        let unsigned_exe = tmp.path().join("unsigned.exe");
        fs::write(&unsigned_exe, b"MZ-unsigned-placeholder").unwrap();
        let unsig = compare_signers(Some(&copy_a), &unsigned_exe);
        assert!(
            matches!(unsig, SignerComparison::UnsignedNew { .. }),
            "got {unsig:?}"
        );

        if let Some((other_path, _)) = found.iter().find(|(_, info)| info.subject != found[0].1.subject) {
            let other_copy = tmp.path().join("other_signer.exe");
            fs::copy(other_path, &other_copy).unwrap();
            let mismatch = compare_signers(Some(&copy_a), &other_copy);
            assert!(
                matches!(mismatch, SignerComparison::Mismatch { .. }),
                "got {mismatch:?}"
            );
        }

        let valid_sig = inspect_authenticode_signature(Some(&copy_a));
        assert_eq!(valid_sig.status, crate::model::SignatureStatus::Valid);
        assert!(valid_sig.signer.is_some());

        let missing_sig = inspect_authenticode_signature(Some(&tmp.path().join("missing.exe")));
        assert_eq!(missing_sig.status, crate::model::SignatureStatus::Unchecked);
        assert_eq!(
            missing_sig.reason_code,
            Some(crate::model::SignatureReasonCode::FileMissing)
        );

        let none_sig = inspect_authenticode_signature(None);
        assert_eq!(none_sig.status, crate::model::SignatureStatus::Unchecked);
        assert_eq!(
            none_sig.reason_code,
            Some(crate::model::SignatureReasonCode::NoExecutable)
        );

        let mut unsigned_pe = fs::read(&copy_a).unwrap();
        // Corrupt PE header bytes on a fake non-executable so WinVerifyTrust reports unchecked/error or unsigned.
        let unsigned_bin = tmp.path().join("plain_unsigned.bin");
        fs::write(&unsigned_bin, b"not-a-signed-pe").unwrap();
        let bad_sig = inspect_authenticode_signature(Some(&unsigned_bin));
        assert_eq!(bad_sig.status, crate::model::SignatureStatus::Unchecked);
        unsigned_pe.truncate(64);
        let tiny_exe = tmp.path().join("tiny.exe");
        fs::write(&tiny_exe, &unsigned_pe).unwrap();
        let tiny_sig = inspect_authenticode_signature(Some(&tiny_exe));
        assert!(matches!(
            tiny_sig.status,
            crate::model::SignatureStatus::Unsigned | crate::model::SignatureStatus::Unchecked
        ));
    }

    #[cfg(windows)]
    #[test]
    fn inspects_catalog_signed_where_exe_and_unsigned_temp_exe() {
        let where_path = Path::new(r"C:\Windows\System32\where.exe");
        assert!(where_path.is_file(), "where.exe must exist on Windows");
        let where_sig = inspect_authenticode_signature(Some(where_path));
        assert_eq!(
            where_sig.status,
            crate::model::SignatureStatus::Valid,
            "where.exe got {where_sig:?}"
        );
        assert!(
            where_sig.signer.as_deref().is_some_and(|s| !s.is_empty()),
            "where.exe signer missing: {where_sig:?}"
        );
        assert_eq!(where_sig.reason_code, None);

        let tmp = tempfile::tempdir().unwrap();
        let unsigned_copy = tmp.path().join("unsigned_temp.exe");
        fs::copy(std::env::current_exe().unwrap(), &unsigned_copy).unwrap();
        let unsigned_sig = inspect_authenticode_signature(Some(&unsigned_copy));
        assert_eq!(
            unsigned_sig.status,
            crate::model::SignatureStatus::Unsigned,
            "unsigned temp exe got {unsigned_sig:?}"
        );
        assert_eq!(unsigned_sig.signer, None);
        assert_eq!(unsigned_sig.reason_code, None);
    }
}
