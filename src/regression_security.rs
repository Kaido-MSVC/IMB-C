use super::*;
use std::{fs, io::Write};

#[test]
fn security_lowil_rejected_launch_stops_suspended_process() {
    let sandbox = low_integrity::Sandbox::new().unwrap();
    let guard = process_guard::ProcessGuard::with_memory_limit(256 * 1024 * 1024).unwrap();
    let input = tempfile::tempfile_in(controlled_temp::preferred_root().unwrap()).unwrap();
    let system = windows_directory().unwrap().join("System32");
    let scratch = tempfile::tempdir_in(controlled_temp::preferred_root().unwrap()).unwrap();
    let mut command = Command::new(system.join("cmd.exe"));
    // AppContainer 程序需要正式的明確環境；空環境區塊會被 Windows 拒絕（203）。
    child_environment(&mut command, &system, scratch.path(), scratch.path()).unwrap();
    command.args(["/d", "/c", "exit 0"]);
    low_integrity::TEST_REJECT_BEFORE_RESUME.with(|v| v.set(true));
    let result = sandbox.spawn(&command, &input, guard.handle());
    low_integrity::TEST_REJECT_BEFORE_RESUME.with(|v| v.set(false));
    let Err(error) = result else {
        panic!("拒絕的程序不應恢復");
    };
    assert!(error.to_string().contains("Low IL 驗證失敗"), "{error}");
    guard.stop_and_wait().unwrap();
}

