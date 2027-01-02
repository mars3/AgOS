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
    /// Системное дело своего ИИ: одно «да» действует до конца просьбы человека (ADR 0038).
    pub whole: bool,
}

const fn t(name: &'static str, what: &'static str, level: u8, need: Need) -> Tool {
    Tool { name, what, level, need, shows_text: false, small: false, whole: false }
}
const fn text(name: &'static str, what: &'static str, level: u8, need: Need) -> Tool {
    Tool { name, what, level, need, shows_text: true, small: false, whole: false }
}
const fn small(tool: Tool) -> Tool {
    Tool { small: true, ..tool }
}
const fn whole(tool: Tool) -> Tool {
    Tool { whole: true, ..tool }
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
    // Цвета, шрифт, фон, раскладка и виджеты по лекалам (ADR 0065). Кода в них нет, отмена возвращает прежнее.
    t("ui.read", "Посмотреть, что можно менять на экране", 0, Nothing),
    small(t("ui.look", "Изменить вид экрана", 1, Nothing)),
    // Замораживает фоновые программы и возвращает их (ADR 0057). Выполняет `agos-root`.
    small(t("system.focus", "Приглушить фоновые программы", 1, Nothing)),
    // Свой рабочий стол агента (ADR 0054): отдельный композитор и пользователь, экран человека не трогается.
    // Открытие само отправляет адрес в интернет, как `browser.open`.
    small(t("desk.open", "Открыть сайт или приложение на столе агента", 1, Nothing)),
    t("desk.look", "Посмотреть, что можно нажать на столе агента", 0, Nothing),
    t("desk.follow", "Перейти по ссылке на столе агента", 0, Nothing),
    small(t("desk.press", "Нажать кнопку на столе агента", 1, Nothing)),
    // «Отправить» и «Оплатить» уходят наружу с любого стола, поэтому вопрос тот же.
    t("desk.press_serious", "Нажать важную кнопку на столе агента", 2, Nothing),
    t("desk.type", "Ввести текст на столе агента", 0, Nothing),
    small(t("desk.close", "Закрыть стол агента", 1, Nothing)),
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
    // Говорит служба самообучения, когда включает проверенный слой (ADR 0043). Просить так ИИ не может.
    t("model.learned", "Обучение модели", 1, Human),
    // Подключённый ИИ настроил указания или навыки локальной модели (ADR 0070). Только запись.
    t("harness.changed", "Настройка локальной модели", 1, Human),
    text("mcp.call", "Обратиться к серверу MCP", 2, Nothing),
    // Работа своего ИИ на компьютере (ADR 0038). Выполняет `agos-root`: файлы и команды от имени человека,
    // систему от root. Команда `shell.run` заперта: видит всё, пишет только в папку «ИИ», сети нет.
    t("disk.list", "Посмотреть папку", 0, Nothing),
    t("disk.read", "Прочитать файл", 0, Nothing),
    t("disk.find", "Найти файл", 0, Nothing),
    small(text("disk.write", "Записать файл", 1, Nothing)),
    small(text("disk.append", "Дописать в файл", 1, Nothing)),
    small(t("disk.rename", "Переименовать или перенести файл", 1, Nothing)),
    // Сюда просьбу поднимает `agos-root`: скрытые файлы это настройки программ.
    whole(text("disk.write_hidden", "Изменить файл настроек", 2, Nothing)),
    whole(t("disk.trash", "Убрать файл в корзину", 2, Nothing)),
    // Правила и навыки агентов (`~/.agents`, ADR 0052). Сюда просьбу поднимает `agos-root`. Без `whole`:
    // прежнее «да» на другое дело этого не разрешает, иначе ИИ переписал бы себе правила молча.
    text("disk.write_rules", "Изменить правила или навыки агентов", 2, Nothing),
    t("disk.trash_rules", "Убрать правила или навыки агентов в корзину", 2, Nothing),
    // Только отмена того, что выше.
    t("disk.restore", "Вернуть файл как был", 1, Nothing),
    small(text("shell.run", "Выполнить команду в папке «ИИ»", 1, Nothing)),
    whole(text("shell.change", "Выполнить команду с вашими файлами", 2, Nothing)),
    whole(text("system.run", "Выполнить системную команду", 3, Nothing)),
    // Ядро (ADR 0073). Чтение своему ИИ без вопроса, подключённому после того же «да», что и root.
    small(t("kernel.read", "Посмотреть ядро: сведения, журнал, настройки, модули", 1, Nothing)),
    whole(text("kernel.change", "Изменить настройку или модуль ядра", 3, Nothing)),
    whole(t("kernel.build", "Собрать своё ядро", 3, Nothing)),
    t("system.specs", "Посмотреть, из чего состоит компьютер", 0, Nothing),
    // Разбор сбоев (ADR 0042): записи системы читает код, наружу они не уходят. Чинить только с разрешения.
    t("log.read", "Прочитать записи о сбоях", 0, Nothing),
    whole(t("system.repair", "Починить Wi‑Fi или браузер", 2, Nothing)),
    // Доктор (ADR 0061): смотрит без вопроса, чинит только после «да».
    t("system.doctor.check", "Проверить всю систему", 0, Nothing),
    t("system.doctor.sound", "Включить звук", 1, Nothing),
    whole(t("system.doctor.services", "Запустить остановленные службы", 2, Nothing)),
    t("program.find", "Найти программу для установки", 0, Nothing),
    whole(t("program.install", "Установить программу", 3, Nothing)),
    whole(t("program.remove", "Удалить программу", 3, Nothing)),
    // Сайт как отдельное приложение (ADR 0046). Убрать значит стереть и сохранённый вход.
    small(t("site.add", "Сделать сайт приложением", 1, Nothing)),
    whole(t("site.remove", "Удалить приложение сайта", 2, Nothing)),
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
