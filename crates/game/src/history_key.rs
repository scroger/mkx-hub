//! Windows cryptography for local match history. A signature binds a digest
//! to an installation. It does not attest to the identity of the player.
//! Use from a background worker only. No keys are persisted by this module.

use std::{fmt, fs::File, io, os::windows::io::AsRawHandle, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE,
        BCRYPT_ECDSA_PRIVATE_P256_MAGIC, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_KEY_HANDLE,
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair,
        BCryptGenRandom, BCryptGenerateKeyPair, BCryptImportKeyPair, BCryptSignHash,
        BCryptVerifySignature, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
        CryptUnprotectData,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        GetFileInformationByHandle,
    },
};
use zeroize::{Zeroize, Zeroizing};

// Separate the signing key from data accepted by the generic unwrap function.
// Both labels are public DPAPI contexts.
const KEY_CONTEXT: &[u8] = b"MKX Hub/history/signing-key/v1";
const DATA_CONTEXT: &[u8] = b"MKX Hub/history/local-data/v1";
const PLAIN_LIMIT: usize = 4096;
const SEALED_LIMIT: usize = 16 * 1024;

// BCRYPT_ECCKEY_BLOB: magic and coordinate width, then X, Y, and optionally d.
const HEADER: usize = 8;
const PUBLIC_SIZE: usize = HEADER + 64;
const PRIVATE_SIZE: usize = PUBLIC_SIZE + 32;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn check(status: i32) -> io::Result<()> {
    if status < 0 {
        return Err(io::Error::other(format!("CNG status {status:#x}")));
    }
    Ok(())
}

/// Check the file actually opened, including hard links. Callers must open
/// with FILE_FLAG_OPEN_REPARSE_POINT so a redirected leaf is visible here.
pub fn ensure_single_file(file: &File) -> io::Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the File owns the live handle and info is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1
        || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
    {
        return Err(invalid());
    }
    Ok(())
}

/// 256 fresh random bits. The caller must clear the result after use.
pub fn random_key() -> io::Result<[u8; 32]> {
    let mut key = [0; 32];
    // SAFETY: the system RNG takes a null provider and fills this whole array.
    check(unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            key.as_mut_ptr(),
            32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    })?;
    Ok(key)
}

/// A P-256 key owned by the Windows CNG provider.
pub struct Key(BCRYPT_KEY_HANDLE);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(<redacted>)")
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle is unique and was returned by a successful CNG call.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

impl Key {
    pub fn generate() -> io::Result<Self> {
        let mut handle = ptr::null_mut();
        // SAFETY: this is the Windows 10+ P-256 algorithm pseudo-handle.
        // The output pointer is writable. The new key is owned before finalization.
        unsafe {
            check(BCryptGenerateKeyPair(
                BCRYPT_ECDSA_P256_ALG_HANDLE,
                &mut handle,
                256,
                0,
            ))?;
            let key = Self(handle);
            check(BCryptFinalizeKeyPair(key.0, 0))?;
            Ok(key)
        }
    }

    fn import(bytes: &[u8], private: bool) -> io::Result<Self> {
        let (kind, magic, size) = if private {
            (
                BCRYPT_ECCPRIVATE_BLOB,
                BCRYPT_ECDSA_PRIVATE_P256_MAGIC,
                PRIVATE_SIZE,
            )
        } else {
            (
                BCRYPT_ECCPUBLIC_BLOB,
                BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
                PUBLIC_SIZE,
            )
        };
        if bytes.len() != size
            || bytes[..4] != magic.to_le_bytes()
            || bytes[4..HEADER] != 32u32.to_le_bytes()
        {
            return Err(invalid());
        }
        let mut handle = ptr::null_mut();
        // SAFETY: the input is a complete, size-checked blob of the selected type.
        // CNG validates its contents and writes a new handle on success.
        check(unsafe {
            BCryptImportKeyPair(
                BCRYPT_ECDSA_P256_ALG_HANDLE,
                ptr::null_mut(),
                kind,
                &mut handle,
                bytes.as_ptr(),
                size as u32,
                0,
            )
        })?;
        Ok(Self(handle))
    }

    fn export(&self, bytes: &mut [u8], kind: *const u16) -> io::Result<()> {
        let mut written = 0;
        // SAFETY: callers pass only the static ECC blob identifiers and a fixed
        // buffer. CNG checks its capacity and borrows the key during this call.
        check(unsafe {
            BCryptExportKey(
                self.0,
                ptr::null_mut(),
                kind,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                &mut written,
                0,
            )
        })?;
        if written as usize != bytes.len() {
            return Err(invalid());
        }
        Ok(())
    }

    /// Big-endian X || Y without the Windows header.
    pub fn public(&self) -> io::Result<[u8; 64]> {
        let mut blob = [0; PUBLIC_SIZE];
        self.export(&mut blob, BCRYPT_ECCPUBLIC_BLOB)?;
        Ok(blob[HEADER..].try_into().unwrap())
    }

    /// Encrypt the key for this Windows user before any persistence.
    pub fn protected(&self) -> io::Result<Vec<u8>> {
        let mut blob = Zeroizing::new([0; PRIVATE_SIZE]);
        self.export(&mut blob[..], BCRYPT_ECCPRIVATE_BLOB)?;
        dpapi(&blob[..], KEY_CONTEXT, false)
    }

