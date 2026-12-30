//! Tests for multi-selection, virtual archive navigation, recursive directory
//! copy/move, conflict policies, bulk rename, properties, and bookmarks.
use bd_files::{
    archive::{ArchiveFormat, ConflictMode, CreatePlan, inspect},
    bookmarks::Store as BookmarkStore,
    catalog::Directory,
    navigation::{Sort, Tab, Visit},
    operations::{
        BatchEffect, BatchPlan, BulkRenamePlan, BulkRenameRule, Plan, inspect_properties,
    },
};
use std::{
    ffi::OsStr,
    fs,
    sync::{Arc, atomic::AtomicBool},
};

#[test]
fn multi_select_ctrl_shift_and_archive_tab_navigation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), b"1").unwrap();
    fs::write(dir.path().join("b.txt"), b"22").unwrap();
    fs::write(dir.path().join("c.txt"), b"333").unwrap();
    let scanned = Directory::scan(dir.path()).unwrap();

    let mut tab = Tab::new(1, dir.path().to_path_buf());
    let g = tab.begin();
    assert!(tab.finish(g, Visit::Refresh, Ok(scanned)));

    // Single click, Shift range select, Ctrl toggle, Select All.
    tab.select_click(0, false, false);
    assert_eq!(tab.selected_summary(), (1, 1));
    tab.select_click(2, false, true);
    assert_eq!(tab.selected_summary(), (3, 6));
    tab.select_click(1, true, false);
    assert_eq!(tab.selected_summary(), (2, 4));
    tab.select_all();
    assert_eq!(tab.selected_summary(), (3, 6));

    // Create a ZIP and enter it as a virtual folder inside the same Tab.
    let cancel = Arc::new(AtomicBool::new(false));
    let zip_path = CreatePlan::prepare(
        vec![dir.path().join("a.txt"), dir.path().join("b.txt")],
        dir.path(),
        OsStr::new("pack.zip"),
        ArchiveFormat::Zip,
    )
    .unwrap()
    .execute(None, &cancel, |_| {})
    .unwrap();
    let listing = inspect(&zip_path, None).unwrap();
    tab.enter_archive(listing);
    assert!(tab.in_archive());
    assert_eq!(tab.archive.as_ref().unwrap().visible.len(), 2);
    tab.sort = Sort::Size;
    tab.rebuild();
    assert_eq!(tab.archive.as_ref().unwrap().row(0).unwrap().name, "b.txt");
    assert!(tab.archive_up());
    assert!(!tab.in_archive());
}

#[test]
fn recursive_copy_conflict_handling_and_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let src_root = dir.path().join("src");
    let dst_root = dir.path().join("dst");
    fs::create_dir_all(src_root.join("folder/sub")).unwrap();
    fs::create_dir_all(&dst_root).unwrap();
    fs::write(src_root.join("folder/sub/file.txt"), b"payload").unwrap();

    // New empty file via Plan::create_file.
    let created = Plan::create_file(&src_root, OsStr::new("notes.md"))
        .unwrap()
        .execute()
        .unwrap();
    assert!(created.is_file());

    let scanned = Directory::scan(&src_root).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    // Recursive copy of both folder and file.
    let plan = BatchPlan::prepare(
        BatchEffect::Copy,
        &scanned.entries,
        &dst_root,
        ConflictMode::Fail,
    )
    .unwrap();
    let summary = plan.execute(&cancel, |_| {}).unwrap();
    assert_eq!(summary.transferred_dirs, 2);
    assert_eq!(summary.transferred_files, 2);
    assert_eq!(
        fs::read(dst_root.join("folder/sub/file.txt")).unwrap(),
        b"payload"
    );

    // Repeating with ConflictMode::Fail refuses overwrite.
    assert!(
        BatchPlan::prepare(
            BatchEffect::Copy,
            &scanned.entries,
            &dst_root,
            ConflictMode::Fail,
        )
        .is_err()
    );

    // Repeating with ConflictMode::KeepBoth preserves original and creates sibling.
    let keep = BatchPlan::prepare(
        BatchEffect::Copy,
        &scanned.entries,
        &dst_root,
        ConflictMode::KeepBoth,
    )
    .unwrap();
    let kept = keep.execute(&cancel, |_| {}).unwrap();
    assert!(kept.transferred_files >= 1);
    assert!(dst_root.join("notes (2).md").is_file());
}

#[test]
fn bulk_rename_preview_rejects_conflicts_and_applies_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("photo_a.jpg"), b"1").unwrap();
    fs::write(dir.path().join("photo_b.jpg"), b"2").unwrap();
    let scanned = Directory::scan(dir.path()).unwrap();

    // Duplicate target name is flagged and cannot apply.
    let bad = BulkRenamePlan::preview(
        dir.path(),
        &scanned.entries,
        &BulkRenameRule::Replace {
            find: "_a".into(),
            replace: "_b".into(),
        },
    )
    .unwrap();
    assert!(!bad.ready());
    assert!(bad.execute().is_err());

    // Numbered sequence renames both cleanly, preserving extensions.
    let good = BulkRenamePlan::preview(
        dir.path(),
        &scanned.entries,
        &BulkRenameRule::Numbered {
            base: "trip".into(),
            start: 1,
        },
    )
    .unwrap();
    assert!(good.ready());
    assert_eq!(good.execute().unwrap(), 2);
    assert!(dir.path().join("trip-01.jpg").is_file());
    assert!(dir.path().join("trip-02.jpg").is_file());
}

#[test]
fn properties_and_bookmarks_stay_bounded_and_accurate() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("docs");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), b"hello").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let props = inspect_properties(&folder, &cancel).unwrap();
    assert_eq!(props.child_files, 1);
    assert_eq!(props.size, 5);
    assert!(props.permissions.contains('('));

    let store = BookmarkStore::at(dir.path().join("bookmarks.txt"));
    assert!(store.load().is_empty());
    let added = store.add(&folder).unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].label, "docs");
    assert_eq!(store.load().len(), 1);
    let removed = store.remove(&folder).unwrap();
    assert!(removed.is_empty());
}
