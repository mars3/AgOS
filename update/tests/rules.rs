//! Правила против ошибок Gleam OS. Ключи создаются на время прогона (ADR 0009).

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use agos_update::{FILES, Refusal, Version, check, raise_floor, read_floor, release_version, source};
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
            fs::write(release.package().join(name), format!("содержимое {name}")).unwrap();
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
        vec!["install"],
        vec![],
    ] {
        let out = Command::new(bin).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}
