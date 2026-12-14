use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};

pub const HOST: &str = "dev.hyper";
const FIREFOX: &str = "brook@local.download";

pub fn chrome_origin() -> R<String> {
    let manifest: Value = serde_json::from_str(include_str!("../chrome/manifest.json"))?;
    let key = STANDARD.decode(manifest["key"].as_str().unwrap_or_default())?;
    anyhow::ensure!(key.len() > 128);
    let hash = Sha256::digest(key);
    let id: String = hash[..16]
        .iter()
        .flat_map(|b| [b >> 4, b & 15])
        .map(|v| (b'a' + v) as char)
        .collect();
    Ok(format!("chrome-extension://{id}/"))
}

pub fn caller(args: &[String]) -> bool {
    let first = args.get(1).map(String::as_str).unwrap_or("");
    if first.starts_with("chrome-extension://") {
        return chrome_origin().is_ok_and(|origin| first == origin);
    }
    args.get(2).is_some_and(|s| s == FIREFOX)
        && matches!(
            Path::new(first).file_name().and_then(|v| v.to_str()),
            Some("dev.hyper.json" | "dev.brook.json")
        )
}

fn manifest(exe: &Path, firefox: bool) -> R<Value> {
    let mut data =
        json!({"name":HOST,"path":exe,"description":"Hyper download confirmation","type":"stdio"});
    if firefox {
        data["allowed_extensions"] = json!([FIREFOX]);
    } else {
        data["allowed_origins"] = json!([chrome_origin()?]);
    }
    Ok(data)
}

fn install_file(folder: &Path, exe: &Path, firefox: bool) -> R<PathBuf> {
    fs::create_dir_all(folder)?;
    let file = folder.join("dev.hyper.json");
    let bytes = serde_json::to_vec_pretty(&manifest(exe, firefox)?)?;
    if fs::read(&file).ok().as_ref() != Some(&bytes) {
        let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&file)?;
    }
    Ok(file)
}

#[cfg(windows)]
fn install_one(base: &Path, exe: &Path, vendor: &str, firefox: bool) -> R<()> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let file = install_file(
        &base.join(if firefox { "firefox" } else { "chromium" }),
        exe,
        firefox,
    )?;
    let key = format!("Software\\{vendor}\\NativeMessagingHosts\\{HOST}");
    let (reg, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(key)?;
    reg.set_value(
        "",
        &file
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Invalid native path"))?,
    )?;
    Ok(())
}

#[cfg(any(target_os = "linux", test, debug_assertions))]
fn linux_hosts(home: &Path, config: &Path, exe: &Path) -> [R<PathBuf>; 3] {
    [
        install_file(
            &config.join("google-chrome/NativeMessagingHosts"),
            exe,
            false,
        ),
        install_file(&config.join("chromium/NativeMessagingHosts"), exe, false),
        install_file(&home.join(".mozilla/native-messaging-hosts"), exe, true),
    ]
}

pub fn install(base: &Path) -> R<String> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    let exe = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .unwrap_or(exe);
    #[cfg(windows)]
    let results = [
        install_one(base, &exe, "Google\\Chrome", false),
        install_one(base, &exe, "Chromium", false),
        install_one(base, &exe, "Mozilla", true),
    ];
    #[cfg(target_os = "linux")]
    let results = {
        let home =
            PathBuf::from(std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("Missing home"))?);
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let _ = base;
        linux_hosts(&home, &config, &exe)
    };
    let missed: Vec<_> = ["Chrome", "Chromium", "Firefox"]
        .into_iter()
        .zip(results)
        .filter_map(|(name, r)| r.err().map(|_| name))
        .collect();
    Ok(if missed.is_empty() {
        "Native hosts registered".into()
    } else {
        format!("Registration failed for {}", missed.join(", "))
    })
}

#[cfg(any(debug_assertions, test))]
pub fn verify() -> R<()> {
    let tmp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target"))?;
    let home = tmp.path().join("home");
    for item in linux_hosts(
        &home,
        &home.join(".config"),
        Path::new("/opt/hyper/hyper-manager"),
    ) {
        let file = item?;
        let data: Value = serde_json::from_slice(&fs::read(file)?)?;
        anyhow::ensure!(data["path"] == "/opt/hyper/hyper-manager");
    }
    for firefox in [false, true] {
        let path = install_file(tmp.path(), &std::env::current_exe()?, firefox)?;
        let data: Value = serde_json::from_slice(&fs::read(path)?)?;
        anyhow::ensure!(data["name"] == HOST && data["type"] == "stdio");
        if firefox {
            anyhow::ensure!(data["allowed_extensions"][0] == FIREFOX);
        } else {
            anyhow::ensure!(caller(&[String::new(), chrome_origin()?]));
        }
    }
    Ok(())
}
