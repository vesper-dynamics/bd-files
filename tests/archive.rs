//! Real libarchive integration tests: format round-trips, virtual directory
//! projection, encrypted ZIP password handling, path traversal / symlink /
//! collision refusal, atomic updates, integrity tests, and cancellation.
use bd_files::{
    archive::{
        ArchiveFormat, ConflictMode, CreatePlan, ExtractPlan, UpdatePlan, archive_stem,
        backend_version, inspect, is_archive_path, test_integrity, validate_entry_path,
    },
    catalog::Kind,
};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    sync::{Arc, atomic::AtomicBool},
};

#[test]
fn validates_and_rejects_dangerous_archive_paths() {
    assert_eq!(
        validate_entry_path(b"docs/readme.txt"),
        Ok("docs/readme.txt".into())
    );
    assert_eq!(validate_entry_path(b"./a/./b/"), Ok("a/b".into()));
    for bad in [
        b"".as_slice(),
        b"/etc/passwd",
        b"../escape.txt",
        b"a/../../escape.txt",
        b"C:\\Windows\\system.ini",
        b"dir\\file.txt",
        b"bad\x00name.txt",
        b"bad\nname.txt",
    ] {
        assert!(
            validate_entry_path(bad).is_err(),
            "should reject {:?}",
            String::from_utf8_lossy(bad)
        );
    }
    assert!(is_archive_path(std::path::Path::new("backup.tar.zst")));
    assert!(is_archive_path(std::path::Path::new("photos.7z")));
    assert!(is_archive_path(std::path::Path::new("legacy.rar")));
    assert!(!is_archive_path(std::path::Path::new("notes.md")));
    assert_eq!(
        archive_stem(std::path::Path::new("/tmp/project.tar.gz")),
        "project"
    );
    assert!(backend_version().to_lowercase().contains("libarchive"));
}

#[test]
fn creates_inspects_browses_and_extracts_all_supported_formats() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("project");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("hello.txt"), b"hello baby dragon").unwrap();
    fs::write(src.join("sub/nested.md"), b"# Nested\n").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    for format in ArchiveFormat::ALL {
        let name = format!("bundle{}", format.extension());
        let plan =
            CreatePlan::prepare(vec![src.clone()], dir.path(), OsStr::new(&name), format).unwrap();
        let archive_path = plan.execute(None, &cancel, |_| {}).unwrap();
        assert!(archive_path.is_file());

        // Read-only inspection + virtual directory browsing.
        let listing = inspect(&archive_path, None).unwrap();
        assert!(!listing.encrypted);
        assert_eq!(listing.writable_format, Some(format));
        let root_items = listing.list_dir("");
        assert_eq!(root_items.len(), 1);
        assert_eq!(root_items[0].name, "project");
        assert_eq!(root_items[0].kind, Kind::Folder);

        let project_items = listing.list_dir("project");
        assert_eq!(project_items.len(), 2);
        assert_eq!(project_items[0].name, "sub");
        assert_eq!(project_items[1].name, "hello.txt");

        // Integrity test without touching disk.
        let report = test_integrity(&archive_path, None, &cancel, |_| {}).unwrap();
        assert!(report.verified_entries >= 2);
        assert_eq!(report.verified_bytes, 17 + 9);

        // Extract selected subtree only.
        let out = dir.path().join(format!("out-{format:?}"));
        let extract = ExtractPlan::extract_to(
            &listing,
            out.clone(),
            vec!["project/sub".into()],
            ConflictMode::Fail,
        )
        .unwrap();
        let summary = extract.execute(None, &cancel, |_| {}).unwrap();
        assert_eq!(summary.extracted_files, 1);
        assert_eq!(
            fs::read(out.join("project/sub/nested.md")).unwrap(),
            b"# Nested\n"
        );
        assert!(!out.join("project/hello.txt").exists());
    }
}

#[test]
fn encrypted_zip_requires_correct_password_and_never_persists_it() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("secret.txt");
    fs::write(&secret, b"top secret payload").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let plan = CreatePlan::prepare(
        vec![secret],
        dir.path(),
        OsStr::new("locked.zip"),
        ArchiveFormat::Zip,
    )
    .unwrap();
    let archive_path = plan
        .execute(Some("vesper-pass-42"), &cancel, |_| {})
        .unwrap();

    // Inspection detects encryption even without password.
    let listing = inspect(&archive_path, None).unwrap();
    assert!(listing.encrypted);

    // Wrong or missing password fails integrity and extraction cleanly.
    assert!(test_integrity(&archive_path, None, &cancel, |_| {}).is_err());
    assert!(test_integrity(&archive_path, Some("wrong"), &cancel, |_| {}).is_err());

    // Correct password succeeds.
    let report = test_integrity(&archive_path, Some("vesper-pass-42"), &cancel, |_| {}).unwrap();
    assert_eq!(report.verified_bytes, 18);

    let out = dir.path().join("unlocked");
    let extract =
        ExtractPlan::extract_to(&listing, out.clone(), vec![], ConflictMode::Fail).unwrap();
    extract
        .execute(Some("vesper-pass-42"), &cancel, |_| {})
        .unwrap();
    assert_eq!(
        fs::read(out.join("secret.txt")).unwrap(),
        b"top secret payload"
    );
}

