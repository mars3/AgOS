//! Озвучка ответа. Пока это место для неё: голос ведёт отдельная работа, а полоска (`assist.rs`)
//! уже ждёт конца речи, прежде чем снова открыть микрофон.

/// Звучит, пока существует.
pub struct Speech;

impl Speech {
    /// `None`: озвучки нет или человек её выключил.
    pub fn start() -> Option<Speech> {
        None
    }

    /// Очередной кусок ответа, как пришёл от ИИ.
    pub fn push(&mut self, _piece: &str) {}

    /// Ответ кончился, договорить остаток.
    pub fn finish(&mut self) {}

    pub fn speaking(&self) -> bool {
        false
    }
}
