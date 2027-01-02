//! Правила против ошибок Gleam OS. Ключи создаются на время прогона (ADR 0009).

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use agos_update::{
    FILES, Kind, Refusal, Slot, Target, Version, check, install, keep, partitions, previous, raise_floor, read_floor,
    release_version, source, try_local, verify_menu,
};
use sha2::{Digest, Sha256};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("agos-update-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn openssl(args: &[&str], dir: &Path) {
    let out = Command::new("openssl").args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "openssl {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn key(dir: &Path, name: &str) {
    openssl(
        &["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=AgOS Test — do not trust", "-utf8",
          "-keyout", &format!("{name}.key"), "-out", &format!("{name}.crt")],
        dir,
    );
}

struct Release {
    dir: Dir,
}

impl Release {
    fn new(version: &str) -> Release {
        let release = Release { dir: Dir::new() };
        key(&release.dir.0, "good");
        fs::create_dir(release.package()).unwrap();
        for name in FILES {
            let body = match name.strip_suffix(".efi") {
                Some(stem) => {
                    let slot = if stem.starts_with("agos-a") { "a" } else { "b" };
                    let safe = if stem.ends_with("-safe") { " agos.safe=1" } else { "" };
                    uki(&format!("agos.slot={slot}{safe} новый={name}"))
                }
                None => format!("содержимое {name}").into_bytes(),
            };
            fs::write(release.package().join(name), body).unwrap();
        }
        release.manifest(&release.text(version));
        release.sign("good");
        release
    }

    fn package(&self) -> PathBuf {
        self.dir.0.join("package")
    }

    fn anchor(&self) -> PathBuf {
        self.dir.0.join("good.crt")
    }

    fn text(&self, version: &str) -> String {
        let mut text = format!("agos-update 1\nversion {version}\n");
        for name in FILES {
            let body = fs::read(self.package().join(name)).unwrap();
            let hash: String = Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect();
            text += &format!("file {hash} {} {name}\n", body.len());
        }
        text
    }

    fn manifest(&self, text: &str) {
        fs::write(self.package().join("manifest"), text).unwrap();
    }

    fn sign(&self, name: &str) {
        openssl(
            &["cms", "-sign", "-binary", "-in", "package/manifest", "-signer", &format!("{name}.crt"),
              "-inkey", &format!("{name}.key"), "-outform", "DER", "-out", "package/manifest.sig"],
            &self.dir.0,
        );
    }

    fn check(&self, installed: &str, floor: Option<&str>) -> Result<String, Refusal> {
        let floor = floor.map(|f| Version::parse(f).unwrap());
        check(&self.package(), &self.anchor(), &Version::parse(installed).unwrap(), floor.as_ref())
            .map(|v| v.to_string())
    }
}

#[test]
fn a_signed_newer_release_is_accepted() {
    assert_eq!(Release::new("0.8").check("0.7", None), Ok("0.8".into()));
}

#[test]
fn every_byte_of_the_manifest_is_signed() {
    let release = Release::new("0.8");
    let signed = fs::read_to_string(release.package().join("manifest")).unwrap();
    for changed in [
        signed.replace("version 0.8", "version 9.9"),
        format!("{signed}package backdoor\n"),
        format!("{signed}\n"),
    ] {
        release.manifest(&changed);
        assert_eq!(release.check("0.7", None), Err(Refusal::BadSignature), "{changed}");
    }
}

#[test]
fn a_signed_manifest_with_extra_lines_is_refused() {
    let release = Release::new("0.8");
    release.manifest(&format!("{}package backdoor\n", release.text("0.8")));
    release.sign("good");
    assert!(matches!(release.check("0.7", None), Err(Refusal::BadManifest(_))));
}

#[test]
fn every_file_must_match_the_manifest() {
    for name in FILES {
        let release = Release::new("0.8");
        let path = release.package().join(name);
        let mut body = fs::read(&path).unwrap();
        body[0] ^= 1;
        fs::write(&path, body).unwrap();
        assert_eq!(release.check("0.7", None), Err(Refusal::WrongFile(name.into())));
    }
}

#[test]
fn nothing_unlisted_travels_with_the_package() {
    let release = Release::new("0.8");
    fs::write(release.package().join("post-install.sh"), "rm -rf /").unwrap();
    assert_eq!(release.check("0.7", None), Err(Refusal::WrongFile("post-install.sh".into())));
}

