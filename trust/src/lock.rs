//! Заблокирован ли экран. Заблокированный экран прячет вопрос, но служба прав об этом
//! должна знать сама: снять ждущие вопросы и не задавать новые (ADR 0062).

use std::path::Path;

/// Программы блокировки для Wayland. Имя в `/proc` может взять и чужая программа,
/// но этим она только запретит спрашивать, разрешить ничего не сможет.
const LOCKERS: &[&str] = &["agos-lock", "hyprlock", "swaylock", "gtklock", "waylock"];

pub fn locked(proc: &Path) -> bool {
    let all = std::fs::read_dir(proc).into_iter().flatten().flatten();
    all.filter(|p| p.file_name().to_str().is_some_and(|n| n.parse::<u32>().is_ok()))
        .any(|p| std::fs::read_to_string(p.path().join("comm")).is_ok_and(|c| LOCKERS.contains(&c.trim())))
}