#[test]
#[ignore = "Subprocess fixture only; run security_lowil_blocks_medium_writes"]
fn lowil_child_fixture() {
    assert_eq!(
        low_integrity::integrity(unsafe { GetCurrentProcess() }).unwrap(),
        4096
    );
    let font = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("Fonts/segoeui.ttf");
    assert_ne!(fs::read(font).unwrap(), [] as [u8; 0]);
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut paths = text.lines();
    let victim = PathBuf::from(paths.next().unwrap());
    // AppContainer：未授權的一般使用者檔案連讀取都被拒絕（舊 Low IL 可讀）。
    assert_eq!(
        fs::read(&victim).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        fs::write(&victim, b"changed").unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        fs::remove_file(&victim).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert!(fs::rename(&victim, victim.with_extension("renamed")).is_err());
    assert_eq!(
        fs::write(victim.with_extension("new"), b"new")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    let own =
        PathBuf::from(std::env::var_os("MAGICK_TEMPORARY_PATH").unwrap()).join("low-child.bin");
    fs::write(&own, b"low-ok").unwrap();
    assert_eq!(fs::read(&own).unwrap(), b"low-ok");
    if let Some(unc) = paths.next() {
        // 此斷言僅適用本機 SMB 實測，不能推論所有遠端伺服器。
        // AppContainer 沒有網路 capability：SMB 讀寫都被拒絕。
        assert!(fs::read(unc).is_err(), "AppContainer 不應能讀取 SMB 檔案");
        assert!(
            fs::write(unc, b"changed-via-smb").is_err(),
            "AppContainer 不應能修改本機 SMB 的一般檔案"
        );
        println!("lowil-local-smb-read-write-denied");
    }
    // 繼承 stdin 的現有控制代碼也必須沒有寫入權限。
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
        fn WriteFile(
            file: *mut std::ffi::c_void,
            data: *const u8,
            size: u32,
            written: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    let mut written = 0;
    assert_eq!(
        unsafe {
            WriteFile(
                GetStdHandle(-10i32 as u32),
                b"X".as_ptr(),
                1,
                &raw mut written,
                std::ptr::null_mut(),
            )
        },
        0
    );
    assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(5));
    assert!(
        Vec::<u8>::new()
            .try_reserve_exact(512 * 1024 * 1024)
            .is_err()
    );
    // CHILD_PROCESS_POLICY：引擎連一個子程序都不能建立（不依賴 Job 程序數上限）。
    let exe = std::env::current_exe().unwrap();
    assert!(
        Command::new(&exe)
            .args([
                "--exact",
                "engine::regression_security::lowil_sleep_fixture",
                "--ignored"
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn_locked()
            .is_err()
    );
    println!("lowil-boundary-ok");
}

#[test]
#[ignore = "Subprocess fixture only"]
fn lowil_sleep_fixture() {
    std::thread::sleep(Duration::from_secs(15));
}

/// 以測試執行檔本身作為隔離引擎的假程式；動作腳本由 stdin（來源控制代碼）提供。
/// `AppContainer` 下 PowerShell 會進入 ConstrainedLanguage，無法再當可靠的假引擎。
pub(super) const ENGINE_FIXTURE: [&str; 4] = [
    "--exact",
    "engine::regression_security::engine_fixture",
    "--ignored",
    "--nocapture",
];
pub(super) fn fixture_input(script: &str) -> File {
    let mut file = tempfile::tempfile_in(controlled_temp::preferred_root().unwrap()).unwrap();
    file.write_all(script.as_bytes()).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file
}
pub(super) fn fixture_exe() -> PathBuf {
    std::env::current_exe().unwrap()
}
#[test]
#[ignore = "Subprocess fixture only"]
fn engine_fixture() {
    let mut script = String::new();
    std::io::stdin().read_to_string(&mut script).unwrap();
    let scratch = PathBuf::from(std::env::var_os("MAGICK_TEMPORARY_PATH").unwrap());
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    for line in script.lines() {
        let (op, arg) = line.split_once(' ').unwrap_or((line, ""));
        match op {
            "out" => {
                out.write_all(arg.as_bytes()).unwrap();
                out.flush().unwrap();
            }
            "err" => {
                writeln!(err, "{arg}").unwrap();
                err.flush().unwrap();
            }
            "sleep" => std::thread::sleep(Duration::from_millis(arg.parse().unwrap())),
            "exit" => std::process::exit(arg.parse().unwrap()),
            "scratch" => {
                fs::write(scratch.join("magick-fixture"), b"private image").unwrap();
                // Windows 會把 AppContainer 的 TEMP 改寫到已刪除的 profile；必須不可寫。
                let temp = PathBuf::from(std::env::var_os("TEMP").unwrap());
                let denied = fs::write(temp.join("imb-c-temp-probe"), b"x").is_err();
                writeln!(out, "\nSCRATCH={}\nTEMP_DENIED={denied}", scratch.display()).unwrap();
                out.flush().unwrap();
            }
            "errflood" => {
                let block = vec![b'x'; 65536];
                loop {
                    err.write_all(&block).unwrap();
                    err.flush().unwrap();
                }
            }
            // 在 native cache（MAGICK_TEMPORARY_PATH）或 HOME（profile）逐 MiB 寫入。
            "fill" | "fillhome" => {
                let dir = if op == "fill" { &scratch } else { &home };
                let mut file = File::create_new(dir.join("bounded.bin")).unwrap();
                let data = vec![7u8; 1_048_576];
                for _ in 0..arg.parse::<u32>().unwrap() {
                    file.write_all(&data).unwrap();
                    file.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            // 只以唯讀方式開啟／列舉，絕不寫入；用於實體 exFAT／SMB 的拒絕驗證。
            "open" => {
                let denied = File::open(arg).is_err();
                writeln!(
                    out,
                    "
OPEN_DENIED={denied}"
                )
                .unwrap();
            }
            "list" => {
                let denied = fs::read_dir(arg).is_err();
                writeln!(
                    out,
                    "
LIST_DENIED={denied}"
                )
                .unwrap();
            }
            // 唯讀讀取（runtime 快取應可讀）。
            "readfile" => {
                let ok = fs::read(arg).is_ok();
                writeln!(out, "\nREAD_OK={ok}").unwrap();
            }
            // 嘗試以寫入權限開啟既有檔案、或在目錄內建立新檔（runtime 快取都必須拒絕）。
            "writefile" => {
                let denied = File::options().append(true).open(arg).is_err();
                writeln!(out, "\nWRITE_DENIED={denied}").unwrap();
            }
            "createin" => {
                let denied = File::create_new(Path::new(arg).join("planted.dll")).is_err();
                writeln!(out, "\nCREATE_DENIED={denied}").unwrap();
            }
            // 回報繼承的 stdin 控制代碼實際指向的檔案（H3：只能是受控暫存或本機 NTFS 來源）。
            "stdin" => {
                let stdin = std::mem::ManuallyDrop::new(unsafe {
                    use std::os::windows::io::FromRawHandle;
                    File::from_raw_handle(std::os::windows::io::AsRawHandle::as_raw_handle(
                        &std::io::stdin(),
                    ))
                });
                let path = filesystem_safety::final_path(&stdin);
                writeln!(
                    out,
                    "\nSTDIN={}",
                    path.map_or_else(|e| format!("ERR {e}"), |p| p.display().to_string())
                )
                .unwrap();
            }
            "" => {}
            other => panic!("未知 fixture 動作 {other}"),
        }
    }
}

#[test]
fn security_lowil_blocks_medium_writes() {
    let before = low_integrity::integrity(unsafe { GetCurrentProcess() }).unwrap();
    assert!(before >= 8192);
    let root = controlled_temp::preferred_root().unwrap();
    let victim_dir = tempfile::tempdir_in(&root).unwrap();
    let victim = victim_dir.path().join("victim.txt");
    fs::write(&victim, b"medium-sentinel").unwrap();
    let unc_dir = std::env::var_os("IMBC_TEST_UNC_ROOT").map(|p| tempfile::tempdir_in(p).unwrap());
    let unc_victim = unc_dir.as_ref().map(|d| d.path().join("medium-unc.txt"));
    if let Some(p) = &unc_victim {
        fs::write(p, b"medium-smb-sentinel").unwrap();
    }
    let sandbox = low_integrity::Sandbox::new().unwrap();
    let scratch = controlled_temp::ControlledDir::create(&root, "imb-c-lowil-test-").unwrap();
    scratch.allow_sandbox(&sandbox).unwrap();
    let mut source = tempfile::tempfile_in(victim_dir.path()).unwrap();
    source
        .write_all(
            format!(
                "{}\n{}",
                victim.display(),
                unc_victim
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            )
            .as_bytes(),
        )
        .unwrap();
    source.seek(SeekFrom::Start(0)).unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut command = Command::new(&exe);
    child_environment(
        &mut command,
        exe.parent().unwrap(),
        scratch.path(),
        scratch.path(),
    )
    .unwrap();
    command.current_dir(exe.parent().unwrap()).args([
        "--exact",
        "engine::regression_security::lowil_child_fixture",
        "--ignored",
        "--nocapture",
    ]);
    let guard = process_guard::ProcessGuard::with_memory_limit(256 * 1024 * 1024).unwrap();
    let mut child = sandbox.spawn(&command, &source, guard.handle()).unwrap();
    let mut output = String::new();
    let mut errors = String::new();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    if child.try_wait().unwrap().is_none() {
        guard.terminate();
    }
    let status = child.wait().unwrap();
    guard.stop_and_wait().unwrap();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .unwrap();
    assert!(status.success(), "{status}: {output}\n{errors}");
    assert!(output.contains("lowil-boundary-ok"));
    assert_eq!(fs::read(&victim).unwrap(), b"medium-sentinel");
    if let Some(p) = &unc_victim {
        assert_eq!(fs::read(p).unwrap(), b"medium-smb-sentinel");
    }
    eprintln!(
        "AppContainer boundary: medium reads/writes denied; private temp writable; stdin readonly; parent IL={before}; Job memory limit and child-process policy enforced; local SMB tested={}",
        unc_victim.is_some()
    );
    assert_eq!(
        low_integrity::integrity(unsafe { GetCurrentProcess() }).unwrap(),
        before
    );
    assert_eq!(
        fs::read(scratch.path().join("low-child.bin")).unwrap(),
        b"low-ok"
    );
    scratch.close().unwrap();
}

#[test]
fn security_live_child_reader_panics_and_unknown_stop_retain_all_scratch() {
    for which in [1, 2, 3] {
        let job = Job::new().unwrap();
        let root = job_dir();
        fs::write(root.join("sentinel"), b"preserve").unwrap();
        let input = job_file().unwrap();
        let output = job_file().unwrap();
        TEST_READER_PANIC.with(|v| v.set(which));
        TEST_TREE_FAILURE.with(|v| v.set(true));
        TEST_TREE_CONFIRMED.with(|v| v.set(false));
        let shell = windows_directory()
            .unwrap()
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let started = Instant::now();
        let result = run(
            &shell,
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::Out.WriteLine('ready'); [Console]::Error.WriteLine('diagnostic'); Start-Sleep -Seconds 30",
            ],
            &input,
            &output,
            &AtomicBool::new(false),
        );
        TEST_READER_PANIC.with(|v| v.set(0));
        TEST_TREE_FAILURE.with(|v| v.set(false));
        assert!(TEST_TREE_CONFIRMED.with(std::cell::Cell::get));
        assert!(started.elapsed() < Duration::from_secs(10));
        let error = result.unwrap_err();
        assert!(
            error.contains("injected tree confirmation failure") && error.contains("保留"),
            "{error}"
        );
        if which & 1 != 0 {
            assert!(error.contains("stdout 讀取執行緒異常"));
        }
        if which & 2 != 0 {
            assert!(error.contains("stderr 讀取執行緒異常"));
        }
        drop((input, output));
        let error = job.finish::<()>(Err(error)).unwrap_err();
        assert!(error.contains("保留"));
        assert_eq!(fs::read(root.join("sentinel")).unwrap(), b"preserve");
        // 注入失敗前的真實 Job 查詢已確認 active=0，故僅清除此案例的新目錄。
        // 測試只在上方實證 Job active=0 後清理；Windows 的掃描器或其他
        // 合作程序可能短暫持有控制代碼，不能把這個瞬間當成保留行為失敗。
        let cleanup_start = Instant::now();
        loop {
            match fs::remove_dir_all(&root) {
                Ok(()) => break,
                Err(e)
                    if e.raw_os_error() == Some(32)
                        && cleanup_start.elapsed() < Duration::from_secs(2) =>
                {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => panic!("已停止測試工作的清理失敗，保留 {}：{e}", root.display()),
            }
        }
    }
}

#[test]
fn security_reader_panics_never_bypass_unknown_tree_retention() {
    for which in [1, 2, 3] {
        let job = Job::new().unwrap();
        let root = job_dir();
        let scratch =
            JOB_STORAGE.with(|v| v.borrow().as_ref().unwrap().child("imb-c-join-").unwrap());
        fs::write(scratch.path().join("sentinel"), b"keep until confirmed").unwrap();
        let mut invocation = Invocation {
            scratch: Some(scratch),
            stopped: true,
        };
        let joined = std::cell::Cell::new(0);
        let error = std::thread::scope(|scope| {
            let out = scope.spawn(move || {
                assert!(which & 1 == 0, "stdout fixture");
                Ok(())
            });
            let stderr = scope.spawn(move || {
                assert!(which & 2 == 0, "stderr fixture");
                Ok(())
            });
            finish_child_io(
                &mut invocation.stopped,
                Err("original conversion error".into()),
                Err(std::io::Error::other("tree query fixture")),
                || {
                    joined.set(joined.get() + 1);
                    out.join()
                },
                || {
                    joined.set(joined.get() + 1);
                    stderr.join()
                },
            )
        })
        .unwrap_err();
        assert_eq!(joined.get(), 2);
        assert!(!invocation.stopped);
        assert!(
            error.contains("original conversion error") && error.contains("tree query fixture")
        );
        if which & 1 != 0 {
            assert!(error.contains("stdout 讀取執行緒異常"));
        }
        if which & 2 != 0 {
            assert!(error.contains("stderr 讀取執行緒異常"));
        }
        drop(invocation);
        let error = job.finish::<()>(Err(error)).unwrap_err();
        assert!(error.contains("保留") && root.exists());
        // 本案例沒有啟動 OS 子程序，兩個讀取執行緒均已 join；只清除此案例的新目錄。
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn security_shared_directory_retention_survives_last_arc_and_keeps_primary_error() {
    for fail in [false, true] {
        let job = Job::new().unwrap();
        let root = job_dir();
        let hold = JOB_STORAGE.with(|v| std::sync::Arc::clone(v.borrow().as_ref().unwrap()));
        fs::write(root.join("sentinel"), b"owned").unwrap();
        let result = job.finish_with_warnings(if fail {
            Err("primary conversion failure".into())
        } else {
            Ok(42)
        });
        if fail {
            let error = result.unwrap_err();
            assert!(
                error.contains("primary conversion failure")
                    && error.contains("仍被使用")
                    && error.contains("保留")
            );
        } else {
            let (value, warnings) = result.unwrap();
            assert_eq!(value, 42);
            assert!(
                warnings
                    .iter()
                    .any(|w| w.contains("仍被使用") && w.contains("保留"))
            );
        }
        drop(hold);
        assert_eq!(fs::read(root.join("sentinel")).unwrap(), b"owned");
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn security_job_unwind_retains_shared_directory_after_catch() {
    let mut root = PathBuf::new();
    let mut held = None;
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _job = Job::new().unwrap();
        root = job_dir();
        held = JOB_STORAGE.with(|v| v.borrow().clone());
        fs::write(root.join("sentinel"), b"owned").unwrap();
        panic!("job fixture unwind");
    }));
    assert!(panic.is_err());
    drop(held);
    assert_eq!(fs::read(root.join("sentinel")).unwrap(), b"owned");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn security_pump_panic_notifies_controller() {
    struct PanicRead;
    impl std::io::Read for PanicRead {
        #[expect(clippy::panic_in_result_fn, reason = "測試就是要注入 panic")]
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("reader fixture");
        }
    }
    struct PanicWrite;
    impl std::io::Write for PanicWrite {
        #[expect(clippy::panic_in_result_fn, reason = "測試就是要注入 panic")]
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            panic!("writer fixture");
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    for write in [false, true] {
        let failed = AtomicBool::new(false);
        let budget = engine_limits::Budget::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if write {
                let _ = engine_limits::pump(
                    &b"a"[..],
                    PanicWrite,
                    16,
                    &budget,
                    &failed,
                    &std::sync::atomic::AtomicU64::new(0),
                );
            } else {
                let _ = engine_limits::pump(
                    PanicRead,
                    Vec::new(),
                    16,
                    &budget,
                    &failed,
                    &std::sync::atomic::AtomicU64::new(0),
                );
            }
        }));
        assert!(result.is_err());
        assert!(failed.load(Ordering::Relaxed));
    }
}

#[test]
fn security_child_environment_is_explicit_and_uses_owned_temp() {
    let job = Job::new().unwrap();
    let root = job_dir();
    let shell = windows_directory()
        .unwrap()
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut command = Command::new(shell);
    command
        .env("UNRELATED_SECRET", "dummy fixture")
        .env("MAGICK_MAP_LIMIT", "unlimited");
    child_environment(&mut command, Path::new(r"D:\private-engine"), &root, &root).unwrap();
    let explicit: std::collections::BTreeMap<_, _> = command.get_envs().collect();
    assert!(!explicit.contains_key(std::ffi::OsStr::new("UNRELATED_SECRET")));
    assert!(!explicit.contains_key(std::ffi::OsStr::new("MAGICK_MAP_LIMIT")));
    use std::os::windows::process::CommandExt;
    let output = command.creation_flags(0x0800_0000).args(["-NoProfile", "-NonInteractive", "-Command",
        "$ErrorActionPreference='Stop'; if ($env:UNRELATED_SECRET -or $env:MAGICK_MAP_LIMIT) { throw 'unexpected environment' }; foreach($n in @('TEMP','TMP','TMPDIR','HOME','USERPROFILE','APPDATA','LOCALAPPDATA')) { if([Environment]::GetEnvironmentVariable($n) -ne $env:MAGICK_TEMPORARY_PATH) { throw $n } }; [Console]::Write('whitelist-ok')"])
        .stdin(Stdio::null()).output_locked().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"whitelist-ok");
    job.finish(Ok(())).unwrap();
}

#[test]
fn security_unwind_retains_scratch_when_stop_is_unconfirmed() {
    let job = Job::new().unwrap();
    let root = job_dir();
    let result = std::panic::catch_unwind(|| {
        let scratch =
            JOB_STORAGE.with(|v| v.borrow().as_ref().unwrap().child("imb-c-job-").unwrap());
        let _invocation = Invocation {
            scratch: Some(scratch),
            stopped: false,
        };
        panic!("injected before stop confirmation; no child was started");
    });
    assert!(result.is_err());
    assert!(
        job.finish::<()>(Err("fixture unwind".into()))
            .unwrap_err()
            .contains("保留")
    );
    assert!(root.exists());
    assert!(root.starts_with(controlled_temp::preferred_root().unwrap()));
    // 此測試沒有啟動子程序；僅清除此測試剛建立的已知目錄。
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn security_directory_replacement_and_junction_are_rejected() {
    let base = tempfile::tempdir_in(controlled_temp::preferred_root().unwrap()).unwrap();
    let sentinel = base.path().join("sentinel");
    fs::write(&sentinel, b"untouched").unwrap();
    let owned = controlled_temp::ControlledDir::create(base.path(), "imb-c-pin-").unwrap();
    let path = owned.path().to_owned();
    assert!(fs::rename(&path, base.path().join("replaced")).is_err());
    assert!(controlled_temp::ControlledDir::create(&base.path().join(".."), "bad-").is_err());
    let link = path.join("external-link");
    std::os::windows::fs::symlink_dir(base.path(), &link).unwrap();
    assert!(controlled_temp::ControlledDir::create(&link, "bad-").is_err());
    owned.close().unwrap();
    assert!(!path.exists());
    assert_eq!(fs::read(sentinel).unwrap(), b"untouched");
}

#[test]
fn security_allocation_diagnostics_keep_native_details() {
    for detail in [
        "std::bad_alloc",
        "memory allocation failed",
        "exit code: 0xe06d7363",
    ] {
        let error = image_stage_error("JXL 編碼", detail.into());
        assert!(
            error.contains("committed-memory") && error.contains(detail),
            "{error}"
        );
    }
}

#[test]
#[ignore = "Requires real ImageMagick runtime; forces disk-backed pixel cache"]
fn security_real_native_cache_uses_owned_preferred_directory() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let job = Job::new().unwrap();
    let root = job_dir();
    assert!(root.starts_with(controlled_temp::preferred_root().unwrap()));
    let mut source = job_file().unwrap();
    source
        .write_all(include_bytes!("../tests/fixtures/seed.png"))
        .unwrap();
    source.seek(SeekFrom::Start(0)).unwrap();
    let output = job_file().unwrap();
    TEST_NATIVE_PEAK.with(|v| v.set(0));
    run(
        &engine,
        &[
            "-limit",
            "memory",
            "1KiB",
            "-limit",
            "map",
            "0MiB",
            "-limit",
            "disk",
            "64MiB",
            "png:-",
            "-resize",
            "1000x1000!",
            "miff:-",
        ],
        &source,
        &output,
        &AtomicBool::new(false),
    )
    .unwrap();
    let peak = TEST_NATIVE_PEAK.with(std::cell::Cell::get);
    eprintln!(
        "NATIVE actual_files_peak={peak} owned_root={}",
        root.display()
    );
    assert!(
        peak >= 1000 * 1000 * 16,
        "ImageMagick 沒有在受控目錄產生預期的原生快取：{peak}"
    );
    drop((source, output));
    job.finish(Ok(())).unwrap();
    assert!(!root.exists());
}

#[test]
#[ignore = "Real runtime; verifies pixel-cache disk limit, not a whole-job disk quota"]
fn security_pixel_cache_disk_limit_rejects_and_cleans() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let job = Job::new().unwrap();
    let root = job_dir();
    let mut source = job_file().unwrap();
    source
        .write_all(include_bytes!("../tests/fixtures/seed.png"))
        .unwrap();
    source.seek(SeekFrom::Start(0)).unwrap();
    let output = job_file().unwrap();
    let error = run(
        &engine,
        &[
            "-limit",
            "memory",
            "1KiB",
            "-limit",
            "map",
            "0MiB",
            "-limit",
            "disk",
            "1MiB",
            "png:-",
            "-resize",
            "1000x1000!",
            "miff:-",
        ],
        &source,
        &output,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(error.contains("cache resources exhausted"), "{error}");
    source.seek(SeekFrom::Start(0)).unwrap();
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, include_bytes!("../tests/fixtures/seed.png"));
    drop((source, output));
    job.finish(Ok(())).unwrap();
    assert!(!root.exists());
}

#[test]
#[ignore = "Real AVIF runtime; 16-bit input encodes as 12-bit AVIF, not native 16-bit AV1"]
fn security_avif_8bit_and_16bit_source_to_12bit_icc_roundtrip() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let dir = tempfile::tempdir_in(controlled_temp::preferred_root().unwrap()).unwrap();
    for (name, bytes, depth) in [
        (
            "icc8.png",
            include_bytes!("../tests/fixtures/acceptance-v13/icc8.png").as_slice(),
            8,
        ),
        (
            "icc16.png",
            include_bytes!("../tests/fixtures/v13-icc16.png").as_slice(),
            16,
        ),
    ] {
        let input = dir.path().join(name);
        fs::write(&input, bytes).unwrap();
        let before = sha256(&mut File::open(&input).unwrap()).unwrap();
        let (encoded, encode) = convert_with_options(
            &engine,
            &input,
            dir.path(),
            Format::Avif,
            &Options {
                avif_quality: 100,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(encode.input_depth, depth);
        let encoded_depth = if depth == 16 { 12 } else { 8 };
        assert_eq!(encode.output_depth, encoded_depth);
        assert!(
            encode.icc && encode.color_verified && encode.warnings.is_empty(),
            "{encode:?}"
        );
        let (_, decode) = convert_with_options(
            &engine,
            &encoded,
            dir.path(),
            Format::Png,
            &Options::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(decode.input_depth, encoded_depth);
        assert_eq!(decode.output_depth, depth);
        assert!(
            decode.exact && decode.icc && decode.color_verified && decode.warnings.is_empty(),
            "{decode:?}"
        );
        assert_eq!(sha256(&mut File::open(&input).unwrap()).unwrap(), before);
        eprintln!(
            "AVIF_REPRESENTATION depth={depth} source_sha256={before} encode={encode:?} decode={decode:?}"
        );
    }
}

#[test]
#[ignore = "Requires isolated ImageMagick core; hostile config remains in test directory"]
fn security_core_ignores_stealth_policy_and_delegate_search_paths() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let foreign = tempfile::tempdir_in(controlled_temp::preferred_root().unwrap()).unwrap();
    fs::write(foreign.path().join("policy.xml"), b"<policymap><policy domain='coder' rights='read|write' pattern='*' stealth='true'/></policymap>").unwrap();
    fs::write(foreign.path().join("delegates.xml"), b"<delegatemap><delegate decode='png' encode='rgb' command='cmd /c exit 99'/></delegatemap>").unwrap();
    let mut command = super::tests::inspect(&engine);
    command
        .current_dir(foreign.path())
        .env("MAGICK_CONFIGURE_PATH", foreign.path())
        .env("MAGICK_HOME", foreign.path())
        .env("HOME", foreign.path())
        .env("MAGICK_CODER_MODULE_PATH", foreign.path())
        .env("MAGICK_FILTER_MODULE_PATH", foreign.path());
    let listing = command.args(["-list", "policy"]).output_locked().unwrap();
    assert!(listing.status.success());
    let listing = String::from_utf8_lossy(&listing.stdout);
    validate_policy_listing(&listing, &engine.parent().unwrap().join("policy.xml")).unwrap();
    let mut command = super::tests::inspect(&engine);
    let output = command
        .env("MAGICK_CONFIGURE_PATH", foreign.path())
        .args(["png:-", "rgb:-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_locked()
        .unwrap();
    let mut child = output;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(include_bytes!("../tests/fixtures/seed.png"))
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let detail = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && output.stdout.is_empty() && detail.contains("security policy"),
        "{detail}"
    );
}

#[test]
#[ignore = "Explicit staged large-image profile only; IMBC_TEST_SIDE and IMBC_TEST_FORMAT required"]
#[expect(clippy::similar_names, reason = "成對的量測值，名稱刻意對齊")]
fn security_large_image_profile() {
    let side: u64 = std::env::var("IMBC_TEST_SIDE").unwrap().parse().unwrap();
    assert!(side <= 20000);
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let root = tempfile::tempdir_in(controlled_temp::preferred_root().unwrap()).unwrap();
    let input = root.path().join("large.png");
    if let Some(path) = std::env::var_os("IMBC_TEST_LARGE_SOURCE") {
        let path = PathBuf::from(path);
        assert!(path.is_absolute() && path.is_file());
        fs::copy(path, &input).unwrap();
    } else {
        let job = Job::new().unwrap();
        JOB_IMAGE.with(|v| v.set((side * side, 8, 4)));
        let mut seed = job_file().unwrap();
        seed.write_all(include_bytes!("../tests/fixtures/acceptance-v13/icc8.png"))
            .unwrap();
        seed.seek(SeekFrom::Start(0)).unwrap();
        let out = File::create(&input).unwrap();
        let geometry = format!("{side}x{side}!");
        let mut args = vec!["png:-", "-resize", &geometry, "-depth", "8"];
        if std::env::var_os("IMBC_TEST_ALPHA").is_some() {
            args.extend([
                "-alpha",
                "on",
                "-channel",
                "A",
                "-evaluate",
                "Set",
                "50%",
                "+channel",
            ]);
        }
        args.push("png:-");
        let result = run(&engine, &args, &seed, &out, &AtomicBool::new(false));
        drop((seed, out));
        job.finish(result).unwrap();
    }
    let format = match std::env::var("IMBC_TEST_FORMAT").unwrap().as_str() {
        "avif" => Format::Avif,
        "jxl" => Format::Jxl,
        "webp" => Format::Webp,
        _ => panic!("unsupported test format"),
    };
    let mut source = File::open(&input).unwrap();
    let source_hash = sha256(&mut source).unwrap();
    source.seek(SeekFrom::Start(0)).unwrap();
    let mut header = [0u8; 24];
    source.read_exact(&mut header).unwrap();
    assert_eq!(&header[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        u64::from(u32::from_be_bytes(header[16..20].try_into().unwrap())),
        side
    );
    assert_eq!(
        u64::from(u32::from_be_bytes(header[20..24].try_into().unwrap())),
        side
    );
    eprintln!("LARGE_SOURCE side={side} sha256={source_hash}");
    let started = Instant::now();
    TEST_NATIVE_PEAK.with(|v| v.set(0));
    // H1：量測實際同時佔用的尖峰（不是累計寫入）。暫存根目錄同時包含工作暫存與本測試的輸出目錄；
    // 以即時大小（開啟查詢，不跟隨連結）每 50 ms 取樣，另記錄磁碟區剩餘空間的最低點。
    let temp_root = controlled_temp::preferred_root().unwrap();
    let baseline_tree = controlled_temp::tree_size(&temp_root).unwrap_or(0);
    let baseline_free = controlled_temp::free_bytes(&temp_root).unwrap();
    let sampling = AtomicBool::new(true);
    let (peak_tree, min_free) = (
        std::sync::atomic::AtomicU64::new(baseline_tree),
        std::sync::atomic::AtomicU64::new(baseline_free),
    );
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while sampling.load(Ordering::Relaxed) {
                if let Ok(size) = controlled_temp::tree_size(&temp_root) {
                    peak_tree.fetch_max(size, Ordering::Relaxed);
                }
                if let Ok(free) = controlled_temp::free_bytes(&temp_root) {
                    min_free.fetch_min(free, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let result = convert_with_options(
            &engine,
            &input,
            root.path(),
            format,
            &Options {
                webp_lossless: true,
                avif_quality: 65,
                ..Default::default()
            },
            &AtomicBool::new(false),
        );
        sampling.store(false, Ordering::Relaxed);
        result
    });
    let (temporary, destination) =
        controlled_temp::disk_need(side * side, fs::metadata(&input).unwrap().len());
    eprintln!(
        "LARGE_PEAK tree_bytes={} volume_bytes={} reserved_bytes={}",
        peak_tree
            .load(Ordering::Relaxed)
            .saturating_sub(baseline_tree),
        baseline_free.saturating_sub(min_free.load(Ordering::Relaxed)),
        temporary + 2 * destination
    );
    eprintln!(
        "LARGE side={side} format={format:?} elapsed={:?} result={result:?}",
        started.elapsed()
    );
    let (output, verification) = result.unwrap();
    assert!(output.is_file());
    assert_eq!(verification.input_depth, 8);
    if !matches!(format, Format::Avif) {
        assert!(verification.exact, "{verification:?}");
    }
    assert!(verification.icc && verification.color_verified);
    eprintln!(
        "LARGE_NATIVE observed_peak_bytes={}",
        TEST_NATIVE_PEAK.with(std::cell::Cell::get)
    );
    let (used, cap) = TEST_LAST_BUDGET.with(std::cell::Cell::get);
    eprintln!("LARGE_BUDGET cumulative_bytes={used} cap_bytes={cap}");
    assert!(used <= cap);
    assert_eq!(
        sha256(&mut File::open(&input).unwrap()).unwrap(),
        source_hash
    );
    eprintln!(
        "LARGE_OUTPUT sha256={}",
        sha256(&mut File::open(output).unwrap()).unwrap()
    );
}

#[test]
fn security_source_copy_checks_shared_allowance_before_writing() {
    let job = Job::new().unwrap();
    JOB_BUDGET.with(|b| {
        *b.borrow_mut() = Some(std::sync::Arc::new(engine_limits::Budget::with_limit(8)));
    });
    let mut source = job_file().unwrap();
    source.write_all(b"unchanged original").unwrap();
    source.seek(SeekFrom::Start(0)).unwrap();
    let mut output = job_file().unwrap();
    let error = copy_bytes(&mut source, &mut output, 18, &AtomicBool::new(false)).unwrap_err();
    assert!(error.contains("上限"));
    assert_eq!(output.metadata().unwrap().len(), 0);
    source.seek(SeekFrom::Start(0)).unwrap();
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"unchanged original");
    drop((source, output));
    job.finish(Ok(())).unwrap();
}

#[test]
#[ignore = "Requires v1.3 runtime; set IMBC_TEST_ENGINE"]
fn security_real_engine_output_limit_prevents_publication() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("source.png");
    let job = Job::new().unwrap();
    let mut seed = job_file().unwrap();
    seed.write_all(include_bytes!("../tests/fixtures/seed.png"))
        .unwrap();
    seed.seek(SeekFrom::Start(0)).unwrap();
    let generated = File::create(&input).unwrap();
    run(
        &engine,
        &["png:-", "-resize", "100x100!", "png:-"],
        &seed,
        &generated,
        &AtomicBool::new(false),
    )
    .unwrap();
    drop((seed, generated));
    job.finish(Ok(())).unwrap();
    let output = root.path().join("output");
    fs::create_dir(&output).unwrap();
    let before = fs::read(&input).unwrap();
    // policy 清單及 identify 可通過；100x100 的浮點 MIFF 中繼超過此額度。
    engine_limits::TEST_OUTPUT_LIMIT.with(|n| n.set(4096));
    let result = convert(
        &engine,
        &input,
        &output,
        Format::Png,
        &AtomicBool::new(false),
    );
    engine_limits::TEST_OUTPUT_LIMIT.with(|n| n.set(engine_limits::OUTPUT_LIMIT));
    assert!(result.unwrap_err().contains("上限"));
    assert_eq!(fs::read_dir(output).unwrap().count(), 0);
    assert_eq!(fs::read(input).unwrap(), before);
}

#[cfg(windows)]
#[test]
fn security_stderr_flood_stops_child_and_cleans_owned_scratch() {
    let job = Job::new().unwrap();
    let root = job_dir();
    let input = fixture_input("errflood\n");
    let output = job_file().unwrap();
    let start = Instant::now();
    let result = run(
        &fixture_exe(),
        &ENGINE_FIXTURE,
        &input,
        &output,
        &AtomicBool::new(false),
    );
    assert!(result.unwrap_err().contains("上限"));
    assert!(start.elapsed() < Duration::from_secs(10));
    drop((input, output));
    job.finish(Ok(())).unwrap();
    assert!(!root.exists());
}

#[cfg(windows)]
#[test]
fn security_cancellation_with_stderr_keeps_exact_cancel_result() {
    let job = Job::new().unwrap();
    let input = fixture_input("err diagnostic\nout READY-MARK\nsleep 30000\n");
    // 具名輸出供觀察執行緒以路徑讀取，不共用寫入端的檔案位置。
    let output = tempfile::NamedTempFile::new_in(job_dir()).unwrap();
    let cancel = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            let start = Instant::now();
            while !fs::read(output.path())
                .unwrap()
                .windows(10)
                .any(|w| w == b"READY-MARK")
                && start.elapsed() < Duration::from_secs(8)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true, Ordering::Relaxed);
        });
        run(
            &fixture_exe(),
            &ENGINE_FIXTURE,
            &input,
            output.as_file(),
            &cancel,
        )
    });
    // stderr 有診斷文字時，取消結果仍必須是精確的「已取消」。
    assert_eq!(result.unwrap_err(), "已取消");
    assert!(String::from_utf8_lossy(&fs::read(output.path()).unwrap()).contains("READY-MARK"));
    drop((input, output));
    job.finish(Ok(())).unwrap();
}