#[test]
fn a_file_cannot_be_a_link() {
    let release = Release::new("0.8");
    let path = release.package().join(FILES[0]);
    let elsewhere = release.dir.0.join("elsewhere");
    fs::rename(&path, &elsewhere).unwrap();
    symlink(&elsewhere, &path).unwrap();
    assert_eq!(release.check("0.7", None), Err(Refusal::WrongFile(FILES[0].into())));
}

#[test]
fn an_older_version_is_refused_even_when_signed() {
    assert_eq!(Release::new("0.6").check("0.7", None), Err(Refusal::Older));
}

/// После возврата на старую копию (M3) работает 0.7, а стояла уже 0.9.
#[test]
fn the_floor_survives_a_return_to_the_other_copy() {
    assert_eq!(Release::new("0.8").check("0.7", Some("0.9")), Err(Refusal::Older));
    // Ту же версию можно поставить заново: так чинят испорченную копию.
    assert_eq!(Release::new("0.9").check("0.7", Some("0.9")), Ok("0.9".into()));
}

#[test]
fn versions_compare_as_numbers() {
    assert!(Version::parse("0.10").unwrap() > Version::parse("0.9").unwrap());
    assert_eq!(Version::parse("0.8"), Version::parse("0.8.0"));
    for bad in ["", "1.", ".1", "+1", "1.2.3.4.5", "v1", "1 2"] {
        assert!(Version::parse(bad).is_none(), "{bad}");
    }
    assert_eq!(release_version("NAME=AgOS\nVERSION=пробная 0.7\n"), Version::parse("0.7"));
}

#[test]
fn the_floor_only_goes_up() {
    let dir = Dir::new();
    let path = dir.0.join("floor");
    assert_eq!(read_floor(&path), Ok(None));
    raise_floor(&path, &Version::parse("0.9").unwrap()).unwrap();
    raise_floor(&path, &Version::parse("0.7").unwrap()).unwrap();
    assert_eq!(read_floor(&path), Ok(Version::parse("0.9")));
    fs::write(&path, "мусор").unwrap();
    assert_eq!(read_floor(&path), Err(Refusal::BadFloor));
}

#[test]
fn no_signature_and_no_anchor_are_both_refusals() {
    let release = Release::new("0.8");
    fs::write(release.package().join("manifest.sig"), "").unwrap();
    assert_eq!(release.check("0.7", None), Err(Refusal::BadSignature));
    fs::remove_file(release.package().join("manifest.sig")).unwrap();
    assert_eq!(release.check("0.7", None), Err(Refusal::NoSignature));
    let release = Release::new("0.8");
    fs::remove_file(release.anchor()).unwrap();
    assert_eq!(release.check("0.7", None), Err(Refusal::NoAnchor));
}

#[test]
fn a_foreign_key_is_refused_even_with_the_same_name() {
    let release = Release::new("0.8");
    key(&release.dir.0, "other");
    release.sign("other");
    assert_eq!(release.check("0.7", None), Err(Refusal::BadSignature));
}

#[test]
fn the_source_comes_only_from_a_protected_system_file() {
    let dir = Dir::new();
    let path = dir.0.join("update.conf");
    let me = fs::metadata(&dir.0).unwrap().uid();
    let mode = |m: u32| fs::set_permissions(&path, fs::Permissions::from_mode(m)).unwrap();
    fs::write(&path, "# откуда\nsource=/media/usb/agos\n").unwrap();
    mode(0o644);
    assert_eq!(source(&path, me), Ok(PathBuf::from("/media/usb/agos")));
    assert_eq!(source(&path, me + 1), Err(Refusal::BadSource), "чужой владелец");
    mode(0o666);
    assert_eq!(source(&path, me), Err(Refusal::BadSource), "пишут все");
    mode(0o644);
    let link = dir.0.join("link.conf");
    symlink(&path, &link).unwrap();
    assert_eq!(source(&link, me), Err(Refusal::BadSource), "ссылка");
    for bad in ["source=relative/dir\n", "source=/a\nsource=/b\n", "verify=no\nsource=/a\n", ""] {
        fs::write(&path, bad).unwrap();
        assert_eq!(source(&path, me), Err(Refusal::BadSource), "{bad}");
    }
}