    pub fn from_protected(bytes: &[u8]) -> io::Result<Self> {
        let blob = Zeroizing::new(dpapi(bytes, KEY_CONTEXT, true)?);
        Self::import(&blob, true)
    }

    /// Sign a SHA-256 digest. The signature is a fixed-width, big-endian r || s.
    pub fn sign(&self, digest: &[u8; 32]) -> io::Result<[u8; 64]> {
        let mut signature = [0; 64];
        let mut written = 0;
        // SAFETY: both buffers have the given lengths, and ECDSA has no padding parameters.
        check(unsafe {
            BCryptSignHash(
                self.0,
                ptr::null(),
                digest.as_ptr(),
                32,
                signature.as_mut_ptr(),
                64,
                &mut written,
                0,
            )
        })?;
        if written != 64 {
            return Err(invalid());
        }
        Ok(signature)
    }
}

/// Invalid keys, malformed signatures and provider errors all fail closed.
pub fn verify(public: &[u8; 64], digest: &[u8; 32], signature: &[u8; 64]) -> bool {
    let mut blob = [0; PUBLIC_SIZE];
    blob[..4].copy_from_slice(&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob[4..HEADER].copy_from_slice(&32u32.to_le_bytes());
    blob[HEADER..].copy_from_slice(public);
    let Ok(key) = Key::import(&blob, false) else {
        return false;
    };
    // SAFETY: key lives across this synchronous call, with the fixed-length
    // digest and signature arrays. Only STATUS_SUCCESS accepts a signature.
    unsafe {
        BCryptVerifySignature(
            key.0,
            ptr::null(),
            digest.as_ptr(),
            32,
            signature.as_ptr(),
            64,
            0,
        ) == 0
    }
}

/// Protect a nonempty local secret or checkpoint up to 4096 bytes for this Windows user.
pub fn protect(bytes: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(bytes, DATA_CONTEXT, false)
}

/// Unwrap local data. Callers must validate the record and clear any sensitive plaintext.
pub fn unprotect(bytes: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(bytes, DATA_CONTEXT, true)
}

fn dpapi(bytes: &[u8], context: &[u8], decrypt: bool) -> io::Result<Vec<u8>> {
    let (input_limit, output_limit) = if decrypt {
        (SEALED_LIMIT, PLAIN_LIMIT)
    } else {
        (PLAIN_LIMIT, SEALED_LIMIT)
    };
    if bytes.is_empty() || bytes.len() > input_limit {
        return Err(invalid());
    }
    let input = |slice: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: slice.len() as u32,
        pbData: slice.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: both inputs are read-only and live for the call. The API
    // allocates the output and returns its size. No prompts or machine scope.
    let ok = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input(bytes),
                ptr::null_mut(),
                &input(context),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptProtectData(
                &input(bytes),
                ptr::null(),
                &input(context),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if out.pbData.is_null() {
        return Err(invalid());
    }
    // SAFETY: on success DPAPI returned a unique LocalAlloc buffer. Copy
    // bounded results only, then clear and free the allocation on both paths.
    unsafe {
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = if data.is_empty() || data.len() > output_limit {
            Err(invalid())
        } else {
            Ok(data.to_vec())
        };
        data.zeroize();
        LocalFree(out.pbData.cast());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn signs_and_verifies_before_and_after_private_key_reload() {
        let key = Key::generate().unwrap();
        let public = key.public().unwrap();
        let wrapped = key.protected().unwrap();
        let digest = Sha256::digest(b"example match").into();
        let signature = key.sign(&digest).unwrap();
        assert_eq!(format!("{key:?}"), "Key(<redacted>)");
        drop(key);

        let recovered = Key::from_protected(&wrapped).unwrap();
        assert_eq!(recovered.public().unwrap(), public);
        assert!(verify(&public, &digest, &signature));
        assert!(verify(&public, &digest, &recovered.sign(&digest).unwrap()));

        let other = Key::generate().unwrap();
        assert!(!verify(&other.public().unwrap(), &digest, &signature));
        assert!(!verify(&[0; 64], &digest, &signature));
        assert!(!verify(&public, &[0; 32], &signature));
        let mut changed = signature;
        changed[63] ^= 1;
        assert!(!verify(&public, &digest, &changed));
    }

    #[test]
    fn dpapi_separates_signing_keys_and_other_protected_data() {
        let key = Key::generate().unwrap();
        let mut wrapped = key.protected().unwrap();
        assert!(unprotect(&wrapped).is_err());
        assert!(Key::from_protected(&protect(&[0; PRIVATE_SIZE]).unwrap()).is_err());
        assert!(Key::from_protected(&wrapped[..wrapped.len() / 2]).is_err());
        *wrapped.last_mut().unwrap() ^= 1;
        assert!(Key::from_protected(&wrapped).is_err());

        let secret = Zeroizing::new(random_key().unwrap());
        let sealed = protect(&secret[..]).unwrap();
        let plain = Zeroizing::new(unprotect(&sealed).unwrap());
        assert!(plain[..] == secret[..]);
        assert!(unprotect(&sealed[..sealed.len() / 2]).is_err());
        assert!(protect(&[]).is_err());
        assert!(unprotect(&[]).is_err());
        assert!(protect(&[0; PLAIN_LIMIT + 1]).is_err());
        assert!(unprotect(&[0; SEALED_LIMIT + 1]).is_err());
        assert!(Key::from_protected(&[]).is_err());
    }
}
