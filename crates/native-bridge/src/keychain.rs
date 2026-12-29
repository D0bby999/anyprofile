// SPDX-License-Identifier: AGPL-3.0-or-later

use storage_core::error::Result;
use storage_core::secrets::SecretStore;

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemKeychain;

#[cfg(target_os = "macos")]
mod imp {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use security_framework_sys::base::errSecDuplicateItem;
    use security_framework_sys::item::{
        kSecAttrAccount, kSecAttrLabel, kSecAttrService, kSecAttrSynchronizable, kSecClass,
        kSecClassGenericPassword, kSecMatchLimit, kSecMatchLimitAll, kSecReturnAttributes,
        kSecReturnData, kSecValueData,
    };
    use security_framework_sys::keychain_item::{
        SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate,
    };
    use std::ffi::c_void;
    use std::ptr;

    unsafe extern "C" {
        static kSecAttrAccessible: core_foundation::string::CFStringRef;
        static kSecAttrAccessibleWhenUnlockedThisDeviceOnly: core_foundation::string::CFStringRef;
        static kSecMatchLimitOne: core_foundation::string::CFStringRef;
    }

    use storage_core::error::{Result, StorageError};

    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
    const ERR_SEC_SUCCESS: i32 = 0;

    fn cf_key(raw: core_foundation::string::CFStringRef) -> CFString {
        unsafe { CFString::wrap_under_get_rule(raw) }
    }

