//! Файлы человека для своего ИИ (ADR 0038). Работает от имени самого человека: что можно ему, то можно и здесь.
//!
//! Ничего не пропадает: прежнее содержимое остаётся в `~/.local/share/agos/undo`, удалённое лежит в обычной корзине.

use crate::apps::{plain, same};
use crate::command::hidden;
use crate::journal::Undo;
use crate::tools::{Job, Reply};
use crate::clock;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

type Res<T> = Result<T, String>;

const MAX_READ: usize = 12_000;
const MAX_LIST: usize = 100;
/// Ответ `disk.find`, когда ничего нет. По нему `agos-agent` проверяет «готово».
pub const NONE: &str = "Файлов с таким названием нет";
const MAX_FOUND: usize = 30;
/// Столько имён смотрим при поиске: на медленной флешке это несколько секунд.
const MAX_SEEN: usize = 100_000;
/// Копий для отмены хватает на недавнее, старые уходят сами.
const MAX_KEPT: usize = 200;
/// Больше ИИ не перепишет, а отмена таких файлов заняла бы весь диск.
const MAX_OLD: u64 = 50 << 20;

pub struct Disk {
    pub home: PathBuf,
}

/// Путь без «.» и «..»: ссылки разбирает уже система.
fn flat(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} Б"),
        1024..1_048_576 => format!("{} КБ", n / 1024),
        1_048_576..1_073_741_824 => format!("{} МБ", n >> 20),
        _ => format!("{:.1} ГБ", n as f64 / 1_073_741_824.0).replace('.', ","),
    }
}

/// Системные ошибки по-русски, остальное как есть.
fn odd(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "такого файла или папки нет".into(),
        std::io::ErrorKind::PermissionDenied => "нет прав, нужна системная команда".into(),
        std::io::ErrorKind::ReadOnlyFilesystem => "это место только для чтения".into(),
        std::io::ErrorKind::StorageFull => "на диске нет места".into(),
        _ => e.to_string(),
    }
}

impl Disk {
    pub fn work(&self) -> PathBuf {
        self.home.join("ИИ")
    }

    /// Как путь назвал ИИ: полный, от `~`, от домашней папки или просто имя. Просто имя живёт в папке «ИИ».
    fn resolve(&self, said: &str) -> Res<PathBuf> {
        let said = said.trim().trim_matches(['«', '»', '"', '\'', '`']);
        if said.is_empty() {
            return Ok(self.home.clone());
        }
        if said.len() > 2000 || said.chars().any(|c| hidden(c) || c == '\n') {
            return Err("Непонятный путь".into());
        }
        if let Some(rest) = said.strip_prefix('~') {
            return Ok(flat(&self.home.join(rest.trim_start_matches('/'))));
        }
        if said.starts_with('/') {
            return Ok(flat(Path::new(said)));
        }
        let (work, home) = (flat(&self.work().join(said)), flat(&self.home.join(said)));
        let first = Path::new(said).components().next().is_some_and(|c| self.home.join(c).is_dir() && Path::new(said).components().count() > 1);
        Ok(if work.exists() || !home.exists() && !first { work } else { home })
    }

    /// Для человека домашняя папка это «~».
    fn show(&self, path: &Path) -> String {
        path.strip_prefix(&self.home).map_or_else(|_| path.display().to_string(), |r| if r.as_os_str().is_empty() { "~".into() } else { format!("~/{}", r.display()) })
    }

    /// Куда на самом деле попадёт запись: по ссылке можно уйти в другое место.
    fn real(&self, path: &Path) -> Res<PathBuf> {
        if let Ok(p) = path.canonicalize() {
            return Ok(p);
        }
        let mut up = path;
        while let Some(parent) = up.parent() {
            if let Ok(p) = parent.canonicalize() {
                return path.strip_prefix(parent).map(|rest| p.join(rest)).map_err(|e| e.to_string());
            }
            up = parent;
        }
        Err("Непонятный путь".into())
    }

