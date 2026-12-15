use resvg::{tiny_skia, usvg};

fn write_asset(name: &str, bytes: &[u8]) {
    let path = std::path::Path::new("icons").join(name);
    if std::fs::read(&path).ok().as_deref() != Some(bytes) {
        std::fs::write(path, bytes).expect("write Hyper icon");
    }
}

fn icons() {
    println!("cargo:rerun-if-changed=icons/hyper.svg");
    let tree = usvg::Tree::from_data(include_bytes!("icons/hyper.svg"), &usvg::Options::default())
        .expect("parse Hyper SVG");
    let mut frames = Vec::new();
    for size in [
        16u32, 20, 24, 28, 30, 32, 36, 40, 44, 48, 50, 60, 64, 72, 80, 88, 96, 108, 120, 128, 144,
        150, 152, 180, 192, 256, 310, 512, 1024,
    ] {
        let mut pix = tiny_skia::Pixmap::new(size, size).unwrap();
        let scale = size as f32 / tree.size().width().max(tree.size().height());
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pix.as_mut(),
        );
        let pixels = pix.pixels();
        assert_eq!(pixels[0].alpha(), 0);
        assert!(pixels.iter().any(|p| p.alpha() > 0 && p.alpha() < 255));
        assert!(pixels
            .iter()
            .any(|p| [p.red(), p.green(), p.blue(), p.alpha()] == [28, 39, 76, 255]));
        let png = pix.encode_png().expect("encode RGBA icon");
        write_asset(&format!("{size}x{size}.png"), &png);
        if size == 512 {
            write_asset("icon.png", &png);
        }
        if size == 256 {
            write_asset("128x128@2x.png", &png);
        }
        if matches!(
            size,
            16 | 20
                | 24
                | 28
                | 32
                | 36
                | 40
                | 44
                | 48
                | 60
                | 64
                | 72
                | 80
                | 96
                | 128
                | 144
                | 192
                | 256
        ) {
            frames.push((size, png));
        }
    }
    let mut ico = vec![0, 0, 1, 0];
    ico.extend((frames.len() as u16).to_le_bytes());
    let mut offset = (6 + 16 * frames.len()) as u32;
    for (size, png) in &frames {
        let dim = *size as u8; // ICO represents 256 pixels with a zero byte.
        ico.extend([dim, dim, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in frames {
        ico.extend(png);
    }
    assert_eq!(ico.len(), offset as usize);
    write_asset("icon.ico", &ico);
}

// Windows can keep a running image mapped after its window is hidden.
// Leave the process alone and free Cargo's output name for the next debug build.
#[cfg(windows)]
fn prepare_debug_output() {
    use std::{env, fs, path::PathBuf};

    if env::var("PROFILE").as_deref() != Ok("debug") {
        return;
    }
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let dir = root.join("target/debug");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    if !out.starts_with(dir.join("build")) {
        return;
    }
    let exe = dir.join("hyper-manager.exe");
    if !fs::symlink_metadata(&exe).is_ok_and(|m| m.is_file()) {
        return;
    }
    // Probe write access without truncating or touching executable contents.
    let Err(error) = fs::OpenOptions::new().write(true).open(&exe) else {
        return;
    };
    if !matches!(error.raw_os_error(), Some(5 | 32)) {
        return;
    }
    // MoveFileW never replaces an existing backup.
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileW(from: *const u16, to: *const u16) -> i32;
    }
    let wide = |p: &std::path::Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let from = wide(&exe);
    let backup = dir.join(format!("hyper-manager-{}.running", std::process::id()));
    let to = wide(&backup);
    // Both UTF-16 buffers are NUL terminated and live through the call.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        println!(
            "cargo:warning=Could not move locked debug image: {}",
            std::io::Error::last_os_error()
        );
    }
}

fn main() {
    for path in [
        "src",
        "browser-test.cjs",
        "chrome/menu.js",
        "firefox/menu.js",
        "chrome/manifest.json",
        "firefox/manifest.json",
        "progress.tsx",
        "frontend/progress.html",
        "ui.tsx",
        "batch.ts",
        "BatchDialog.tsx",
        "hooks.ts",
        "dialogs.tsx",
        "TransferRow.tsx",
        "utils.ts",
        "types.ts",
        "api.ts",
        "fileType.ts",
        "confirmation.tsx",
        "frontend/confirmation.html",
        "completion.tsx",
        "frontend/completion.html",
        "frontend/settings.html",
        "settings.tsx",
        "preferences.ts",
        "icons/ATTRIBUTION.txt",
        "appearance.ts",
        "style.css",
        "button.tsx",
        "frontend/desktop.html",
        "vite.config.mjs",
        "package.json",
        "package-lock.json",
        "postcss.config.cjs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    if !std::path::Path::new("node_modules/vite").exists() {
        assert!(std::process::Command::new(npm)
            .arg("ci")
            .status()
            .expect("Install Node.js and npm")
            .success());
    }
    assert!(std::process::Command::new(npm)
        .args(["run", "build"])
        .status()
        .expect("npm build")
        .success());
    icons();
    tauri_build::build();
    #[cfg(windows)]
    prepare_debug_output();
}
