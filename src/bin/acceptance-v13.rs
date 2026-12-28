// engine.rs is shared with the GUI binary; this tool does not call every helper
// (e.g. Format::from_index, locate_engine), so dead_code is allowed only here.
#[allow(dead_code, reason = "共用模組，此執行檔只用到一部分")]
#[path = "../engine.rs"]
mod engine;
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};
fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).expect("root"));
    let e = std::env::var_os("IMBC_TEST_ENGINE").map_or_else(
        || root.join("target/release/ImageMagick/magick.exe"),
        PathBuf::from,
    );
    let out = std::env::var_os("IMBC_TEST_OUTPUT")
        .map_or_else(|| root.join("work/focused"), PathBuf::from);
    fs::create_dir_all(&out).unwrap();
    let fixtures = root.join("tests/fixtures/acceptance-v13");
    let off = AtomicBool::new(false);
    let defaults = engine::Options::default();
    let options = engine::Options {
        target_icc: Some(PathBuf::from(
            r"C:\Windows\System32\spool\drivers\color\sRGB Color Space Profile.icm",
        )),
        ..Default::default()
    };
    for name in ["icc8.png", "pq-original.jxl", "hlg-original.jxl"] {
        for f in [
            engine::Format::Png,
            engine::Format::Tiff,
            engine::Format::Jxl,
            engine::Format::Psd,
        ] {
            let (p, v) = engine::convert_with_options(
                &e,
                &fixtures.join(name),
                &out,
                f,
                if name == "icc8.png" {
                    &options
                } else {
                    &defaults
                },
                &off,
            )
            .unwrap_or_else(|x| panic!("{name} {f:?}: {x}"));
            assert!(v.exact && v.icc, "{name}: {v}");
            println!("PASS {name} {f:?}: {v}; {}", p.display());
        }
    }
    let tools = e.parent().unwrap().parent().unwrap().join("JXL");
    for name in ["baseline-metadata.jpg", "progressive-metadata.jpg"] {
        let src = fixtures.join(name);
        let before = fs::read(&src).unwrap();
        let (packed, h, ok) =
            engine::jpeg_reconstruction(&tools, &src, &out, true, None, &off).unwrap();
        assert!(ok, "{name}: JPEG to JXL was not verified");
        let (restored, h2, ok) =
            engine::jpeg_reconstruction(&tools, &packed, &out, false, Some(&src), &off).unwrap();
        assert!(ok, "{name}: JXL to JPEG was not verified");
        assert_eq!(h, h2, "{name}: SHA-256 differs between directions");
        assert_eq!(
            before,
            fs::read(restored).unwrap(),
            "{name}: restored JPEG bytes differ"
        );
        assert_eq!(
            before,
            fs::read(src).unwrap(),
            "{name}: source JPEG was modified"
        );
        println!(
            "PASS JPEG bytes {name} length={} SHA256={h}; EXIF/XMP/ICC/COM included",
            before.len()
        );
    }
    // 所有工作已結束；沒有保留中的暫存時移除本執行個體的擁有權日誌。
    engine::shutdown_instance();
}
