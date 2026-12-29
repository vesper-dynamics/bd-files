use bd_files::{
    catalog::{Directory, Kind},
    navigation::{Tab, Visit},
    operations::{Effect, Plan},
    preview::{self, Preview},
    trash::TrashPlan,
};
use std::{ffi::OsStr, fs, os::unix::fs::symlink, path::Path};

fn entry(path: &Path, name: &str) -> std::io::Result<bd_files::catalog::Entry> {
    Directory::scan(path)?
        .entries
        .into_iter()
        .find(|e| e.name == name)
        .ok_or_else(|| std::io::Error::other("fixture entry absent"))
}
#[test]
fn non_recursive_lists_and_stale_navigation_are_safe() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    fs::create_dir(p.join("Folder"))?;
    fs::write(p.join("alpha.txt"), "contents")?;
    fs::write(p.join(".hidden"), "hidden")?;
    symlink(p.join("Folder"), p.join("link"))?;
    let d = Directory::scan(p)?;
    assert_eq!(d.entries[0].kind, Kind::Folder);
    assert_eq!(entry(p, "link")?.kind, Kind::Link);
    let mut tab = Tab::new(1, p.into());
    let stale = tab.begin();
    let current = tab.begin();
    assert!(!tab.finish(stale, Visit::Refresh, Ok(d.clone())));
    assert!(tab.finish(current, Visit::Refresh, Ok(d)));
    assert_eq!(tab.visible.len(), 3);
    tab.filter = "alptxt".into();
    tab.rebuild();
    assert_eq!(tab.visible.len(), 1);
    tab.select(0);
    assert_eq!(
        tab.selected().map(|e| e.display()),
        Some("alpha.txt".into())
    );
    tab.filter = "re:(".into();
    tab.rebuild();
    assert!(tab.visible.is_empty());
    assert!(tab.error.is_some());
    Ok(())
}
#[test]
fn reviewed_operations_never_overwrite_or_use_stale_sources()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    fs::write(p.join("a"), "source")?;
    fs::write(p.join("exists"), "keep")?;
    let e = entry(p, "a")?;
    assert!(Plan::for_entry(Effect::Copy, &e, p, OsStr::new("exists")).is_err());
    assert!(Plan::create(p, OsStr::new("../bad")).is_err());
    let plan = Plan::for_entry(Effect::Copy, &e, p, OsStr::new("copy"))?;
    assert!(!p.join("copy").exists());
    plan.execute()?;
    assert_eq!(fs::read(p.join("copy"))?, b"source");
    let plan = Plan::for_entry(Effect::Rename, &e, p, OsStr::new("rename"))?;
    fs::write(p.join("rename"), "collision")?;
    assert!(plan.execute().is_err());
    assert_eq!(fs::read(p.join("rename"))?, b"collision");
    let stale = Plan::for_entry(Effect::Rename, &e, p, OsStr::new("rename2"))?;
    fs::write(p.join("a"), "different length")?;
    assert!(stale.execute().is_err());
    assert!(!p.join("rename2").exists());
    let folder = Plan::create(p, OsStr::new("folder"))?;
    assert!(!p.join("folder").exists());
    folder.execute()?;
    let renamed = Plan::for_entry(Effect::Rename, &entry(p, "a")?, p, OsStr::new("renamed"))?;
    renamed.execute()?;
    assert!(p.join("renamed").is_file());
    assert!(!p.join("a").exists());
    assert_eq!(fs::read(p.join("exists"))?, b"keep");
    Ok(())
}
#[test]
fn preview_refuses_links_and_caps_text_and_images() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    fs::write(p.join("text.txt"), "x".repeat(40 * 1024))?;
    symlink(p.join("text.txt"), p.join("link"))?;
    assert!(matches!(
        preview::load(&entry(p, "link")?),
        Preview::Message(_)
    ));
    assert!(matches!(
        preview::load(&entry(p, "text.txt")?),
        Preview::Text {
            truncated: true,
            ..
        }
    ));
    fs::write(p.join("binary"), [0, 1, 2])?;
    assert!(matches!(
        preview::load(&entry(p, "binary")?),
        Preview::Message(_)
    ));
    image::RgbImage::new(2, 3).save(p.join("sample.png"))?;
    assert!(matches!(
        preview::load(&entry(p, "sample.png")?),
        Preview::Image {
            width: 2,
            height: 3,
            ..
        }
    ));
    Ok(())
}
#[test]
fn trash_moves_item_and_leaves_recoverable_metadata() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    let data = p.join("data");
    fs::create_dir(&data)?;
    let original = p.join("a b.txt");
    fs::write(&original, "keep this")?;
    let plan = TrashPlan::prepare(&entry(p, "a b.txt")?, &data)?;
    assert!(original.exists());
    assert!(!data.join("Trash").exists());
    let destination = plan.execute()?;
    assert!(!original.exists());
    assert_eq!(fs::read(destination)?, b"keep this");
    let meta = fs::read_to_string(data.join("Trash/info/a b.txt.trashinfo"))?;
    assert!(meta.contains("Path="));
    assert!(meta.contains("a%20b.txt"));
    assert!(meta.contains("DeletionDate="));
    Ok(())
}

#[test]
fn long_trash_names_get_distinct_recovery_files() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    let data = p.join("data");
    fs::create_dir(&data)?;
    let name = format!("{}abc", "x".repeat(252));
    let original = p.join(&name);
    fs::write(&original, "first")?;
    let first = TrashPlan::prepare(&entry(p, &name)?, &data)?.execute()?;
    fs::write(&original, "second")?;
    let second = TrashPlan::prepare(&entry(p, &name)?, &data)?.execute()?;
    assert_ne!(first, second);
    for (file, contents) in [(first, b"first".as_slice()), (second, b"second".as_slice())] {
        assert_eq!(fs::read(&file)?, contents);
        let mut info = file.file_name().ok_or("missing basename")?.to_os_string();
        info.push(".trashinfo");
        let metadata = fs::read_to_string(data.join("Trash/info").join(info))?;
        assert!(metadata.contains(&name));
    }
    assert!(!original.exists());
    Ok(())
}

#[test]
fn restore_validates_metadata_and_never_overwrites() -> Result<(), Box<dyn std::error::Error>> {
    use bd_files::trash_restore::{RestorePlan, list};
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    let data = p.join("data");
    fs::create_dir(&data)?;
    let file = p.join("a % name");
    fs::write(&file, b"preserve")?;
    let stored = TrashPlan::prepare(&entry(p, "a % name")?, &data)?.execute()?;
    let items = list(&data)?;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].original, file);
    let plan = RestorePlan::prepare(&items[0])?;
    fs::write(&file, b"collision")?;
    assert!(plan.execute().is_err());
    assert_eq!(fs::read(&stored)?, b"preserve");
    assert_eq!(fs::read(&file)?, b"collision");
    fs::remove_file(&file)?;
    let plan = RestorePlan::prepare(&items[0])?;
    let meta = data.join("Trash/info/a % name.trashinfo");
    let text = fs::read_to_string(&meta)?;
    fs::write(&meta, format!("{text}Path=/invalid\n"))?;
    assert!(plan.execute().is_err());
    assert!(list(&data)?.is_empty());
    fs::write(meta, text)?;
    let restored = RestorePlan::prepare(&list(&data)?[0])?.execute()?;
    assert_eq!(restored, file);
    assert_eq!(fs::read(&restored)?, b"preserve");
    assert!(!stored.exists());
    assert!(list(&data)?.is_empty());
    Ok(())
}