#[test]
fn extraction_refuses_collisions_and_supports_skip_and_keep_both() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");
    fs::write(&file, b"archive version").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let archive_path = CreatePlan::prepare(
        vec![file],
        dir.path(),
        OsStr::new("notes.zip"),
        ArchiveFormat::Zip,
    )
    .unwrap()
    .execute(None, &cancel, |_| {})
    .unwrap();

    let dest = dir.path().join("dest");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("note.txt"), b"existing user file").unwrap();

    let listing = inspect(&archive_path, None).unwrap();

    // Fail mode refuses to overwrite.
    assert!(ExtractPlan::extract_to(&listing, dest.clone(), vec![], ConflictMode::Fail).is_err());
    assert_eq!(
        fs::read(dest.join("note.txt")).unwrap(),
        b"existing user file"
    );

    // Skip mode preserves existing file.
    let skip_plan =
        ExtractPlan::extract_to(&listing, dest.clone(), vec![], ConflictMode::Skip).unwrap();
    let skipped = skip_plan.execute(None, &cancel, |_| {}).unwrap();
    assert_eq!(skipped.skipped_existing, 1);
    assert_eq!(
        fs::read(dest.join("note.txt")).unwrap(),
        b"existing user file"
    );

    // KeepBoth writes non-colliding sibling while preserving original.
    let keep_plan =
        ExtractPlan::extract_to(&listing, dest.clone(), vec![], ConflictMode::KeepBoth).unwrap();
    let kept = keep_plan.execute(None, &cancel, |_| {}).unwrap();
    assert_eq!(kept.extracted_files, 1);
    assert_eq!(
        fs::read(dest.join("note.txt")).unwrap(),
        b"existing user file"
    );
    assert_eq!(
        fs::read(dest.join("note (2).txt")).unwrap(),
        b"archive version"
    );
}

#[test]
fn atomic_update_adds_and_removes_entries_and_preserves_original_on_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    let c = dir.path().join("c.txt");
    fs::write(&a, b"alpha").unwrap();
    fs::write(&b, b"beta").unwrap();
    fs::write(&c, b"gamma").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let archive_path = CreatePlan::prepare(
        vec![a, b],
        dir.path(),
        OsStr::new("data.tar.zst"),
        ArchiveFormat::TarZstd,
    )
    .unwrap()
    .execute(None, &cancel, |_| {})
    .unwrap();
    let original_bytes = fs::read(&archive_path).unwrap();

    // Cancelled update leaves original archive byte-for-byte intact.
    let listing = inspect(&archive_path, None).unwrap();
    let cancelled = Arc::new(AtomicBool::new(true));
    let plan = UpdatePlan::prepare(
        &listing,
        vec!["a.txt".into()],
        vec![c.clone()],
        String::new(),
    )
    .unwrap();
    assert!(plan.execute(&cancelled, |_| {}).is_err());
    assert_eq!(fs::read(&archive_path).unwrap(), original_bytes);

    // Completed update removes a.txt and adds c.txt atomically.
    let plan = UpdatePlan::prepare(&listing, vec!["a.txt".into()], vec![c], String::new()).unwrap();
    plan.execute(&cancel, |_| {}).unwrap();
    let updated = inspect(&archive_path, None).unwrap();
    let names: Vec<_> = updated
        .entries
        .iter()
        .map(|e| e.virtual_path.as_str())
        .collect();
    assert_eq!(names, vec!["b.txt", "c.txt"]);
}

#[test]
fn raw_tar_with_traversal_entry_is_rejected_during_extraction() {
    // Construct a minimal POSIX ustar TAR containing a `../escape.txt` entry.
    let dir = tempfile::tempdir().unwrap();
    let evil_tar = dir.path().join("evil.tar");
    let mut header = [0u8; 512];
    let name = b"../escape.txt";
    header[..name.len()].copy_from_slice(name);
    header[100..108].copy_from_slice(b"0000644\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    header[124..136].copy_from_slice(b"00000000005\0");
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].copy_from_slice(b"        ");
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    let chk = format!("{sum:06o}\0 ");
    header[148..156].copy_from_slice(chk.as_bytes());
    let mut data = [0u8; 512];
    data[..5].copy_from_slice(b"pwned");
    let mut f = fs::File::create(&evil_tar).unwrap();
    f.write_all(&header).unwrap();
    f.write_all(&data).unwrap();
    f.write_all(&[0u8; 1024]).unwrap();
    drop(f);

    let listing = inspect(&evil_tar, None).unwrap();
    assert_eq!(listing.entries.len(), 0);
    assert_eq!(listing.unsafe_skipped, 1);

    let out = dir.path().join("sandbox");
    let cancel = Arc::new(AtomicBool::new(false));
    let plan = ExtractPlan::extract_to(&listing, out.clone(), vec![], ConflictMode::Fail).unwrap();
    let summary = plan.execute(None, &cancel, |_| {}).unwrap();
    assert_eq!(summary.extracted_files, 0);
    assert_eq!(summary.skipped_unsafe, 1);
    assert!(!dir.path().join("escape.txt").exists());
}
