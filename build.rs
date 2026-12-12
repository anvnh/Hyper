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

fn main() {
    for path in [
        "browser-test.cjs", "chrome/menu.js", "firefox/menu.js", "chrome/manifest.json", "firefox/manifest.json",
        "ui.tsx", "hooks.ts", "dialogs.tsx", "TransferRow.tsx", "utils.ts", "types.ts", "api.ts",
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
    tauri_build::build()
}
