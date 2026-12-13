//! Category routing is resolved once, when the user chooses a destination.
use super::*;
use anyhow::ensure;
use std::collections::BTreeMap;

pub const RULES: &[(&str, &str)] = &[
    ("General", ""),
    (
        "Programs",
        "exe msi msix appx apk pkg deb rpm appimage run bat cmd jar",
    ),
    (
        "Compressed",
        "zip rar 7z tar tgz gz bz2 xz zst cab lz lzma tbz2 txz",
    ),
    ("Disk Images", "iso img dmg vhd vhdx vmdk"),
    (
        "Documents",
        "pdf doc docx odt rtf txt md csv xls xlsx ods ppt pptx odp epub mobi",
    ),
    ("Music", "mp3 wav flac aac m4a ogg opus wma aiff alac"),
    ("Video", "mp4 mkv avi mov webm mpg mpeg m4v wmv flv ts"),
    (
        "Images",
        "jpg jpeg png gif webp bmp svg tif tiff heic heif avif ico raw",
    ),
];

pub fn known(category: &str) -> bool {
    RULES.iter().any(|(key, _)| category == *key)
}

pub fn detect(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    RULES
        .iter()
        .find(|(_, extensions)| {
            extensions
                .split_whitespace()
                .any(|e| e.eq_ignore_ascii_case(ext))
        })
        .map_or("General", |(key, _)| *key)
}

type Folders = BTreeMap<String, PathBuf>;

pub fn folders(db: &Connection) -> R<Folders> {
    let mut q = db.prepare_cached("SELECT category,path FROM category_folders")?;
    let rows = q.query_map([], |r| {
        Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?)))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn validate(value: &Value) -> R<Folders> {
    let mut paths = Folders::new();
    for (key, path) in serde_json::from_value::<BTreeMap<String, String>>(value.clone())? {
        ensure!(known(&key), "Unknown download category");
        if !path.trim().is_empty() {
            paths.insert(key, management::directory(&path)?);
        }
    }
    Ok(paths)
}

pub fn save(tx: &Connection, paths: Folders) -> R<()> {
    tx.execute("DELETE FROM category_folders", [])?;
    for (key, path) in paths {
        tx.execute(
            "INSERT INTO category_folders VALUES(?,?)",
            rusqlite::params![key, path.to_string_lossy()],
        )?;
    }
    Ok(())
}