#[test]
fn the_command_takes_no_path_and_no_switch() {
    let bin = env!("CARGO_BIN_EXE_agos-update");
    for args in [
        vec!["check", "/tmp/package"],
        vec!["check", "--no-verify"],
        vec!["check", "--anchor=/tmp/my.crt"],
        vec!["install", "/tmp/package"],
        vec!["install", "--force"],
        vec!["check", "install"],
        vec![],
    ] {
        let out = Command::new(bin).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

/// Наименьший PE с секцией `.cmdline`: столько `agos-update` из UKI и читает.
fn uki(cmdline: &str) -> Vec<u8> {
    let mut file = vec![0; 128];
    file[..2].copy_from_slice(b"MZ");
    file[60] = 64;
    file[64..68].copy_from_slice(b"PE\0\0");
    file[70] = 1; // секций
    // Таблица секций сразу за заголовком: SizeOfOptionalHeader равен нулю.
    let mut section = [0; 40];
    section[..8].copy_from_slice(b".cmdline");
    section[8..12].copy_from_slice(&(cmdline.len() as u32).to_le_bytes());
    section[16..20].copy_from_slice(&(cmdline.len() as u32).to_le_bytes());
    section[20..24].copy_from_slice(&128u32.to_le_bytes());
    file[88..128].copy_from_slice(&section);
    file.extend_from_slice(cmdline.as_bytes());
    file
}

/// ESP и раздел копии из обычных файлов: записи загрузчика как их кладёт build/image.sh.
struct Disk {
    dir: Dir,
}

impl Disk {
    fn new() -> Disk {
        let disk = Disk { dir: Dir::new() };
        let menu = disk.esp().join("loader/entries");
        fs::create_dir_all(&menu).unwrap();
        for slot in ["a", "b"] {
            fs::create_dir_all(disk.esp().join(format!("agos-{slot}"))).unwrap();
            fs::write(disk.esp().join(format!("agos-{slot}/agos.efi")), uki(&format!("agos.slot={slot} panic=10"))).unwrap();
            fs::write(disk.esp().join(format!("agos-{slot}/safe.efi")), uki(&format!("agos.slot={slot} agos.safe=1"))).unwrap();
            fs::write(
                menu.join(format!("agos-{slot}+1.conf")),
                format!("title AgOS {slot}\nsort-key agos-{slot}\nuki /agos-{slot}/agos.efi\n"),
            )
            .unwrap();
        }
        fs::write(menu.join("agos-safe.conf"), "sort-key agos-safe\nuki /agos-b/safe.efi\n")
            .unwrap();
        fs::write(disk.slot(), vec![0; 4096]).unwrap();
        disk
    }

    fn esp(&self) -> PathBuf {
        self.dir.0.join("esp")
    }

    fn slot(&self) -> PathBuf {
        self.dir.0.join("slot")
    }

    fn menu(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = fs::read_dir(self.esp().join("loader/entries"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (e.file_name().into_string().unwrap(), fs::read_to_string(e.path()).unwrap())
            })
            .collect();
        all.sort();
        all
    }

    fn entry(&self, name: &str) -> String {
        self.menu().into_iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("нет {name}: {:?}", self.menu())).1
    }

    fn install(&self, release: &Release, running: Slot, flush: &dyn Fn() -> std::io::Result<()>) -> Result<String, Refusal> {
        let (slot, esp) = (self.slot(), self.esp());
        let target = Target { running, slot: &slot, esp: &esp, flush };
        install(&release.package(), &release.anchor(), &Version::parse("0.7").unwrap(), None, &target, Kind::Main)
            .map(|v| v.to_string())
    }
}

#[test]
fn the_new_copy_boots_first_with_one_try() {
    let (release, disk) = (Release::new("0.8"), Disk::new());
    assert_eq!(disk.install(&release, Slot::A, &|| Ok(())), Ok("0.8".into()));
    let system = fs::read(release.package().join("system.squashfs")).unwrap();
    assert_eq!(fs::read(disk.slot()).unwrap()[..system.len()], system[..]);
    for (on_esp, in_package) in [("agos-b/agos.efi", "agos-b.efi"), ("agos-b/safe.efi", "agos-b-safe.efi")] {
        assert_eq!(fs::read(disk.esp().join(on_esp)).unwrap(), fs::read(release.package().join(in_package)).unwrap());
    }
    assert_eq!(fs::read(disk.esp().join("agos-a/agos.efi")).unwrap(), uki("agos.slot=a panic=10"));
    let names: Vec<String> = disk.menu().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["agos-a+1.conf", "agos-b+1.conf", "agos-safe.conf"]);
    assert!(disk.entry("agos-b+1.conf").contains("sort-key agos-1\n"));
    assert!(disk.entry("agos-a+1.conf").contains("sort-key agos-2\n"));
    // Безопасный режим остаётся на копии, которая точно работает.
    assert!(disk.entry("agos-safe.conf").contains("uki /agos-a/safe.efi"));
}

