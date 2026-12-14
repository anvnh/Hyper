//! Authenticated history encryption. The browser host and desktop share a user key.
use super::*;
use anyhow::{ensure, Context};
use base64::{engine::general_purpose::STANDARD, Engine};
use chacha20poly1305::{
    aead::{Aead, AeadCore, OsRng},
    KeyInit, XChaCha20Poly1305 as Cipher,
};
use std::{fs, io::Write, path::Path, sync::OnceLock};

#[cfg(windows)]
fn wrap(bytes: &[u8], protect: bool) -> R<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI allocates this buffer for the current user. Copy before freeing.
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), 1, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), 1, &mut out)
        };
        ensure!(ok != 0, "Cannot unlock this user's download history");
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}

#[cfg(target_os = "linux")]
fn wrap(bytes: &[u8], _: bool) -> R<Vec<u8>> {
    Ok(bytes.to_vec())
}

static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Cipher>>>> = OnceLock::new();

fn cipher(db: &Connection) -> R<Arc<Cipher>> {
    let path = Path::new(db.path().unwrap_or("")).to_owned();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some(key) = cache.get(&path) {
        return Ok(key.clone());
    }
    let key = if path.as_os_str().is_empty() {
        Cipher::generate_key(&mut OsRng).to_vec()
    } else {
        let secret = path.with_extension("hyper-key");
        if !secret.try_exists()? {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            tmp.write_all(&wrap(&Cipher::generate_key(&mut OsRng), true)?)?;
            tmp.as_file().sync_all()?;
            if let Err(e) = tmp.persist_noclobber(&secret) {
                if !secret.try_exists()? {
                    return Err(e.error.into());
                }
            }
        }
        wrap(&fs::read(secret)?, false)?
    };
    ensure!(key.len() == 32, "Invalid history key");
    let value = Arc::new(Cipher::new(key.as_slice().into()));
    cache.insert(path, value.clone());
    Ok(value)
}

pub fn encode(db: &Connection, job: &impl Serialize) -> R<String> {
    let nonce = Cipher::generate_nonce(&mut OsRng);
    let payload = serde_json::to_vec(job)?;
    let encrypted = cipher(db)?
        .encrypt(&nonce, payload.as_slice())
        .ok()
        .context("Cannot encrypt history")?;
    Ok(format!(
        "h1:{}",
        STANDARD.encode([nonce.as_slice(), &encrypted].concat())
    ))
}

pub fn decode(db: &Connection, data: &str) -> R<Job> {
    let Some(encoded) = data.strip_prefix("h1:") else {
        return Ok(serde_json::from_str(data)?);
    };
    decrypt(db, encoded)
}

pub fn unseal<T: serde::de::DeserializeOwned>(db: &Connection, data: &str) -> R<T> {
    decrypt(
        db,
        data.strip_prefix("h1:")
            .context("Invalid protected request")?,
    )
}

fn decrypt<T: serde::de::DeserializeOwned>(db: &Connection, encoded: &str) -> R<T> {
    let bytes = STANDARD.decode(encoded)?;
    ensure!(bytes.len() >= 40, "Invalid protected history");
    let payload = cipher(db)?
        .decrypt((&bytes[..24]).into(), &bytes[24..])
        .ok()
        .context("Cannot authenticate saved history")?;
    Ok(serde_json::from_slice(&payload)?)
}