    /// Внутри домашней папки, но не она сама. Второе значение: есть ли в пути скрытое имя.
    fn mine(&self, path: &Path) -> Res<bool> {
        let home = self.home.canonicalize().unwrap_or_else(|_| self.home.clone());
        let real = self.real(path)?;
        let inside = real.strip_prefix(&home).map_err(|_| "Это вне домашней папки, нужна системная команда")?;
        if inside.as_os_str().is_empty() {
            return Err("Домашнюю папку целиком трогать нельзя".into());
        }
        Ok(inside.components().chain(path.strip_prefix(&self.home).unwrap_or(Path::new("")).components()).any(|c| c.as_os_str().to_string_lossy().starts_with('.')))
    }

    /// Где лежат правила и навыки агентов: папка `~/.agents` и всё, куда из неё ведут ссылки.
    pub fn rules(&self) -> Vec<PathBuf> {
        let shared = self.home.join(".agents");
        let skills = shared.join("skills");
        let inner = fs::read_dir(&skills).into_iter().flatten().flatten().flat_map(|d| [d.path(), d.path().join("SKILL.md")]);
        let named: Vec<PathBuf> = [shared.clone(), shared.join("AGENTS.md"), skills.clone()].into_iter().chain(inner).collect();
        let real = named.iter().filter_map(|p| p.canonicalize().ok());
        let mut all: Vec<PathBuf> = real.chain([flat(&shared)]).collect();
        all.sort();
        all.dedup();
        all
    }

    /// Заденет ли запись правила. `whole`: папку переносят или убирают, и правила могут лежать внутри неё.
    fn touches_rules(&self, path: &Path, whole: bool) -> bool {
        let real = self.real(path).unwrap_or_else(|_| path.into());
        self.rules().iter().any(|r| [path, &real].iter().any(|p| p.starts_with(r) || whole && r.starts_with(p)))
    }