    pub fn get(service: &str, account: &str) -> Result<Vec<u8>> {
        let query = unsafe {
            CFDictionary::from_CFType_pairs(&[
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword).as_CFType()),
                (cf_key(kSecAttrService), CFString::new(service).as_CFType()),
                (cf_key(kSecAttrAccount), CFString::new(account).as_CFType()),
                (cf_key(kSecMatchLimit), cf_key(kSecMatchLimitOne).as_CFType()),
                (cf_key(kSecReturnData), CFBoolean::true_value().as_CFType()),
            ])
        };
        let mut out: *const c_void = ptr::null();
        let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut out) };
        if status == ERR_SEC_ITEM_NOT_FOUND {
            return Err(StorageError::SecretNotFound);
        }
        if status != ERR_SEC_SUCCESS {
            return Err(StorageError::Other(format!("keychain get failed: OSStatus {status}")));
        }
        if out.is_null() {
            return Err(StorageError::SecretNotFound);
        }
        let data = unsafe { CFData::wrap_under_create_rule(out as _) };
        Ok(data.bytes().to_vec())
    }

    pub fn set(service: &str, account: &str, data: &[u8]) -> Result<()> {
        let item = unsafe {
            CFDictionary::from_CFType_pairs(&[
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword).as_CFType()),
                (cf_key(kSecAttrService), CFString::new(service).as_CFType()),
                (cf_key(kSecAttrAccount), CFString::new(account).as_CFType()),
                (cf_key(kSecAttrLabel), CFString::new("AnyProfile").as_CFType()),
                (cf_key(kSecValueData), CFData::from_buffer(data).as_CFType()),
                (cf_key(kSecAttrSynchronizable), CFBoolean::false_value().as_CFType()),
                (
                    cf_key(kSecAttrAccessible),
                    cf_key(kSecAttrAccessibleWhenUnlockedThisDeviceOnly).as_CFType(),
                ),
            ])
        };
        let status = unsafe { SecItemAdd(item.as_concrete_TypeRef(), ptr::null_mut()) };
        if status == ERR_SEC_SUCCESS {
            return Ok(());
        }
        if status != errSecDuplicateItem {
            return Err(StorageError::Other(format!("keychain add failed: OSStatus {status}")));
        }
        let query = unsafe {
            CFDictionary::from_CFType_pairs(&[
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword).as_CFType()),
                (cf_key(kSecAttrService), CFString::new(service).as_CFType()),
                (cf_key(kSecAttrAccount), CFString::new(account).as_CFType()),
            ])
        };
        let update = unsafe {
            CFDictionary::from_CFType_pairs(&[(
                cf_key(kSecValueData),
                CFData::from_buffer(data).as_CFType(),
            )])
        };
        let ustatus = unsafe {
            SecItemUpdate(query.as_concrete_TypeRef(), update.as_concrete_TypeRef())
        };
        if ustatus != ERR_SEC_SUCCESS {
            return Err(StorageError::Other(format!(
                "keychain update failed: OSStatus {ustatus}"
            )));
        }
        Ok(())
    }

    pub fn delete(service: &str, account: &str) -> Result<()> {
        let query = unsafe {
            CFDictionary::from_CFType_pairs(&[
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword).as_CFType()),
                (cf_key(kSecAttrService), CFString::new(service).as_CFType()),
                (cf_key(kSecAttrAccount), CFString::new(account).as_CFType()),
            ])
        };
        let status = unsafe { SecItemDelete(query.as_concrete_TypeRef()) };
        if status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND {
            Ok(())
        } else {
            Err(StorageError::Other(format!(
                "keychain delete failed: OSStatus {status}"
            )))
        }
    }

    pub fn accounts(service: &str) -> Result<Vec<String>> {
        let query = unsafe {
            CFDictionary::from_CFType_pairs(&[
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword).as_CFType()),
                (cf_key(kSecAttrService), CFString::new(service).as_CFType()),
                (cf_key(kSecMatchLimit), cf_key(kSecMatchLimitAll).as_CFType()),
                (cf_key(kSecReturnAttributes), CFBoolean::true_value().as_CFType()),
            ])
        };
        let mut out: *const c_void = ptr::null();
        let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut out) };
        if status == ERR_SEC_ITEM_NOT_FOUND || out.is_null() {
            return Ok(Vec::new());
        }
        if status != ERR_SEC_SUCCESS {
            return Err(StorageError::Other(format!(
                "keychain list failed: OSStatus {status}"
            )));
        }
        let arr: CFArray<CFDictionary<CFString, CFType>> =
            unsafe { CFArray::wrap_under_create_rule(out as _) };
        let acct_key = unsafe { cf_key(kSecAttrAccount) };
        let mut res = Vec::new();
        for dict in arr.iter() {
            if let Some(val) = dict.find(&acct_key)
                && let Some(s) = val.downcast::<CFString>()
            {
                res.push(s.to_string());
            }
        }
        Ok(res)
    }

    pub fn supports_listing() -> bool {
        true
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };

    use storage_core::error::{Result, StorageError};

    const MAX_BLOB: usize = 5 * 512;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn target(service: &str, account: &str) -> Vec<u16> {
        wide(&format!("{service}/{account}"))
    }

    pub fn get(service: &str, account: &str) -> Result<Vec<u8>> {
        let name = target(service, account);
        let mut cred: *mut CREDENTIALW = ptr::null_mut();
        let ok = unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Err(StorageError::SecretNotFound);
            }
            return Err(StorageError::Other(format!("CredReadW failed: {err}")));
        }
        let data = unsafe {
            let v = if (*cred).CredentialBlob.is_null() || (*cred).CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(
                    (*cred).CredentialBlob,
                    (*cred).CredentialBlobSize as usize,
                )
                .to_vec()
            };
            CredFree(cred as *const _);
            v
        };
        Ok(data)
    }

    pub fn set(service: &str, account: &str, data: &[u8]) -> Result<()> {
        if data.len() > MAX_BLOB {
            return Err(StorageError::InvalidInput(
                "secret is too large for Windows Credential Manager".into(),
            ));
        }
        let mut name = target(service, account);
        let mut user = wide(account);
        let mut buf = data.to_vec();
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            Comment: ptr::null_mut(),
            LastWritten: unsafe { std::mem::zeroed() },
            CredentialBlobSize: buf.len() as u32,
            CredentialBlob: if buf.is_empty() {
                ptr::null_mut()
            } else {
                buf.as_mut_ptr()
            },
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(StorageError::Other(format!("CredWriteW failed: {err}")));
        }
        Ok(())
    }

    pub fn delete(service: &str, account: &str) -> Result<()> {
        let name = target(service, account);
        let ok = unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_NOT_FOUND {
                return Err(StorageError::Other(format!("CredDeleteW failed: {err}")));
            }
        }
        Ok(())
    }

    pub fn accounts(_service: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    pub fn supports_listing() -> bool {
        false
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use storage_core::error::{Result, StorageError};

    pub fn get(_service: &str, _account: &str) -> Result<Vec<u8>> {
        Err(StorageError::SecretNotFound)
    }
    pub fn set(_service: &str, _account: &str, _data: &[u8]) -> Result<()> {
        Err(StorageError::Other("no OS keychain on this platform".into()))
    }
    pub fn delete(_service: &str, _account: &str) -> Result<()> {
        Ok(())
    }
    pub fn accounts(_service: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    pub fn supports_listing() -> bool {
        false
    }
}

impl SecretStore for SystemKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Vec<u8>> {
        imp::get(service, account)
    }

    fn set(&self, service: &str, account: &str, data: &[u8]) -> Result<()> {
        imp::set(service, account, data)
    }

    fn delete(&self, service: &str, account: &str) -> Result<()> {
        imp::delete(service, account)
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>> {
        imp::accounts(service)
    }

    fn supports_listing(&self) -> bool {
        imp::supports_listing()
    }
}