#[test]
#[ignore = "Requires v1.3 runtime; set IMBC_TEST_ENGINE"]
fn security_real_engine_denies_external_lists_network_coders_and_filters() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let job = Job::new().unwrap();
    let mut source = job_file().unwrap();
    source
        .write_all(include_bytes!("../tests/fixtures/seed.png"))
        .unwrap();
    let sentinel = job_dir().join("external-list.txt");
    fs::write(
        &sentinel,
        b"private sentinel; never interpret as an image list",
    )
    .unwrap();
    let list = format!("@{}", sentinel.display());
    for (args, absent_module) in [
        (vec!["svg:-", "png:-"], None),
        (vec!["mvg:-", "png:-"], Some("mvg")),
        (vec!["pdf:-", "png:-"], None),
        (vec!["https:-", "png:-"], Some("url")),
        (vec!["png:-", "rgb:-"], None),
        (vec!["png:-", "-process", "analyze", "png:-"], None),
        (vec![list.as_str(), "png:-"], None),
    ] {
        source.seek(SeekFrom::Start(0)).unwrap();
        let output = job_file().unwrap();
        let error = run(&engine, &args, &source, &output, &AtomicBool::new(false)).unwrap_err();
        if let Some(module) = absent_module {
            // 隨包沒有這些模組，拒絕原因與 policy 擋下不同，不混稱為 policy 證據。
            assert!(
                !engine
                    .parent()
                    .unwrap()
                    .join(format!("modules/coders/IM_MOD_RL_{module}_.dll"))
                    .exists()
            );
            assert!(error.contains("no decode delegate"), "{args:?}: {error}");
        } else {
            assert!(
                error.contains("security policy") || error.contains("not authorized"),
                "{args:?}: {error}"
            );
        }
        assert_eq!(output.metadata().unwrap().len(), 0, "{args:?}");
    }
    assert_eq!(
        fs::read(sentinel).unwrap(),
        b"private sentinel; never interpret as an image list"
    );
    drop(source);
    job.finish(Ok(())).unwrap();
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn TerminateProcess(process: *mut std::ffi::c_void, code: u32) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