    /// Каким инструментом записывается этот файл.
    fn writes(&self, path: &Path, said: &str) -> Res<&'static str> {
        let secret = self.mine(path)?;
        Ok(match () {
            () if self.touches_rules(path, false) => "disk.write_rules",
            () if secret => "disk.write_hidden",
            () if said == "disk.append" => "disk.append",
            () => "disk.write",
        })
    }

    pub fn prepare(&self, job: &Job) -> Res<Reply> {
        let ready = |tool: &str, object: String, text: String, details: String, reversible| Ok(Reply::Ready { job: Job { tool: tool.into(), object, text }, details, reversible });
        let same_tool = |object, details, reversible| ready(&job.tool, object, job.text.clone(), details, reversible);
        match job.tool.as_str() {
            "disk.list" | "disk.read" => same_tool(self.resolve(&job.object)?.to_string_lossy().into_owned(), String::new(), false),
            "disk.find" => {
                if plain(&job.object).is_empty() {
                    return Err("Непонятно, что искать".into());
                }
                same_tool(job.object.trim().into(), String::new(), false)
            }
            "disk.write" | "disk.append" | "disk.write_hidden" | "disk.write_rules" => {
                let path = self.resolve(&job.object)?;
                if path.is_dir() {
                    return Err(format!("{} это папка, нужно имя файла", self.show(&path)));
                }
                if job.text.is_empty() {
                    return Err("Записывать нечего: текст пуст".into());
                }
                let tool = self.writes(&path, &job.tool)?;
                let what = match (path.exists(), job.tool == "disk.append") {
                    (false, _) => "Новый файл",
                    (_, true) => "Дописать в",
                    (_, false) => "Заменить содержимое",
                };
                // Настройки программ запускаются сами: о них спрашивают. Дописать туда можно, только переписав.
                if !["disk.write", "disk.append"].contains(&tool) && job.tool == "disk.append" && path.exists() {
                    return Err("Файл настроек можно только записать целиком".into());
                }
                ready(tool, path.to_string_lossy().into_owned(), job.text.clone(), format!("{what} {}", self.show(&path)), true)
            }
            "disk.rename" => {
                let (from, mut to) = (self.resolve(&job.object)?, self.resolve(&job.text)?);
                let name = from.file_name().ok_or("Непонятный путь")?;
                if fs::symlink_metadata(&from).is_err() {
                    return Err(format!("{} не найден", self.show(&from)));
                }
                // Одно новое имя без папок: файл остаётся, где был.
                if !job.text.contains('/') && !to.is_dir() {
                    to = from.with_file_name(job.text.trim().trim_matches(['«', '»', '"', '\'', '`']));
                }
                if to.is_dir() {
                    to = to.join(name);
                }
                if self.mine(&from)? || self.mine(&to)? || self.touches_rules(&from, true) || self.touches_rules(&to, false) {
                    return Err("Скрытые файлы переносит только команда".into());
                }
                if fs::symlink_metadata(&to).is_ok() {
                    return Err(format!("{} уже есть", self.show(&to)));
                }
                let details = format!("{} станет {}", self.show(&from), self.show(&to));
                ready(&job.tool, from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned(), details, true)
            }
            "disk.trash" | "disk.trash_rules" => {
                let path = self.resolve(&job.object)?;
                if fs::symlink_metadata(&path).is_err() {
                    return Err(format!("{} не найден", self.show(&path)));
                }
                self.mine(&path)?;
                let tool = if self.touches_rules(&path, true) { "disk.trash_rules" } else { "disk.trash" };
                ready(tool, path.to_string_lossy().into_owned(), job.text.clone(), format!("Убрать в корзину {}", self.show(&path)), true)
            }
            _ => Err("Этого AgOS пока не умеет".into()),
        }
    }

    pub fn run(&self, job: &Job) -> Res<Reply> {
        let done = |said: String, undo: Option<String>| Ok(Reply::Done { said, undo: undo.map(|object| Undo { tool: "disk.restore".into(), object }) });
        let path = PathBuf::from(&job.object);
        match job.tool.as_str() {
            "disk.list" => done(self.list(&path)?, None),
            "disk.read" => done(self.read(&path)?, None),
            "disk.find" => done(self.find(&job.object), None),
            "disk.write" | "disk.append" | "disk.write_hidden" | "disk.write_rules" => {
                // Между вопросом и ответом файл могли подменить ссылкой.
                if self.writes(&path, &job.tool)? != job.tool {
                    return Err("Место файла изменилось, попробуйте снова".into());
                }
                let new = !path.exists();
                let kept = if new { String::new() } else { self.keep(&path)? };
                self.write(&path, &job.text, job.tool == "disk.append").map_err(|e| format!("Файл не записан: {}", odd(&e)))?;
                done(format!("{} {}", if new { "Создан файл" } else { "Изменён файл" }, self.show(&path)), Some(format!("put\t{}\t{kept}", job.object)))
            }
            "disk.rename" => {
                let to = PathBuf::from(&job.text);
                fs::create_dir_all(to.parent().ok_or("Непонятный путь")?).map_err(|e| odd(&e))?;
                go(&path, &to)?;
                done(format!("Теперь это {}", self.show(&to)), Some(format!("move\t{}\t{}", job.object, job.text)))
            }
            "disk.trash" | "disk.trash_rules" => {
                if job.tool != "disk.trash_rules" && self.touches_rules(&path, true) {
                    return Err("Место файла изменилось, попробуйте снова".into());
                }
                let to = self.trash(&path)?;
                done(format!("В корзине: {}", self.show(&path)), Some(format!("trash\t{}\t{to}", job.object)))
            }
            // Человек мог успеть дополнить файл, поэтому нынешнее содержимое уходит в корзину, а не стирается.
            "disk.restore" => {
                let [how, was, other] = job.object.splitn(3, '\t').collect::<Vec<_>>()[..] else { return Err("Неверное задание".into()) };
                let was = Path::new(was);
                match how {
                    "put" => {
                        self.trash(was)?;
                        if !other.is_empty() {
                            fs::copy(self.kept().join(other), was).map_err(|e| odd(&e))?;
                        }
                    }
                    "move" => go(Path::new(other), was)?,
                    "trash" => {
                        let bin = self.home.join(".local/share/Trash");
                        go(&bin.join("files").join(other), was)?;
                        let _ = fs::remove_file(bin.join("info").join(format!("{other}.trashinfo")));
                    }
                    _ => return Err("Неверное задание".into()),
                }
                done(format!("Возвращено как было: {}", self.show(was)), None)
            }
            _ => Err("Этого AgOS пока не умеет".into()),
        }
    }

    fn list(&self, path: &Path) -> Res<String> {
        let mut all: Vec<(bool, String, u64)> = vec![];
        let mut secret = 0;
        for d in fs::read_dir(path).map_err(|e| format!("{}: {}", self.show(path), odd(&e)))?.flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                secret += 1;
                continue;
            }
            let meta = fs::metadata(d.path()).ok();
            all.push((!meta.as_ref().is_some_and(|m| m.is_dir()), name, meta.map_or(0, |m| m.len())));
        }
        all.sort();
        let mut out = format!("Папка {}, внутри {}", self.show(path), all.len());
        for (file, name, len) in all.iter().take(MAX_LIST) {
            out += &if *file { format!("\n{name}, {}", size(*len)) } else { format!("\n{name}/") };
        }
        if all.len() > MAX_LIST {
            out += &format!("\n… и ещё {}", all.len() - MAX_LIST);
        }
        if secret > 0 {
            out += &format!("\nСкрытых: {secret}");
        }
        Ok(out)
    }

    fn read(&self, path: &Path) -> Res<String> {
        let odd = |e: std::io::Error| format!("{}: {}", self.show(path), odd(&e));
        let meta = fs::metadata(path).map_err(odd)?;
        if meta.is_dir() {
            return self.list(path);
        }
        // Канал или устройство чтением могли бы повесить службу.
        if !meta.is_file() {
            return Err(format!("{} это не обычный файл", self.show(path)));
        }
        let mut bytes = vec![];
        fs::File::open(path).map_err(odd)?.take(MAX_READ as u64 * 4).read_to_end(&mut bytes).map_err(odd)?;
        if bytes.contains(&0) {
            return Err(format!("{} не текст, а {}. Прочитать его может команда", self.show(path), size(meta.len())));
        }
        let text = String::from_utf8_lossy(&bytes);
        let shown: String = text.chars().filter(|c| !hidden(*c)).take(MAX_READ).collect();
        let more = if shown.len() < text.len() || meta.len() > bytes.len() as u64 { format!("\n… дальше обрезано, весь файл {}", size(meta.len())) } else { String::new() };
        Ok(format!("{}:\n{shown}{more}", self.show(path)))
    }

    /// По именам: все слова просьбы должны встретиться в пути, новое сначала.
    fn find(&self, words: &str) -> String {
        let words = plain(words);
        let (mut found, mut seen, mut dirs) = (vec![], 0, vec![(self.home.clone(), vec![])]);
        while let Some((dir, names)) = dirs.pop() {
            for d in fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = d.file_name().to_string_lossy().into_owned();
                seen += 1;
                if name.starts_with('.') || seen > MAX_SEEN {
                    continue;
                }
                let own = plain(&name);
                let hit = |all: &[String], w: &String| all.iter().any(|n| same(n, w) || w.chars().count() > 2 && n.contains(w.as_str()));
                // Хотя бы одно слово в самом имени: иначе нашлось бы всё содержимое подходящей папки.
                if words.iter().any(|w| hit(&own, w)) && words.iter().all(|w| hit(&own, w) || hit(&names, w)) {
                    let at = d.metadata().and_then(|m| m.modified()).ok();
                    found.push((at, d.path()));
                }
                if d.file_type().is_ok_and(|t| t.is_dir()) {
                    dirs.push((d.path(), names.iter().cloned().chain(own).collect()));
                }
            }
        }
        found.sort_by(|a, b| b.cmp(a));
        if found.is_empty() {
            return NONE.into();
        }
        let more = if found.len() > MAX_FOUND { format!("\n… и ещё {}", found.len() - MAX_FOUND) } else { String::new() };
        found.iter().take(MAX_FOUND).map(|f| self.show(&f.1)).collect::<Vec<_>>().join("\n") + &more
    }

    fn write(&self, path: &Path, text: &str, add: bool) -> std::io::Result<()> {
        fs::create_dir_all(path.parent().unwrap_or(&self.home))?;
        if add {
            let mut old = fs::read(path).unwrap_or_default();
            if !old.is_empty() && !old.ends_with(b"\n") {
                old.push(b'\n');
            }
            old.extend_from_slice(text.as_bytes());
            return self.put(path, &old);
        }
        self.put(path, text.as_bytes())
    }

    /// Рядом и переименовать: после сбоя питания остаётся старый или новый файл целиком.
    fn put(&self, path: &Path, body: &[u8]) -> std::io::Result<()> {
        let path = path.canonicalize().unwrap_or_else(|_| path.into());
        let mode = fs::metadata(&path).map_or(0o644, |m| m.permissions().mode() & 0o777);
        let new = path.with_file_name(format!(".agos-{}", unique()));
        let mut f = OpenOptions::new().write(true).create_new(true).open(&new)?;
        let end = body.ends_with(b"\n");
        let wrote = f.write_all(body).and_then(|()| if end { Ok(()) } else { f.write_all(b"\n") }).and_then(|()| f.set_permissions(fs::Permissions::from_mode(mode))).and_then(|()| f.sync_all()).and_then(|()| fs::rename(&new, &path));
        if wrote.is_err() {
            let _ = fs::remove_file(&new);
        }
        wrote
    }

    fn kept(&self) -> PathBuf {
        self.home.join(".local/share/agos/undo")
    }

    fn keep(&self, path: &Path) -> Res<String> {
        if fs::metadata(path).map_err(|e| odd(&e))?.len() > MAX_OLD {
            return Err("Файл слишком большой, чтобы его переписывать".into());
        }
        let (dir, name) = (self.kept(), unique());
        fs::create_dir_all(&dir).and_then(|()| fs::copy(path, dir.join(&name))).map_err(|e| format!("Прежний файл не сохранить, поэтому ничего не сделано: {}", odd(&e)))?;
        let mut all: Vec<_> = fs::read_dir(&dir).into_iter().flatten().flatten().map(|d| d.path()).collect();
        all.sort();
        for old in all.iter().take(all.len().saturating_sub(MAX_KEPT)) {
            let _ = fs::remove_file(old);
        }
        Ok(name)
    }

    /// Обычная корзина рабочих столов Linux: «Файлы» её показывают и умеют возвращать.
    fn trash(&self, path: &Path) -> Res<String> {
        let bin = self.home.join(".local/share/Trash");
        let (files, info) = (bin.join("files"), bin.join("info"));
        fs::create_dir_all(&files).and_then(|()| fs::create_dir_all(&info)).map_err(|e| odd(&e))?;
        let name = path.file_name().ok_or("Непонятный путь")?.to_string_lossy().into_owned();
        let free = std::iter::once(name.clone()).chain((2..).map(|n| format!("{n} {name}"))).find(|n| fs::symlink_metadata(files.join(n)).is_err()).unwrap_or(name);
        let code = |p: &Path| p.to_string_lossy().bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
        let note = info.join(format!("{free}.trashinfo"));
        fs::write(&note, format!("[Trash Info]\nPath={}\nDeletionDate={}\n", code(path), clock::iso(clock::now()))).map_err(|e| odd(&e))?;
        if let Err(e) = go(path, &files.join(&free)) {
            let _ = fs::remove_file(note);
            return Err(e);
        }
        Ok(free)
    }
}

