//! Installation-local secrets: protected with the user's DPAPI key on Windows,
//! and written owner-only everywhere.

use std::{fs, io::Write, path::Path};

/// Writes `bytes` atomically with owner-only permissions, creating the
/// directory as needed.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("a secret needs a parent directory"))?;
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    // `NamedTempFile` creates the file with owner-only permissions on Unix.
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Protects a secret for the current user. `purpose` is DPAPI entropy that
/// binds the sealed bytes to one use.
#[cfg(windows)]
pub(crate) fn seal(bytes: &[u8], purpose: &[u8]) -> Option<Vec<u8>> {
    dpapi::transform(bytes, purpose, true)
}

#[cfg(windows)]
pub(crate) fn unseal(bytes: &[u8], purpose: &[u8]) -> Option<Vec<u8>> {
    dpapi::transform(bytes, purpose, false)
}

/// Elsewhere the file's owner-only permissions are the protection.
#[cfg(not(windows))]
pub(crate) fn seal(bytes: &[u8], _purpose: &[u8]) -> Option<Vec<u8>> {
    Some(bytes.to_vec())
}

#[cfg(not(windows))]
pub(crate) fn unseal(bytes: &[u8], _purpose: &[u8]) -> Option<Vec<u8>> {
    Some(bytes.to_vec())
}

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    pub(super) fn transform(data: &[u8], purpose: &[u8], protect: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(data.len()).ok()?,
            pbData: data.as_ptr().cast_mut(),
        };
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(purpose.len()).ok()?,
            pbData: purpose.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: the input and entropy blobs point to live, correctly sized
        // buffers that DPAPI only reads. DPAPI allocates the output with
        // LocalAlloc; it is copied and then released with LocalFree below.
        let succeeded = unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            }
        };
        if succeeded == 0 || output.pbData.is_null() {
            return None;
        }
        // SAFETY: on success DPAPI returns `cbData` initialized bytes at `pbData`.
        let bytes =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
        // SAFETY: `pbData` was allocated by DPAPI and is freed exactly once.
        unsafe { LocalFree(output.pbData.cast()) };
        Some(bytes)
    }
}
