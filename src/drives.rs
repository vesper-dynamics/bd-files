//! UDisks2 removable filesystem discovery and explicitly reviewed operations.
//! No service activation; target a unique bus owner, not a replaceable well-known name.
use std::{
    collections::HashMap, ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf, time::Duration,
};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder, fdo::DBusProxy},
    fdo::ManagedObjects,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const FS: &str = "org.freedesktop.UDisks2.Filesystem";
type Props = HashMap<String, OwnedValue>;
fn val<T: TryFrom<OwnedValue>>(props: &Props, name: &str) -> Option<T> {
    props.get(name)?.try_clone().ok()?.try_into().ok()
}
fn path(bytes: Vec<u8>) -> Option<PathBuf> {
    let bytes = bytes.strip_suffix(&[0])?;
    if bytes.contains(&0) {
        return None;
    }
    let p = PathBuf::from(OsString::from_vec(bytes.to_vec()));
    p.is_absolute().then_some(p)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub object: String,
    pub owner: String,
    bus_id: String,
    pub label: String,
    pub device: PathBuf,
    pub uuid: String,
    pub drive_id: String,
    pub size: u64,
    pub device_number: u64,
    pub mounts: Vec<PathBuf>,
}
fn parse(owner: &str, bus_id: &str, objects: &ManagedObjects) -> Vec<Drive> {
    let mut result = Vec::new();
    for (object, interfaces) in objects {
        let (Some(block), Some(fs)) = (interfaces.get(BLOCK), interfaces.get(FS)) else {
            continue;
        };
        let Some(drive_obj): Option<OwnedObjectPath> = val(block, "Drive") else {
            continue;
        };
        let Some(drive) = objects.get(&drive_obj).and_then(|o| o.get(DRIVE)) else {
            continue;
        };
        if val::<bool>(block, "HintSystem") != Some(false)
            || val::<bool>(block, "HintIgnore") != Some(false)
            || !(val::<bool>(drive, "Removable") == Some(true)
                || val::<bool>(drive, "MediaRemovable") == Some(true)
                || val::<String>(drive, "ConnectionBus").as_deref() == Some("usb"))
        {
            continue;
        }
        let Some(device) = val::<Vec<u8>>(block, "Device").and_then(path) else {
            continue;
        };
        let Some(uuid): Option<String> = val(block, "IdUUID") else {
            continue;
        };
        let Some(drive_id): Option<String> = val(drive, "Id") else {
            continue;
        };
        let Some(device_number) = val(block, "DeviceNumber") else {
            continue;
        };
        let Some(size) = val(block, "Size") else {
            continue;
        };
        let Some(mounts): Option<Vec<Vec<u8>>> = val(fs, "MountPoints") else {
            continue;
        };
        let count = mounts.len();
        let mounts: Vec<_> = mounts.into_iter().filter_map(path).collect();
        if mounts.len() != count {
            continue;
        }
        // Require a persistent drive or filesystem identity in addition to object path and device number.
        if drive_id.is_empty() && uuid.is_empty() {
            continue;
        }
        result.push(Drive {
            object: object.to_string(),
            owner: owner.into(),
            bus_id: bus_id.into(),
            label: crate::catalog::display(&val::<String>(block, "IdLabel").unwrap_or_default()),
            device,
            uuid,
            drive_id,
            size,
            device_number,
            mounts,
        });
    }
    result.sort_by(|a, b| a.device.cmp(&b.device));
    result.truncate(128);
    result
}
fn connection() -> Result<Connection> {
    Ok(Builder::system()?
        .method_timeout(Duration::from_secs(15))
        .build()?)
}
pub fn list_on(conn: &Connection) -> Result<Vec<Drive>> {
    let bus = DBusProxy::new(conn)?;
    let id = bus.get_id()?;
    let owner = bus.get_name_owner(SERVICE.try_into()?)?;
    let proxy = Proxy::new(
        conn,
        owner.as_str(),
        ROOT,
        "org.freedesktop.DBus.ObjectManager",
    )?;
    let objects: ManagedObjects = proxy.call("GetManagedObjects", &())?;
    Ok(parse(owner.as_str(), id.as_str(), &objects))
}
pub fn list() -> Result<Vec<Drive>> {
    list_on(&connection()?)
}
#[derive(Clone, Debug)]
pub struct DrivePlan {
    drive: Drive,
    mount: bool,
}
impl DrivePlan {
    pub fn drive(&self) -> &Drive {
        &self.drive
    }
    pub fn mount(&self) -> bool {
        self.mount
    }
    pub fn prepare(drive: &Drive, mount: bool) -> Result<Self> {
        if mount != drive.mounts.is_empty() {
            return Err("Mount state changed or invalid action".into());
        }
        Ok(Self {
            drive: drive.clone(),
            mount,
        })
    }
    pub fn execute_on(self, conn: &Connection) -> Result<String> {
        if !list_on(conn)?.contains(&self.drive) {
            return Err("Removable drive changed; refresh and review again".into());
        }
        let proxy = Proxy::new(
            conn,
            self.drive.owner.as_str(),
            self.drive.object.as_str(),
            FS,
        )?;
        let options: HashMap<&str, Value<'_>> =
            HashMap::from([("auth.no_user_interaction", Value::Bool(true))]);
        if self.mount {
            let mount: String = proxy.call("Mount", &(options,))?;
            Ok(format!("Mounted at {mount}; refresh drives to browse"))
        } else {
            proxy.call::<_, _, ()>("Unmount", &(options,))?;
            Ok("Unmounted removable filesystem".into())
        }
    }
    pub fn execute(self) -> Result<String> {
        self.execute_on(&connection()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        process::{Child, Command, Stdio},
        sync::{Arc, Mutex},
    };
    use zbus::{interface, zvariant::OwnedValue};
    struct Bus {
        _root: tempfile::TempDir,
        address: String,
        child: Child,
    }
    impl Bus {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let socket = root.path().join("bus");
            let address = format!("unix:path={}", socket.display());
            let config = root.path().join("bus.conf");
            fs::write(&config,format!("<busconfig><type>session</type><listen>{address}</listen><auth>EXTERNAL</auth><policy context=\"default\"><allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>")).unwrap();
            let child = Command::new("/usr/bin/dbus-daemon")
                .args(["--nofork", "--nopidfile"])
                .arg(format!("--config-file={}", config.display()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            for _ in 0..100 {
                if socket.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(socket.exists());
            Self {
                _root: root,
                address,
                child,
            }
        }
        fn builder(&self) -> Builder<'_> {
            Builder::address(self.address.as_str())
                .unwrap()
                .method_timeout(Duration::from_secs(2))
        }
    }
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
    const OBJ: &str = "/org/freedesktop/UDisks2/block_devices/test";
    const DRIVE_OBJ: &str = "/org/freedesktop/UDisks2/drives/test";
    #[derive(Default)]
    struct State {
        mounted: bool,
        count: usize,
        replaced: bool,
    }
    struct Manager(Arc<Mutex<State>>);
    fn v(value: impl Into<Value<'static>>) -> OwnedValue {
        OwnedValue::try_from(value.into()).unwrap()
    }
    #[interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl Manager {
        fn get_managed_objects(&self) -> ManagedObjects {
            let state = self.0.lock().unwrap();
            let block = HashMap::from([
                (
                    "Drive".into(),
                    v(zbus::zvariant::ObjectPath::try_from(DRIVE_OBJ).unwrap()),
                ),
                ("HintSystem".into(), v(false)),
                ("HintIgnore".into(), v(false)),
                ("Device".into(), v(b"/dev/fixture\0".to_vec())),
                (
                    "IdUUID".into(),
                    v(if state.replaced { "other" } else { "first" }),
                ),
                ("IdLabel".into(), v("Fixture")),
                ("DeviceNumber".into(), v(22u64)),
                ("Size".into(), v(4096u64)),
            ]);
            let mounts: Vec<Vec<u8>> = if state.mounted {
                vec![b"/media/fixture\0".to_vec()]
            } else {
                vec![]
            };
            HashMap::from([
                (
                    OwnedObjectPath::try_from(DRIVE_OBJ).unwrap(),
                    HashMap::from([(
                        DRIVE.try_into().unwrap(),
                        HashMap::from([
                            ("Removable".into(), v(true)),
                            ("Id".into(), v("fixture-drive")),
                        ]),
                    )]),
                ),
                (
                    OwnedObjectPath::try_from(OBJ).unwrap(),
                    HashMap::from([
                        (BLOCK.try_into().unwrap(), block),
                        (
                            FS.try_into().unwrap(),
                            HashMap::from([("MountPoints".into(), v(mounts))]),
                        ),
                    ]),
                ),
            ])
        }
    }
    struct Filesystem(Arc<Mutex<State>>);
    #[interface(name = "org.freedesktop.UDisks2.Filesystem")]
    impl Filesystem {
        fn mount(&self, options: HashMap<String, OwnedValue>) -> String {
            assert_eq!(
                val::<bool>(&options, "auth.no_user_interaction"),
                Some(true)
            );
            let mut state = self.0.lock().unwrap();
            state.count += 1;
            state.mounted = true;
            "/media/fixture".into()
        }
        fn unmount(&self, options: HashMap<String, OwnedValue>) {
            assert_eq!(
                val::<bool>(&options, "auth.no_user_interaction"),
                Some(true)
            );
            let mut state = self.0.lock().unwrap();
            state.count += 1;
            state.mounted = false;
        }
    }
    #[test]
    fn actual_private_bus_review_and_stale_replacement() {
        let bus = Bus::new();
        let state = Arc::new(Mutex::new(State::default()));
        let _server = bus
            .builder()
            .name(SERVICE)
            .unwrap()
            .serve_at(ROOT, Manager(state.clone()))
            .unwrap()
            .serve_at(OBJ, Filesystem(state.clone()))
            .unwrap()
            .build()
            .unwrap();
        let client = bus.builder().build().unwrap();
        let drives = list_on(&client).unwrap();
        assert_eq!(drives.len(), 1);
        let plan = DrivePlan::prepare(&drives[0], true).unwrap();
        assert_eq!(state.lock().unwrap().count, 0);
        state.lock().unwrap().replaced = true;
        assert!(plan.execute_on(&client).is_err());
        assert_eq!(state.lock().unwrap().count, 0);
        DrivePlan::prepare(&list_on(&client).unwrap()[0], true)
            .unwrap()
            .execute_on(&client)
            .unwrap();
        assert_eq!(
            list_on(&client).unwrap()[0].mounts,
            vec![PathBuf::from("/media/fixture")]
        );
        DrivePlan::prepare(&list_on(&client).unwrap()[0], false)
            .unwrap()
            .execute_on(&client)
            .unwrap();
        assert!(list_on(&client).unwrap()[0].mounts.is_empty());
        assert_eq!(state.lock().unwrap().count, 2);
    }
}