// 2026-11-13 P1-C 子程序：建立殘留後以 TerminateProcess 硬性結束自己（不執行任何解構器）。
#[test]
#[ignore = "Subprocess fixture only; run security_crashed_instance_residue_is_recovered"]
fn crash_instance_fixture() {
    use std::os::windows::{fs::OpenOptionsExt, process::CommandExt};
    let Some(state) = std::env::var_os("IMBC_CRASH_FIXTURE") else {
        return;
    };
    let state = PathBuf::from(state);
    let shell_dir = windows_directory()
        .unwrap()
        .join("System32/WindowsPowerShell/v1.0");
    let ledger = std::sync::Arc::new(
        instance_ledger::Ledger::open_in(&state.join("runtime"), std::slice::from_ref(&shell_dir))
            .unwrap(),
    );
    let work = state.join("imb-c-work-crashed");
    fs::create_dir_all(work.join("imb-c-job-x").join("imb-c-cache-y")).unwrap();
    fs::write(
        work.join("imb-c-job-x/imb-c-cache-y/magick-cache"),
        [7u8; 4096],
    )
    .unwrap();
    let handle = File::options()
        .access_mode(0x80)
        .custom_flags(0x0220_0000)
        .open(&work)
        .unwrap();
    std::mem::forget(
        ledger
            .record(instance_ledger::Kind::Dir, &handle, &work)
            .unwrap(),
    );
    drop(handle);
    let external = state.join("imb-c-iat-crashed");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("report.json"), b"partial external report").unwrap();
    let handle = File::options()
        .access_mode(0x80)
        .custom_flags(0x0220_0000)
        .open(&external)
        .unwrap();
    std::mem::forget(
        ledger
            .record(instance_ledger::Kind::Dir, &handle, &external)
            .unwrap(),
    );
    drop(handle);
    let partial = state.join(".tmpPARTIAL");
    let file = File::create(&partial).unwrap();
    std::mem::forget(
        ledger
            .record(instance_ledger::Kind::File, &file, &partial)
            .unwrap(),
    );
    drop(file);
    std::mem::forget(
        ledger
            .try_reserve(instance_ledger::Resource::Memory, 1 << 20, u64::MAX)
            .unwrap()
            .unwrap(),
    );
    // 建立→納管空窗：已暫停建立、尚未納入 Job 時父程序消失。
    let child = std::process::Command::new(shell_dir.join("powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 60",
        ])
        .creation_flags(0x0800_0004) // CREATE_NO_WINDOW | CREATE_SUSPENDED
        .spawn_locked()
        .unwrap();
    fs::write(state.join("orphan.pid"), child.id().to_string()).unwrap();
    std::mem::forget(child);
    unsafe { TerminateProcess(GetCurrentProcess(), 9) };
}

