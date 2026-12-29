//! Реестр инструментов: приложение Б концепции 1.1. Уровень риска берётся только отсюда, не из запроса.

/// Что нужно инструменту, кроме уровня риска.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Nothing,
    /// Право дела на конкретный объект.
    Right,
    /// То же, и объект — путь внутри /home.
    File,
    /// Объект принадлежит делу, от имени которого идёт запрос.
    OwnCase,
    /// Только человек. ИИ и модулю всегда отказ.
    Human,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    pub name: &'static str,
    pub what: &'static str,
    pub level: u8,
    pub need: Need,
    /// Человек должен увидеть сам текст, а не только получателя.
    pub shows_text: bool,
    /// Мелкое дело на самом компьютере: свой ИИ делает его без вопроса (ADR 0029).
    pub small: bool,
}

const fn t(name: &'static str, what: &'static str, level: u8, need: Need) -> Tool {
    Tool { name, what, level, need, shows_text: false, small: false }
}
const fn text(name: &'static str, what: &'static str, level: u8, need: Need) -> Tool {
    Tool { name, what, level, need, shows_text: true, small: false }
}
const fn small(tool: Tool) -> Tool {
    Tool { small: true, ..tool }
}

use Need::*;

pub const TOOLS: &[Tool] = &[
    t("system.info", "Посмотреть состояние системы", 0, Nothing),
    t("system.update.check", "Проверить, есть ли обновление", 0, Nothing),
    t("system.update.install", "Поставить обновление системы", 3, Nothing),
    t("system.reboot", "Перезагрузить устройство", 1, Nothing),
    t("system.safe_mode", "Перезагрузить в безопасный режим", 1, Nothing),
    t("files.list", "Показать файлы в папке", 0, File),
    t("files.read", "Прочитать файл", 0, File),
    t("files.create", "Создать файл", 1, File),
    t("files.move", "Переместить файл", 1, File),
    t("files.delete", "Удалить файл в корзину", 2, File),
    t("network.status", "Посмотреть состояние сети", 0, Nothing),
    t("network.connect", "Подключиться к сети Wi-Fi", 1, Nothing),
    small(t("audio.volume", "Изменить громкость", 1, Nothing)),
    small(t("display.brightness", "Изменить яркость", 1, Nothing)),
    t("calendar.list", "Показать события", 0, Nothing),
    small(t("calendar.create", "Создать событие", 1, Nothing)),
    t("calendar.move", "Перенести событие", 1, Right),
    text("calendar.invite", "Пригласить людей", 2, Right),
    t("contacts.find", "Найти контакт", 0, Nothing),
    t("contacts.update", "Изменить контакт", 1, Right),
    small(text("notes.create", "Создать заметку", 1, Nothing)),
    small(t("reminders.create", "Создать напоминание", 1, Nothing)),
    small(t("alarm.set", "Поставить будильник", 1, Nothing)),
    t("alarm.list", "Посмотреть будильники", 0, Nothing),
    small(t("alarm.cancel", "Убрать будильник", 1, Nothing)),
    // Меняют только то, что видно на экране, как и смена сцены: вопроса не требуют (ADR 0026).
    t("app.open", "Открыть приложение", 0, Nothing),
    t("window.switch", "Переключить окно", 0, Nothing),
    t("window.navigate", "Листать и переходить внутри окна", 0, Nothing),
    t("window.look", "Посмотреть, что можно нажать", 0, Nothing),
    // Ссылка и вкладка. Кнопку инструмент сам поднимает до `window.press`.
    t("window.follow", "Перейти по ссылке", 0, Nothing),
    small(t("window.press", "Нажать кнопку", 1, Nothing)),
    // «Удалить», «Оплатить», «Отправить»: вернуть это AgOS не сможет. Туда поднимает инструмент.
    t("window.press_serious", "Нажать важную кнопку", 2, Nothing),
    // Только добавляет слова человека в поле, которое он видит. Отправить их может лишь кнопка.
    t("window.type", "Ввести текст", 0, Nothing),
    // Правка, буфер обмена, вкладки и поиск внутри программы: то же, что клавиши с Ctrl.
    small(t("window.edit", "Править в открытом приложении", 1, Nothing)),
    small(t("app.close", "Закрыть приложение", 1, Nothing)),
    t("feed.list", "Показать новое в «Потоке»", 0, Nothing),
    t("feed.read_aloud", "Прочитать материал вслух", 0, Nothing),
    t("feed.add_source", "Добавить источник в «Поток»", 1, Nothing),
    small(t("browser.open", "Открыть страницу", 1, Nothing)),
    t("browser.read", "Прочитать страницу", 0, Nothing),
    // Наружу уходят только слова самого человека, и он видит их сразу (ADR 0025).
    t("web.search", "Поискать в интернете", 0, Nothing),
    t("case.create", "Создать дело", 1, Nothing),
    t("case.close", "Закрыть дело и отозвать его права", 1, OwnCase),
    t("module.create", "Создать модуль", 1, OwnCase),
    t("module.update", "Изменить модуль", 1, OwnCase),
    t("scene.switch", "Переключить сцену", 0, Nothing),
    t("journal.read", "Прочитать журнал", 0, Nothing),
    // Отмена без вопроса, только если и само дело было мелким: решает `check`.
    small(t("journal.undo", "Отменить действие из журнала", 1, Nothing)),
    text("cloud.send", "Передать данные облачному ассистенту", 2, Right),
    // Для внешних агентов (ADR 0027). Вывод уходит им в интернет, поэтому уровень 2.
    text("cli.run", "Выполнить команду", 2, Nothing),
    // Claude Code и Codex говорят об этом сами перед каждым делом (ADR 0031). Просить так ИИ не может.
    t("cli.told", "Команда или файл в окне агента", 2, Human),
    text("mcp.call", "Обратиться к серверу MCP", 2, Nothing),
    text("message.send_email", "Отправить письмо", 2, Right),
    t("phone.call", "Позвонить", 2, Right),
    text("phone.sms", "Отправить SMS", 2, Right),
    t("camera.capture", "Сделать снимок", 1, Nothing),
    t("sync.pair", "Связать два устройства", 3, Nothing),
    t("permissions.grant", "Выдать новое право", 3, Human),
    t("security.disable_journal", "Отключить журнал", 4, Human),
];

/// Инструмент по имени во время сборки. Имени нет в списке, значит нет и уровня риска,
/// и программа, которая на него ссылается, не соберётся.
pub const fn known(name: &str) -> &'static Tool {
    let mut i = 0;
    while i < TOOLS.len() {
        if same(TOOLS[i].name.as_bytes(), name.as_bytes()) {
            return &TOOLS[i];
        }
        i += 1;
    }
    panic!("инструмента нет в реестре: у него нет уровня риска");
}

const fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}