#[test]
fn a_trial_copy_boots_once_and_the_working_one_stays_first() {
    let (release, disk) = (Release::new("0.8"), Disk::new());
    let (slot, esp) = (disk.slot(), disk.esp());
    let target = Target { running: Slot::A, slot: &slot, esp: &esp, flush: &|| Ok(()) };
    let seven = Version::parse("0.7").unwrap();
    install(&release.package(), &release.anchor(), &seven, None, &target, Kind::Trial).unwrap();
    assert!(disk.entry("agos-try+1.conf").contains("uki /agos-b/agos.efi"));
    assert!(disk.entry("agos-a+1.conf").contains("sort-key agos-1\n"));
    assert!(disk.entry("agos-b+0-1.conf").contains("sort-key agos-2\n"));
    assert_eq!(verify_menu(&esp, Slot::B), Ok(()));
    // Загрузчик списал разовую попытку: дальше снова прежняя.
    let menu = esp.join("loader/entries");
    fs::rename(menu.join("agos-try+1.conf"), menu.join("agos-try+0-1.conf")).unwrap();
    assert_eq!(verify_menu(&esp, Slot::A), Ok(()));
    keep(&esp, Slot::B).unwrap();
    assert_eq!(verify_menu(&esp, Slot::B), Ok(()));
}

#[test]
fn an_own_kernel_needs_no_signature_but_only_goes_in_on_trial() {
    let (release, disk) = (Release::new("0.7"), Disk::new());
    let package = release.package();
    fs::remove_file(package.join("manifest.sig")).unwrap();
    fs::set_permissions(&package, fs::Permissions::from_mode(0o755)).unwrap();
    let me = fs::metadata(&package).unwrap().uid();
    let (slot, esp) = (disk.slot(), disk.esp());
    let target = Target { running: Slot::A, slot: &slot, esp: &esp, flush: &|| Ok(()) };
    let seven = Version::parse("0.7").unwrap();
    let before = disk.menu();
    // Обычная постановка без подписи по-прежнему отказывает.
    assert_eq!(release.check("0.7", None), Err(Refusal::NoSignature));
    // Чужой каталог и каталог, куда пишут все, не годятся.
    assert_eq!(try_local(&package, me + 1, &seven, None, &target), Err(Refusal::BadSource));
    fs::set_permissions(&package, fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(try_local(&package, me, &seven, None, &target), Err(Refusal::BadSource));
    assert_eq!(disk.menu(), before);
    fs::set_permissions(&package, fs::Permissions::from_mode(0o755)).unwrap();
    try_local(&package, me, &seven, None, &target).unwrap();
    assert!(disk.entry("agos-try+1.conf").contains("uki /agos-b/agos.efi"));
    assert!(disk.entry("agos-a+1.conf").contains("sort-key agos-1\n"));
}

#[test]
fn a_break_while_writing_leaves_the_working_copy_first() {
    let (release, disk) = (Release::new("0.8"), Disk::new());
    let cut = || Err(std::io::Error::other("питание пропало"));
    assert!(matches!(disk.install(&release, Slot::A, &cut), Err(Refusal::Write(_))));
    assert!(disk.entry("agos-a+1.conf").contains("sort-key agos-1\n"));
    assert!(disk.entry("agos-b+0-1.conf").contains("sort-key agos-2\n"));
    // Повтор доводит дело до конца.
    assert!(disk.install(&release, Slot::A, &|| Ok(())).is_ok());
    assert!(disk.entry("agos-b+1.conf").contains("sort-key agos-1\n"));
}

#[test]
fn what_is_read_back_must_match_the_manifest() {
    let (release, disk) = (Release::new("0.8"), Disk::new());
    let slot = disk.slot();
    let spoil = || fs::write(&slot, vec![0xff; 4096]);
    assert!(matches!(disk.install(&release, Slot::A, &spoil), Err(Refusal::Write(_))));
    disk.entry("agos-b+0-1.conf");
}

#[test]
fn a_refused_package_changes_nothing() {
    let (release, disk) = (Release::new("0.6"), Disk::new());
    let before = (disk.menu(), fs::read(disk.slot()).unwrap());
    assert_eq!(disk.install(&release, Slot::A, &|| Ok(())), Err(Refusal::Older));
    assert_eq!((disk.menu(), fs::read(disk.slot()).unwrap()), before);
}

#[test]
fn a_system_that_does_not_fit_changes_nothing() {
    let (release, disk) = (Release::new("0.8"), Disk::new());
    fs::write(disk.slot(), "мало").unwrap();
    let before = disk.menu();
    assert!(matches!(disk.install(&release, Slot::A, &|| Ok(())), Err(Refusal::Write(_))));
    assert_eq!(disk.menu(), before);
}

#[test]
fn partitions_are_taken_from_the_disk_that_is_running() {
    let dir = Dir::new();
    let class = dir.0.join("class");
    fs::create_dir(&class).unwrap();
    let add = |disk: &str, part: &str, label: &str| {
        let real = dir.0.join("devices").join(disk).join(part);
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("uevent"), format!("DEVNAME={part}\nPARTNAME={label}\n")).unwrap();
        symlink(&real, class.join(part)).unwrap();
    };
    add("sda", "sda1", "esp");
    add("sdb", "sdb1", "esp");
    add("sdb", "sdb2", "agos-a");
    add("sdb", "sdb3", "agos-b");
    assert_eq!(partitions(&class, Slot::A), Ok(("sdb3".into(), "sdb1".into())));
    assert_eq!(partitions(&class, Slot::B), Ok(("sdb2".into(), "sdb1".into())));
    add("sdc", "sdc2", "agos-a");
    assert!(partitions(&class, Slot::A).is_err(), "две флешки AgOS");
    assert_eq!(Slot::from_cmdline("agos.slot=b agos.safe=1 quiet"), Some(Slot::B));
    assert_eq!(Slot::from_cmdline("quiet"), None);
}

