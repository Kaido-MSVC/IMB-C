// engine.rs is shared with the GUI binary; this tool does not call every helper
// (e.g. Format::from_index, locate_engine), so dead_code is allowed only here.
#[allow(dead_code, reason = "共用模組，此執行檔只用到一部分")]
#[path = "../engine.rs"]
mod engine;
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};
#[expect(clippy::many_single_char_names, reason = "驗收腳本的區域短名")]
fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).expect("project root"))
        .canonicalize()
        .unwrap();
    let engine = std::env::var_os("IMBC_TEST_ENGINE").map_or_else(
        || root.join("target/release/ImageMagick/magick.exe"),
        PathBuf::from,
    );
    let tools = engine.parent().unwrap().parent().unwrap().join("JXL");
    let f = root.join("tests/fixtures");
    let out = std::env::var_os("IMBC_TEST_OUTPUT")
        .map_or_else(|| root.join("work/v13-regression"), PathBuf::from);
    fs::create_dir_all(&out).unwrap();
    let c = AtomicBool::new(false);
    let opt = engine::Options::default();
    let mut rows = Vec::new();
    let formats = [
        engine::Format::Webp,
        engine::Format::Png,
        engine::Format::Jpeg,
        engine::Format::Avif,
        engine::Format::Psd,
        engine::Format::Tiff,
        engine::Format::Jxl,
        engine::Format::Psb,
    ];
    let mut seeds = Vec::new();
    if std::env::args().any(|a| a == "--tail") {
        let (p, _) = engine::convert_with_options(
            &engine,
            &f.join("v13-hidden.png"),
            &out,
            engine::Format::Jpeg,
            &opt,
            &c,
        )
        .unwrap();
        let (j, _) = engine::convert_with_options(
            &engine,
            &f.join("v13-hidden.png"),
            &out,
            engine::Format::Jxl,
            &opt,
            &c,
        )
        .unwrap();
        seeds = vec![p.clone(), p.clone(), p.clone(), p.clone(), p.clone(), p, j];
    } else {
        for format in formats {
            let result = engine::convert_with_options(
                &engine,
                &f.join("v13-hidden.png"),
                &out,
                format,
                &opt,
                &c,
            );
            if matches!(format, engine::Format::Psd | engine::Format::Psb) {
                assert!(
                    result.unwrap_err().contains("Alpha"),
                    "hidden Alpha to {format:?} must be rejected"
                );
                println!("PASS hidden Alpha {format:?}: safely rejected");
                continue;
            }
            let (p, v) = result.unwrap();
            println!("PASS hidden RGBA {format:?}: {v}");
            rows.push(format!("hidden {format:?}: {v}"));
            seeds.push(p);
        }
        for src in &seeds {
            for format in formats {
                let result = engine::convert_with_options(&engine, src, &out, format, &opt, &c);
                if matches!(format, engine::Format::Psd | engine::Format::Psb)
                    && result.as_ref().is_err_and(|e| e.contains("Alpha"))
                {
                    rows.push(format!("Alpha -> {format:?}: safely rejected"));
                    continue;
                }
                if src.extension().unwrap() == "psd" && matches!(format, engine::Format::Webp) {
                    assert!(
                        result.unwrap_err().contains("無損像素驗證失敗"),
                        "fractional PSD to lossless WebP must be rejected"
                    );
                    rows.push(
                        "PSD fractional composite → lossless WebP: correctly rejected".into(),
                    );
                    continue;
                }
                let (_, v) =
                    result.unwrap_or_else(|e| panic!("{} -> {format:?}: {e}", src.display()));
                rows.push(format!("{} → {format:?}: {v}", src.display()));
            }
        }
        println!("PASS format pairs including explicit Alpha rejections");
        for n in ["v13-icc16.png", "v13-Rec2100PQ.png", "v13-Rec2100HLG.png"] {
            for format in [
                engine::Format::Png,
                engine::Format::Tiff,
                engine::Format::Jxl,
                engine::Format::Psd,
            ] {
                let (_, v) =
                    engine::convert_with_options(&engine, &f.join(n), &out, format, &opt, &c)
                        .unwrap();
                assert!(
                    v.exact && v.icc && v.input_depth == 16 && v.output_depth >= 16,
                    "{n} to {format:?}: exact 16-bit output with ICC expected, got {v}"
                );
                rows.push(format!("{n} {format:?}: {v}"));
                println!("PASS {n} {format:?}");
            }
            let before = fs::read_dir(&out).unwrap().count();
            assert!(
                engine::convert_with_options(
                    &engine,
                    &f.join(n),
                    &out,
                    engine::Format::Webp,
                    &opt,
                    &c
                )
                .unwrap_err()
                .contains("8-bit"),
                "{n}: 16-bit to WebP must be rejected as 8-bit only"
            );
            assert_eq!(
                before,
                fs::read_dir(&out).unwrap().count(),
                "{n}: rejected conversion left an output file"
            );
        }
    }
    // Quality changes must alter actual encoded output. Both remain classified as lossy.
    let a = engine::Options {
        avif_quality: 20,
        ..opt.clone()
    };
    let b = engine::Options {
        avif_quality: 90,
        ..opt.clone()
    };
    let (low, _) = engine::convert_with_options(
        &engine,
        &f.join("rgba-v12.png"),
        &out,
        engine::Format::Avif,
        &a,
        &c,
    )
    .unwrap();
    let (high, _) = engine::convert_with_options(
        &engine,
        &f.join("rgba-v12.png"),
        &out,
        engine::Format::Avif,
        &b,
        &c,
    )
    .unwrap();
    assert_ne!(
        fs::read(low).unwrap(),
        fs::read(high).unwrap(),
        "quality setting did not change the output"
    );
    // ICC conversion uses an embedded source profile and a separately selected target.
    let target = root.join("work/v13-target.icc");
    let profile =
        PathBuf::from(r"C:\Windows\System32\spool\drivers\color\sRGB Color Space Profile.icm");
    fs::copy(profile, &target).unwrap();
    let color = engine::Options {
        target_icc: Some(target.clone()),
        ..opt
    };
    let (_, v) = engine::convert_with_options(
        &engine,
        &f.join("v13-Rec2100PQ.png"),
        &out,
        engine::Format::Tiff,
        &color,
        &c,
    )
    .unwrap();
    assert!(
        v.transformed && v.icc && v.exact,
        "ICC conversion must be transformed, tagged and exact: {v}"
    );
    assert!(
        engine::convert_with_options(
            &engine,
            &f.join("v13-hidden.png"),
            &out,
            engine::Format::Png,
            &color,
            &c
        )
        .unwrap_err()
        .contains("沒有 ICC"),
        "ICC conversion without a source profile must be rejected"
    );
    fs::write(&target, b"bad ICC").unwrap();
    assert!(
        engine::convert_with_options(
            &engine,
            &f.join("v13-Rec2100PQ.png"),
            &out,
            engine::Format::Tiff,
            &color,
            &c
        )
        .is_err(),
        "invalid target ICC must be rejected"
    );
    let jpeg = seeds
        .iter()
        .find(|p| p.extension().is_some_and(|e| e == "jpg"))
        .unwrap();
    let (packed, _, verified) =
        engine::jpeg_reconstruction(&tools, jpeg, &out, true, None, &c).unwrap();
    assert!(verified, "JPEG to JXL was not verified");
    let (restored, _, verified) =
        engine::jpeg_reconstruction(&tools, &packed, &out, false, Some(jpeg), &c).unwrap();
    assert!(verified, "JXL to JPEG was not verified");
    assert_eq!(
        fs::read(jpeg).unwrap(),
        fs::read(restored).unwrap(),
        "restored JPEG bytes differ"
    );
    assert!(
        engine::jpeg_reconstruction(
            &tools,
            seeds
                .iter()
                .find(|p| p.extension().is_some_and(|e| e == "jxl"))
                .unwrap(),
            &out,
            false,
            None,
            &c
        )
        .is_err(),
        "pixel JXL must not reconstruct a JPEG"
    );
    assert!(
        engine::jpeg_reconstruction(
            &tools,
            &packed,
            &out,
            false,
            Some(&f.join("v13-hidden.png")),
            &c
        )
        .is_err(),
        "mismatched reference must be rejected"
    );
    for n in [
        "invalid-idat-v121.png",
        "animation.webp",
        "multipage-v12.tiff",
        "no-composite.psd",
    ] {
        let count = fs::read_dir(&out).unwrap().count();
        assert!(
            engine::convert_with_options(&engine, &f.join(n), &out, engine::Format::Jxl, &opt, &c)
                .is_err(),
            "{n}"
        );
        assert_eq!(
            count,
            fs::read_dir(&out).unwrap().count(),
            "{n}: rejected conversion left an output file"
        );
    }
    assert!(
        engine::convert_with_options(
            &engine,
            &f.join("v13-hidden.png"),
            &out,
            engine::Format::Png,
            &opt,
            &AtomicBool::new(true)
        )
        .unwrap_err()
        .contains("取消"),
        "cancelled conversion must report cancellation"
    );
    if !rows.is_empty() {
        fs::write(out.join("V13-RESULTS.txt"), rows.join("\n")).unwrap();
    }
    println!(
        "PASS: quality, ICC conversion/rejection, 16-bit WebP rejection, JPEG byte roundtrip/mismatch/strict rejection, corrupt/animated/multipage/PSD/cancel safety"
    );
}