fn unique() -> String {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()).to_string()
}

/// Переносит, только если на новом месте пусто.
fn go(from: &Path, to: &Path) -> Res<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err("На этом месте уже есть другой файл".into());
    }
    fs::rename(from, to).map_err(|e| format!("Не перенесено: {}", odd(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(name: &str) -> Disk {
        let home = std::env::temp_dir().join(format!("agos-disk-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        for d in ["Документы/Отчёты", "ИИ", ".config"] {
            fs::create_dir_all(home.join(d)).unwrap();
        }
        fs::write(home.join("Документы/план.txt"), "раз\nдва\n").unwrap();
        fs::write(home.join("Документы/Отчёты/Итоги 2026.txt"), "итоги").unwrap();
        fs::write(home.join(".config/app"), "x=1\n").unwrap();
        Disk { home }
    }
    fn job(tool: &str, object: &str, text: &str) -> Job {
        Job { tool: tool.into(), object: object.into(), text: text.into() }
    }
    fn act(d: &Disk, tool: &str, object: &str, text: &str) -> Res<(String, String, Option<Undo>)> {
        let Reply::Ready { job, .. } = d.prepare(&job(tool, object, text))? else { panic!() };
        let Reply::Done { said, undo } = d.run(&job)? else { panic!() };
        Ok((job.tool, said, undo))
    }
    fn back(d: &Disk, undo: Option<Undo>) {
        let u = undo.unwrap();
        d.run(&Job { tool: u.tool, object: u.object, text: String::new() }).unwrap();
    }

    #[test]
    fn looks_around() {
        let d = disk("look");
        let read = |tool, object: &str| act(&d, tool, object, "").map(|r| r.1);
        assert_eq!(read("disk.list", "").unwrap(), "Папка ~, внутри 2\nДокументы/\nИИ/\nСкрытых: 1");
        assert_eq!(read("disk.list", "Документы").unwrap(), "Папка ~/Документы, внутри 2\nОтчёты/\nплан.txt, 14 Б");
        for path in ["Документы/план.txt", "~/Документы/план.txt", "«Документы/../Документы/план.txt»"] {
            assert_eq!(read("disk.read", path).unwrap(), "~/Документы/план.txt:\nраз\nдва\n");
        }
        assert_eq!(read("disk.find", "отчёты итоги").unwrap(), "~/Документы/Отчёты/Итоги 2026.txt");
        assert_eq!(read("disk.find", "итог").unwrap(), "~/Документы/Отчёты/Итоги 2026.txt");
        assert_eq!(read("disk.find", "паспорт").unwrap(), "Файлов с таким названием нет");
        assert!(read("disk.read", "нет.txt").unwrap_err().contains("нет"));
        assert!(read("disk.read", "/dev/zero").is_err());
        fs::write(d.home.join("ИИ/a.bin"), [0, 1]).unwrap();
        assert!(read("disk.read", "a.bin").unwrap_err().contains("не текст"));
        fs::write(d.home.join("ИИ/long"), "я".repeat(MAX_READ * 5)).unwrap();
        assert!(read("disk.read", "long").unwrap().contains("обрезано"));
    }

    #[test]
    fn every_change_can_be_undone() {
        let d = disk("undo");
        let plan = d.home.join("Документы/план.txt");
        let text = |p: &Path| fs::read_to_string(p).unwrap();
        let (_, said, undo) = act(&d, "disk.write", "Документы/план.txt", "три").unwrap();
        assert_eq!((said.as_str(), text(&plan).as_str()), ("Изменён файл ~/Документы/план.txt", "три\n"));
        back(&d, undo);
        assert_eq!(text(&plan), "раз\nдва\n");
        let (_, _, undo) = act(&d, "disk.append", "Документы/план.txt", "три").unwrap();
        assert_eq!(text(&plan), "раз\nдва\nтри\n");
        back(&d, undo);
        // Просто имя создаётся в папке «ИИ», после отмены файл лежит в корзине.
        let (_, said, undo) = act(&d, "disk.write", "hello.py", "print(1)\n").unwrap();
        assert_eq!(said, "Создан файл ~/ИИ/hello.py");
        back(&d, undo);
        assert!(!d.home.join("ИИ/hello.py").exists() && d.home.join(".local/share/Trash/files/hello.py").exists());
        for to in ["Документы/Отчёты", "Документы/Отчёты/план.txt", "~/Новая/план.txt"] {
            let (_, _, undo) = act(&d, "disk.rename", "Документы/план.txt", to).unwrap();
            assert!(!plan.exists());
            back(&d, undo);
            assert!(plan.exists());
        }
        act(&d, "disk.rename", "Документы/план.txt", "дела.txt").unwrap();
        assert!(d.home.join("Документы/дела.txt").exists());
        let (_, _, undo) = act(&d, "disk.trash", "Документы/Отчёты", "").unwrap();
        assert!(!d.home.join("Документы/Отчёты").exists());
        back(&d, undo);
        assert!(d.home.join("Документы/Отчёты/Итоги 2026.txt").exists());
    }

    #[test]
    fn rules_and_skills_have_their_own_tools() {
        let d = disk("rules");
        fs::create_dir_all(d.home.join(".agents/skills")).unwrap();
        fs::create_dir_all(d.home.join("Мои навыки/цены")).unwrap();
        fs::write(d.home.join("Мои навыки/цены/SKILL.md"), "цены в тенге").unwrap();
        std::os::unix::fs::symlink(d.home.join("Мои навыки/цены"), d.home.join(".agents/skills/цены")).unwrap();
        std::os::unix::fs::symlink(d.home.join(".agents"), d.home.join("ИИ/общее")).unwrap();
        let tool = |t: &str, o: &str, text: &str| match d.prepare(&job(t, o, text)) {
            Ok(Reply::Ready { job, .. }) => job.tool,
            Ok(_) => panic!("{t} {o}"),
            Err(e) => e,
        };
        for path in ["~/.agents/AGENTS.md", ".agents/skills/новый/SKILL.md", "общее/AGENTS.md", "Мои навыки/цены/SKILL.md", "~/.agents/../.agents/AGENTS.md"] {
            assert_eq!(tool("disk.write", path, "x"), "disk.write_rules", "{path}");
        }
        assert_eq!(tool("disk.write", "Мои навыки/заметки.txt", "x"), "disk.write");
        // Убрать можно только тем же путём, в том числе папку, внутри которой лежит навык.
        for path in ["~/.agents", ".agents/skills/цены", "Мои навыки", "Мои навыки/цены/SKILL.md"] {
            assert_eq!(tool("disk.trash", path, ""), "disk.trash_rules", "{path}");
        }
        assert_eq!(tool("disk.trash", "Документы/план.txt", ""), "disk.trash");
        assert!(tool("disk.rename", "Мои навыки", "Старые").contains("команда"));
        // Обычным инструментом правила не записать, даже если спрашивали о нём.
        let plain = job("disk.write", &d.home.join(".agents/AGENTS.md").to_string_lossy(), "x");
        assert!(d.run(&plain).is_err() && !d.home.join(".agents/AGENTS.md").exists());
        let (used, _, undo) = act(&d, "disk.write", "~/.agents/AGENTS.md", "коротко").unwrap();
        assert_eq!(used, "disk.write_rules");
        back(&d, undo);
        assert!(!d.home.join(".agents/AGENTS.md").exists());
    }

    #[test]
    fn settings_are_serious_and_the_rest_is_out_of_reach() {
        let d = disk("limits");
        assert_eq!(act(&d, "disk.write", "~/.config/app", "x=2").unwrap().0, "disk.write_hidden");
        // Ссылка на настройки не делает их обычным файлом.
        std::os::unix::fs::symlink(d.home.join(".config"), d.home.join("Обычная")).unwrap();
        assert_eq!(act(&d, "disk.write", "Обычная/new", "x").unwrap().0, "disk.write_hidden");
        std::os::unix::fs::symlink("/etc", d.home.join("etc")).unwrap();
        for (tool, path, text) in [
            ("disk.write", "/etc/agos-test", "x"), ("disk.write", "~/etc/agos-test", "x"), ("disk.write", "~/../../etc/agos-test", "x"),
            ("disk.write", "Документы", "x"), ("disk.write", "a.txt", ""), ("disk.append", "~/.config/app", "x"),
            ("disk.trash", "~", ""), ("disk.trash", "", ""), ("disk.trash", "нет", ""), ("disk.rename", "Документы", "~/.config"), ("disk.rename", "Документы/план.txt", "Документы/Отчёты/../план.txt"),
            ("disk.restore", "put\t/etc/passwd\t", ""), ("disk.find", " ", ""), ("disk.read", "a\u{202e}b", ""),
        ] {
            assert!(act(&d, tool, path, text).is_err(), "{tool} {path}");
        }
        assert_eq!(fs::read_to_string(d.home.join(".config/app")).unwrap(), "x=2\n");
    }
}