#[test]
fn security_crashed_instance_residue_is_recovered() {
    let state = tempfile::tempdir_in(controlled_temp::preferred_root().unwrap()).unwrap();
    // 不屬於已崩潰執行個體的程序：不得被終止。
    let mut bystander = std::process::Command::new(
        windows_directory()
            .unwrap()
            .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    )
    .args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Start-Sleep -Seconds 60",
    ])
    .stdout(std::process::Stdio::null())
    .spawn_locked()
    .unwrap();
    let user_file = state.path().join("user-photo.png");
    fs::write(&user_file, b"original").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["crash_instance_fixture", "--ignored", "--test-threads=1"])
        .env("IMBC_CRASH_FIXTURE", state.path())
        .stdout(std::process::Stdio::null())
        .status_locked()
        .unwrap();
    assert_eq!(status.code(), Some(9));
    let orphan: u32 = fs::read_to_string(state.path().join("orphan.pid"))
        .unwrap()
        .parse()
        .unwrap();
    let orphan_handle = unsafe { OpenProcess(0x0010_0000, 0, orphan) }; // SYNCHRONIZE
    assert!(!orphan_handle.is_null());
    assert_eq!(
        unsafe { WaitForSingleObject(orphan_handle, 0) },
        258,
        "孤兒應仍存活（暫停）"
    );
    assert!(state.path().join("imb-c-work-crashed").is_dir());

    let survivor = std::sync::Arc::new(
        instance_ledger::Ledger::open_in(&state.path().join("runtime"), &[]).unwrap(),
    );
    // 崩潰者的記憶體預留在存取時即被移除。
    assert!(
        survivor
            .try_reserve(instance_ledger::Resource::Memory, 1, 1)
            .unwrap()
            .is_ok()
    );
    let report = survivor.recover().unwrap();
    assert_eq!(report.journals, 1, "{report:?}");
    assert_eq!(report.orphans, 1, "{report:?}");
    assert_eq!(report.removed, 3, "{report:?}");
    assert!(report.kept.is_empty(), "{report:?}");
    assert_eq!(unsafe { WaitForSingleObject(orphan_handle, 5000) }, 0);
    unsafe { CloseHandle(orphan_handle) };
    assert!(!state.path().join("imb-c-work-crashed").exists());
    assert!(!state.path().join(".tmpPARTIAL").exists());
    assert!(!state.path().join("imb-c-iat-crashed").exists());
    assert_eq!(fs::read(&user_file).unwrap(), b"original");
    assert!(
        bystander.try_wait().unwrap().is_none(),
        "無關程序不得被終止"
    );
    bystander.kill().unwrap();
    bystander.wait().unwrap();
}