/// Что лежит в меню после включения прежней копии: загрузчик списал попытку,
/// а `image/init` и `agos-health` чужое имя не трогают.
#[test]
fn the_previous_version_boots_once_and_then_gives_way() {
    let (release, disk) = (Release::new("0.8"), Disk::new());
    disk.install(&release, Slot::A, &|| Ok(())).unwrap();
    // Загрузились в новую B; прежняя лежит в A.
    fs::write(disk.slot(), "hsqs прежняя система").unwrap();
    let (slot, esp) = (disk.slot(), disk.esp());
    let target = Target { running: Slot::B, slot: &slot, esp: &esp, flush: &|| Ok(()) };
    previous(&target).unwrap();
    assert!(disk.entry("agos-try+1.conf").contains("sort-key agos-0\n"));
    assert_eq!(verify_menu(&esp, Slot::A), Ok(()));
    let menu = esp.join("loader/entries");
    fs::rename(menu.join("agos-try+1.conf"), menu.join("agos-try+0-1.conf")).unwrap();
    assert_eq!(verify_menu(&esp, Slot::B), Ok(()), "без keep следующее включение вернёт новую");
    keep(&esp, Slot::A).unwrap();
    assert_eq!(verify_menu(&esp, Slot::A), Ok(()));
    let names: Vec<String> = disk.menu().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["agos-a+1.conf", "agos-b+1.conf", "agos-safe.conf"]);
    assert!(disk.entry("agos-safe.conf").contains("uki /agos-a/safe.efi"));
}

#[test]
fn an_empty_second_copy_is_not_offered() {
    let disk = Disk::new();
    let (slot, esp, before) = (disk.slot(), disk.esp(), disk.menu());
    let target = Target { running: Slot::A, slot: &slot, esp: &esp, flush: &|| Ok(()) };
    assert!(matches!(previous(&target), Err(Refusal::Write(_))));
    assert_eq!(disk.menu(), before);
}

#[test]
fn a_menu_that_would_boot_the_wrong_copy_is_noticed() {
    let disk = Disk::new();
    assert_eq!(verify_menu(&disk.esp(), Slot::A), Ok(()));
    assert!(verify_menu(&disk.esp(), Slot::B).is_err());
    // UKI чужой копии под своим именем: загрузчик поднял бы не ту.
    fs::write(disk.esp().join("agos-a/agos.efi"), uki("agos.slot=b")).unwrap();
    assert!(verify_menu(&disk.esp(), Slot::A).is_err());
    fs::write(disk.esp().join("agos-a/agos.efi"), "не PE").unwrap();
    assert!(verify_menu(&disk.esp(), Slot::A).is_err());
    fs::remove_file(disk.esp().join("agos-a/agos.efi")).unwrap();
    assert!(verify_menu(&disk.esp(), Slot::A).is_err());
}

/// Манифест, который пишет `make bundle`, принимается этой проверкой.
#[test]
fn the_manifest_from_make_bundle_is_accepted() {
    let release = Release::new("0.8");
    let script = "import sys, pathlib; sys.path.insert(0, 'build'); import bundle; \
                  p = pathlib.Path(sys.argv[1]); (p / 'manifest').write_text(bundle.manifest(p, '0.9'))";
    let out = Command::new("python3")
        .args(["-B", "-c", script])
        .arg(release.package())
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    release.sign("good");
    assert_eq!(release.check("0.8", None), Ok("0.9".into()));
}
