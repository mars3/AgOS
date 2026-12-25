//! Что человек настроил для всех внешних агентов сразу (ADR 0030): общие правила, навыки,
//! главный агент и можно ли им действовать без вопроса. Всё лежит в папке человека,
//! поэтому читают это программы человека, а не служба. Файл общий с экраном.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Правила уходят агенту с каждым вопросом, и за них платят.
pub const MAX_RULES: usize = 8000;
const MAX_SKILL: u64 = 64 * 1024;
const MAX_SKILLS: usize = 40;
/// Навыки самой AgOS.
const SYSTEM_SKILLS: &str = "/usr/share/agos/skills";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Skill {
    pub name: String,
    pub about: String,
    pub text: String,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/home/agos".into(), PathBuf::from)
}

fn settings(name: &str) -> PathBuf {
    home().join(".config/agos").join(name)
}

/// Имя папки общее у многих агентов: `~/.agents`. Агент из песочницы сюда не пишет.
fn shared() -> PathBuf {
    home().join(".agents")
}

/// Рядом и переименовать: после сбоя питания остаётся старый или новый файл.
fn write(path: &Path, text: &str) -> io::Result<()> {
    fs::create_dir_all(path.parent().expect("папка есть"))?;
    let new = path.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(new, path)
}

pub fn rules() -> String {
    let text = fs::read_to_string(shared().join("AGENTS.md")).unwrap_or_default();
    text.trim().chars().take(MAX_RULES).collect()
}

pub fn save_rules(text: &str) -> io::Result<()> {
    write(&shared().join("AGENTS.md"), &format!("{}\n", text.trim()))
}

/// Кого спрашивать, если человек никого не назвал.
pub fn main_agent() -> Option<String> {
    fs::read_to_string(settings("agent")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

pub fn set_main_agent(id: &str) -> io::Result<()> {
    write(&settings("agent"), id)
}

/// Мелкое и команды в своей папке подключённые агенты делают сами: так решил Марс.
pub fn trusted() -> bool {
    !fs::read_to_string(settings("agents-ask")).is_ok_and(|t| t.trim() == "always")
}

pub fn set_trusted(on: bool) -> io::Result<()> {
    write(&settings("agents-ask"), if on { "never" } else { "always" })
}

/// Навыки человека и системы. Одинаковое имя: побеждает навык человека.
pub fn skills() -> Vec<Skill> {
    let system = std::env::var_os("AGOS_SKILLS").map_or_else(|| SYSTEM_SKILLS.into(), PathBuf::from);
    let mut all = read(&shared().join("skills"));
    for s in read(&system) {
        if !all.iter().any(|o| o.name == s.name) {
            all.push(s);
        }
    }
    all.truncate(MAX_SKILLS);
    all
}

fn read(dir: &Path) -> Vec<Skill> {
    let mut all: Vec<Skill> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|d| skill(&d.path())).collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

fn skill(dir: &Path) -> Option<Skill> {
    let name = dir.file_name()?.to_str()?.to_string();
    let file = dir.join("SKILL.md");
    if name.starts_with('.') || fs::metadata(&file).ok()?.len() > MAX_SKILL {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    let about = about(&text)?;
    Some(Skill { name, about, text })
}

/// Поле `description` из заголовка между `---`. Оно бывает и в несколько строк с отступом.
fn about(text: &str) -> Option<String> {
    let head = text.strip_prefix("---\n")?.split("\n---").next()?;
    let mut lines = head.lines().skip_while(|l| !l.starts_with("description:"));
    let first = lines.next()?.strip_prefix("description:")?.trim();
    let mut words: Vec<&str> = if matches!(first, "" | ">" | "|" | ">-" | "|-") { vec![] } else { vec![first.trim_matches(['"', '\''])] };
    words.extend(lines.take_while(|l| l.starts_with([' ', '\t'])).map(str::trim));
    let said: String = words.join(" ").chars().take(600).collect();
    (!said.is_empty()).then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_in_one_line_or_many() {
        assert_eq!(about("---\nname: a\ndescription: Раз два\n---\nтекст").as_deref(), Some("Раз два"));
        assert_eq!(about("---\ndescription: >\n  Раз\n  два\nname: a\n---\n").as_deref(), Some("Раз два"));
        assert_eq!(about("Просто текст\ndescription: нет"), None);
        assert_eq!(about("---\nname: a\n---\ndescription: в тексте"), None);
    }

    #[test]
    fn folder_without_skill_is_skipped() {
        let dir = std::env::temp_dir().join(format!("agos-skills-{}", std::process::id()));
        for (name, text) in [("б", "---\ndescription: Второй\n---\n"), ("а", "---\ndescription: Первый\n---\nКак"), ("плохой", "нет заголовка"), (".скрыт", "---\ndescription: x\n---\n")] {
            fs::create_dir_all(dir.join(name)).unwrap();
            fs::write(dir.join(name).join("SKILL.md"), text).unwrap();
        }
        fs::create_dir_all(dir.join("пустой")).unwrap();
        let all = read(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(all.iter().map(|s| (s.name.as_str(), s.about.as_str())).collect::<Vec<_>>(), [("а", "Первый"), ("б", "Второй")]);
    }

    #[test]
    fn system_skills_are_well_formed() {
        let all = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../agent/skills"));
        assert_eq!(all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["agos", "agos-crash", "agos-game"]);
    }
}
