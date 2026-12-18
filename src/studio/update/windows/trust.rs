//! Authenticate the file Windows will actually run. The profile-specific
//! EKU survives Azure's daily certificate rotation. Never accept a subject
//! name, a checksum alone, or the macOS unsigned-test environment variable.
use super::Version;
use sha2::{Digest, Sha256};
use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;
use std::ptr::{null_mut, read_unaligned};
use windows_sys::Win32::Security::{Cryptography::*, WinTrust::*};
use windows_sys::Win32::Storage::FileSystem::*;

// The exact Azure public-trust profile on the signed 0.1.24 and 0.1.25
// releases. The 311.97.1.0 EKU on these same certificates is shared by
// multiple publishers. Checking just the prefix would accept other apps.
const PROFILE: &str = "1.3.6.1.4.1.311.97.895964087.166153090.192422863.171221642";

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn profile(cert: *const CERT_CONTEXT) -> Option<String> {
    if cert.is_null() {
        return None;
    }
    let mut bytes = 0;
    // SAFETY: cert belongs to the open WinTrust state. The first call sizes
    // an aligned buffer. All returned pointers are used only while it lives.
    unsafe {
        let flag = CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG;
        if CertGetEnhancedKeyUsage(cert, flag, null_mut(), &mut bytes) == 0
            || bytes < size_of::<CTL_USAGE>() as u32
        {
            return None;
        }
        let mut buf = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let usage = buf.as_mut_ptr().cast::<CTL_USAGE>();
        if CertGetEnhancedKeyUsage(cert, flag, usage, &mut bytes) == 0 {
            return None;
        }
        for i in 0..(*usage).cUsageIdentifier {
            let id = *(*usage).rgpszUsageIdentifier.add(i as usize);
            let oid = CStr::from_ptr(id.cast()).to_str().ok()?;
            if oid == PROFILE {
                return Some(oid.to_owned());
            }
        }
    }
    None
}

fn verified_profile(path: &Path, file: &File) -> Option<String> {
    let path = wide(path.as_os_str());
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: file.as_raw_handle(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT | WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the path, file and both structures outlive the verification.
    // Read the verified signer, not an independent certificate from the file.
    // Close even failed verifications, after copying the OID.
    unsafe {
        let result = WinVerifyTrust(
            null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        let oid = (|| {
            if result != 0 || data.hWVTStateData.is_null() {
                return None;
            }
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            provider.as_ref()?;
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            signer.as_ref()?;
            let cert = WTHelperGetProvCertFromChain(signer, 0);
            profile(cert.as_ref()?.pCert)
        })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(
            null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        oid
    }
}

// The fixed version and the installer description are covered by the signature.
// The release asset name alone cannot distinguish Setup from a signed CLI.
fn metadata(path: &Path) -> Option<(Version, String)> {
    let path = wide(path.as_os_str());
    // SAFETY: Windows sizes and fills the version resource. VerQueryValue
    // returns pointers into it. Check lengths before reading fixed fields.
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        let buf = data.as_mut_ptr().cast();
        if GetFileVersionInfoW(path.as_ptr(), 0, size, buf) == 0 {
            return None;
        }
        let query = |key: &str| {
            let (mut ptr, mut len) = (null_mut(), 0);
            let key = wide(OsStr::new(key));
            (VerQueryValueW(buf, key.as_ptr(), &mut ptr, &mut len) != 0 && !ptr.is_null())
                .then_some((ptr, len as usize))
        };
        let (fixed, n) = query("\\")?;
        if n < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let f = read_unaligned(fixed.cast::<VS_FIXEDFILEINFO>());
        if f.dwSignature != 0xfeef04bd || f.dwFileVersionLS & 0xffff != 0 {
            return None;
        }
        let v = [
            f.dwFileVersionMS >> 16,
            f.dwFileVersionMS & 0xffff,
            f.dwFileVersionLS >> 16,
        ];
        let (lang, n) = query(r"\VarFileInfo\Translation")?;
        if n < 4 {
            return None;
        }
        let [lang, cp] = read_unaligned(lang.cast::<[u16; 2]>());
        let (text, len) = query(&format!(
            r"\StringFileInfo\{lang:04x}{cp:04x}\FileDescription"
        ))?;
        let text = std::slice::from_raw_parts(text.cast::<u16>(), len);
        Some((
            v,
            String::from_utf16(text)
                .ok()?
                // Inno pads FileDescription with spaces before the NUL.
                .trim_end_matches(['\0', ' '])
                .to_owned(),
        ))
    }
}

pub(super) fn lock(path: &Path) -> std::io::Result<File> {
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

pub(super) fn studio(path: &Path, version: Version) -> Option<String> {
    let file = lock(path).ok()?;
    let identity = verified_profile(path, &file)?;
    let (v, description) = metadata(path)?;
    (version == v && description == "ZigZag embroidery studio").then_some(identity)
}

/// Keep the handle through process creation to deny writes and deletion.
pub(super) fn installer(
    path: &Path,
    version: Version,
    expected: &str,
    sha: Option<&str>,
) -> Option<File> {
    let mut file = lock(path).ok()?;
    if let Some(sum) = sha {
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).ok()?;
        if format!("{:x}", hash.finalize()) != sum {
            return None;
        }
        std::io::Seek::rewind(&mut file).ok()?;
    }
    if verified_profile(path, &file)? != expected {
        return None;
    }
    let (v, description) = metadata(path)?;
    (v == version && description == "ZigZag Setup").then_some(file)
}