// 2026-11-13 P1-B 多程序回歸：子程序各自是獨立執行個體，競爭同一份預留表。
#[test]
#[ignore = "Subprocess fixture only; run security_ledger_reservations_hold_across_processes"]
fn ledger_contender_fixture() {
    let Some(state) = std::env::var_os("IMBC_LEDGER_FIXTURE") else {
        return;
    };
    let state = PathBuf::from(state);
    let name = std::env::var("IMBC_LEDGER_NAME").unwrap();
    let ledger =
        std::sync::Arc::new(instance_ledger::Ledger::open_in(&state.join("runtime"), &[]).unwrap());
    let granted = ledger
        .try_reserve(instance_ledger::Resource::Memory, 30, 100)
        .unwrap()
        .ok();
    fs::write(
        state.join(format!("{name}.result")),
        if granted.is_some() {
            "granted"
        } else {
            "denied"
        },
    )
    .unwrap();
    let started = Instant::now();
    while !state.join("release").exists() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(granted);
}

#[test]
fn security_ledger_reservations_hold_across_processes() {
    let state = tempfile::tempdir().unwrap();
    let mut children: Vec<_> = (0..6)
        .map(|i| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["ledger_contender_fixture", "--ignored", "--test-threads=1"])
                .env("IMBC_LEDGER_FIXTURE", state.path())
                .env("IMBC_LEDGER_NAME", format!("c{i}"))
                .stdout(std::process::Stdio::null())
                .spawn_locked()
                .unwrap()
        })
        .collect();
    let started = Instant::now();
    let results: Vec<String> = (0..6)
        .map(|i| {
            loop {
                if let Ok(text) = fs::read_to_string(state.path().join(format!("c{i}.result")))
                    && !text.is_empty()
                {
                    break text;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "child {i} did not report"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        })
        .collect();
    // 容量 100、每份 30：同時存活的程序最多核准 3 份，不得重複計算同一份容量。
    let granted: Vec<usize> = (0..6).filter(|i| results[*i] == "granted").collect();
    assert_eq!(granted.len(), 3, "{results:?}");
    let observer = std::sync::Arc::new(
        instance_ledger::Ledger::open_in(&state.path().join("runtime"), &[]).unwrap(),
    );
    assert_eq!(
        observer
            .try_reserve(instance_ledger::Resource::Memory, 30, 100)
            .unwrap()
            .err(),
        Some(90)
    );
    // 一個持有預留的程序被強制終止（不執行解構器）：其預留由 OS 釋放存活鎖後被回收。
    children[granted[0]].kill().unwrap();
    children[granted[0]].wait().unwrap();
    let reclaimed = observer
        .try_reserve(instance_ledger::Resource::Memory, 30, 100)
        .unwrap()
        .expect("killed holder's reservation must be reclaimed");
    drop(reclaimed);
    fs::write(state.path().join("release"), b"go").unwrap();
    for (i, child) in children.iter_mut().enumerate() {
        if i != granted[0] {
            assert!(child.wait().unwrap().success());
        }
    }
    // 全部正常釋放後，完整容量可再次預留。
    assert!(
        observer
            .try_reserve(instance_ledger::Resource::Memory, 100, 100)
            .unwrap()
            .is_ok()
    );
}

// 手動維護：回收已結束測試程序在測試專用狀態目錄留下的紀錄與保留暫存（不碰使用者正式狀態）。
#[test]
#[ignore = "Manual maintenance of the test-only runtime ledger"]
fn security_recover_finished_test_instances() {
    let ledger = instance_ledger::global().unwrap();
    let report = ledger.recover().unwrap();
    println!("RECOVERY {report:?}");
    assert!(report.kept.is_empty(), "{report:?}");
}

// AppContainer 把可寫位置收斂到本次暫存樹；樹內仍須由核心 Job I/O 監控停止超量寫入。
// 這是寫入後的累計防線，不是磁碟硬配額，也沒有嚴格的最大超出量保證。
#[test]
fn security_native_writes_inside_low_dir_hit_job_write_ceiling() {
    let job = Job::new().unwrap();
    let root = job_dir();
    let input = fixture_input("fill 256\n");
    let output = job_file().unwrap();
    engine_limits::TEST_NATIVE_WRITE_LIMIT.with(|v| v.set(4 * 1024 * 1024));
    let started = Instant::now();
    let result = run(
        &fixture_exe(),
        &ENGINE_FIXTURE,
        &input,
        &output,
        &AtomicBool::new(false),
    );
    engine_limits::TEST_NATIVE_WRITE_LIMIT.with(|v| v.set(engine_limits::NATIVE_WRITE_LIMIT));
    let error = result.unwrap_err();
    assert!(error.contains("累計寫入"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(5));
    // 輸出只含測試框架標頭，不含任何寫入資料。
    assert!(output.metadata().unwrap().len() < 4096);
    drop((input, output));
    assert!(job.finish::<()>(Err(error)).is_err());
    assert!(!root.exists());
}

// 2026-11-18：用量輪詢原本只涵蓋 native cache 子目錄，引擎可寫的 HOME／profile
// 父目錄不在輪詢內。現在以整棵暫存樹計算；累計寫入上限放寬，確認是用量上限生效。
#[test]
fn security_home_writes_hit_scratch_tree_limit() {
    let job = Job::new().unwrap();
    let root = job_dir();
    let input = fixture_input("fillhome 256\n");
    let output = job_file().unwrap();
    engine_limits::TEST_SCRATCH_LIMIT.with(|v| v.set(8 * 1024 * 1024));
    let started = Instant::now();
    let result = run(
        &fixture_exe(),
        &ENGINE_FIXTURE,
        &input,
        &output,
        &AtomicBool::new(false),
    );
    engine_limits::TEST_SCRATCH_LIMIT.with(|v| v.set(engine_limits::SCRATCH_LIMIT));
    let error = result.unwrap_err();
    assert!(error.contains("暫存觀察用量"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?} {error}",
        started.elapsed()
    );
    drop((input, output));
    assert!(job.finish::<()>(Err(error)).is_err());
    assert!(!root.exists(), "停止後暫存樹必須清除");
}

// 2026-11-13：libjxl 0.13.0／Brotli 1.2.1 安全更新後的 JPEG ↔ JXL 跨版本無損還原。
// s444-q95.jpg 是 4:4:4 JPEG；cjxl 0.13 預設 LF smoothing 產生的 JXL 交給 djxl 0.12
// 會以退出碼 0 還原出不同位元組（work/claude-round2-20261113/compat 實測 9/23）。
#[test]
#[ignore = "Requires v1.3 runtime with JXL tools; set IMBC_TEST_ENGINE"]
fn security_jxl_013_keeps_cross_version_jpeg_reconstruction() {
    let engine = PathBuf::from(std::env::var_os("IMBC_TEST_ENGINE").unwrap());
    let tools = engine.parent().unwrap().parent().unwrap().join("JXL");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/jxl-compat");
    let jpeg = fixtures.join("s444-q95.jpg");
    let original = fs::read(&jpeg).unwrap();
    let off = AtomicBool::new(false);
    // 舊版 cjxl 0.12.0 產生的 JXL：新版 djxl 必須逐位元組還原。
    let out = tempfile::tempdir().unwrap();
    let old = out.path().join("legacy.jxl");
    fs::copy(fixtures.join("s444-q95.cjxl-0.12.0.jxl"), &old).unwrap();
    let (restored, _, verified) =
        jpeg_reconstruction(&tools, &old, out.path(), false, Some(&jpeg), &off).unwrap();
    assert!(verified);
    assert_eq!(fs::read(restored).unwrap(), original);
    // 新封裝必須關閉 LF smoothing：與 0.13.0 加 --jpeg_reconstruction_lfs=0 的位元流相同，
    // 這個位元流已實測可由 djxl 0.12.0 逐位元組還原。
    let out = tempfile::tempdir().unwrap();
    let (packed, hash, verified) =
        jpeg_reconstruction(&tools, &jpeg, out.path(), true, None, &off).unwrap();
    assert!(verified);
    assert_eq!(hash, sha256(&mut File::open(&jpeg).unwrap()).unwrap());
    assert_eq!(
        fs::read(&packed).unwrap(),
        fs::read(fixtures.join("s444-q95.cjxl-0.13.0-lfs0.jxl")).unwrap()
    );
    let back = tempfile::tempdir().unwrap();
    let (restored, _, verified) =
        jpeg_reconstruction(&tools, &packed, back.path(), false, Some(&jpeg), &off).unwrap();
    assert!(verified);
    assert_eq!(fs::read(restored).unwrap(), original);
}

// 實體驗證（唯讀）：在無 ACL 的卸除式 FAT／exFAT 磁碟區或 SMB 共用上指定一個既有檔案，
// 經正式 run() 路徑（AppContainer）只嘗試唯讀開啟與列舉，必須全部被拒絕。
// 同一路徑由測試程序（Medium IL）可開啟，證明拒絕來自隔離而非檔案不存在。不寫入該磁碟區。
#[test]
#[ignore = "Read-only probe of a real non-ACL volume; set IMBC_TEST_NOACL_FILE (and optionally IMBC_TEST_UNC_ROOT)"]
fn security_appcontainer_denies_real_non_acl_volume_and_smb() {
    let mut targets = Vec::new();
    if let Some(file) = std::env::var_os("IMBC_TEST_NOACL_FILE") {
        targets.push(PathBuf::from(file));
    }
    let unc_dir = std::env::var_os("IMBC_TEST_UNC_ROOT").map(|p| tempfile::tempdir_in(p).unwrap());
    if let Some(dir) = &unc_dir {
        let file = dir.path().join("smb-readable.txt");
        fs::write(&file, b"smb").unwrap();
        targets.push(file);
    }
    assert!(!targets.is_empty(), "未提供實體測試路徑，不能算通過");
    for target in &targets {
        File::open(target).expect("Medium IL 基準必須可開啟，否則無法證明拒絕來自隔離");
        let parent = target.parent().unwrap();
        let job = Job::new().unwrap();
        let input = fixture_input(&format!(
            "open {}
list {}
",
            target.display(),
            parent.display()
        ));
        let output = tempfile::NamedTempFile::new_in(job_dir()).unwrap();
        run(
            &fixture_exe(),
            &ENGINE_FIXTURE,
            &input,
            output.as_file(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let text = fs::read_to_string(output.path()).unwrap();
        assert!(
            text.contains("OPEN_DENIED=true") && text.contains("LIST_DENIED=true"),
            "{text}"
        );
        drop((input, output));
        job.finish(Ok(())).unwrap();
        // 不在報告中輸出私人路徑。
        eprintln!(
            "NOACL/SMB probe denied (read-only): remote={}",
            target.to_string_lossy().starts_with(r"\\")
        );
    }
}
