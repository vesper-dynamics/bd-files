use bd_files::{associations::Choices, catalog::Directory};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn gio_fixture() {
    // Execute this same test binary under an isolated process environment.
    // Never change process-global env from a concurrent Rust test thread.
    if std::env::var_os("BD_MIME_TEST_ROOT").is_some() {
        let root = std::path::PathBuf::from(std::env::var_os("BD_MIME_TEST_ROOT").unwrap());
        let entry = Directory::scan(&root.join("files"))
            .unwrap()
            .entries
            .remove(0);
        let choices = Choices::load(&entry).unwrap();
        assert_eq!(choices.default.as_deref(), Some("fixture-one.desktop"));
        let two = choices
            .apps
            .iter()
            .find(|a| a.id == "fixture-two.desktop")
            .unwrap();
        let stale = choices.plan(two, true).unwrap();
        fs::write(root.join("data/applications/fixture-two.desktop"),"[Desktop Entry]\nType=Application\nName=Changed fixture\nExec=/usr/bin/true %f\nMimeType=text/plain;\n").unwrap();
        assert!(stale.execute().is_err());
        let choices = Choices::load(&entry).unwrap();
        let two = choices
            .apps
            .iter()
            .find(|a| a.id == "fixture-two.desktop")
            .unwrap();
        choices.plan(two, true).unwrap().execute().unwrap();
        assert_eq!(
            Choices::load(&entry).unwrap().default.as_deref(),
            Some("fixture-two.desktop")
        );
        let one = Choices::load(&entry).unwrap();
        let one_app = one
            .apps
            .iter()
            .find(|a| a.id == "fixture-one.desktop")
            .unwrap();
        one.plan(one_app, false).unwrap().execute().unwrap();
        for _ in 0..100 {
            if root.join("home/receipt").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            fs::read(root.join("home/receipt")).unwrap(),
            entry.path.as_os_str().as_encoded_bytes()
        );
        assert_eq!(
            Choices::load(&entry).unwrap().default.as_deref(),
            Some("fixture-two.desktop")
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["files", "home", "config", "cache", "data/applications"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("files/a ; $ literal.txt"), b"fixture\n").unwrap();
    let launcher = root.join("launcher");
    fs::write(
        &launcher,
        "#!/bin/sh\nprintf '%s' \"$1\" > \"$HOME/receipt\"\n",
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).unwrap();
    for (id, exec) in [
        ("fixture-one.desktop", launcher.display().to_string()),
        ("fixture-two.desktop", "/usr/bin/true".into()),
    ] {
        fs::write(root.join("data/applications").join(id),format!("[Desktop Entry]\nType=Application\nName={id}\nExec={exec} %f\nMimeType=text/plain;\n")).unwrap();
    }
    fs::write(
        root.join("data/applications/mimeinfo.cache"),
        "[MIME Cache]\ntext/plain=fixture-one.desktop;fixture-two.desktop;\n",
    )
    .unwrap();
    fs::write(
        root.join("config/mimeapps.list"),
        "[Default Applications]\ntext/plain=fixture-one.desktop;\n",
    )
    .unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "gio_fixture", "--nocapture"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_DATA_DIRS", root.join("data"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_DIRS", root.join("config"))
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env("BD_MIME_TEST_ROOT", root)
        .status()
        .unwrap();
    assert!(status.success());
}
