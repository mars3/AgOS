//! Язык надписей экрана: русский, казахский, английский (ADR 0073).
//!
//! Части экрана пишут по-русски, как писали. Перевод накладывается в одном месте, перед отправкой в Quickshell
//! (`link.rs`): строка, целиком совпавшая с русской из таблицы, заменяется. Чего в таблице нет, остаётся как есть:
//! так не портятся названия окон, сетей и ответы ИИ.
//!
//! В шаблоне `{}` это любой текст, `{n}` число. Подставленное переносится в перевод по порядку.

use serde_json::{Map, Value};
use std::sync::atomic::{AtomicU8, Ordering};

pub const CODES: [&str; 3] = ["ru", "kk", "en"];

static NOW: AtomicU8 = AtomicU8::new(0);

/// `true`, если язык поменялся.
pub fn set(code: &str) -> bool {
    let new = CODES.iter().position(|c| *c == code).unwrap_or(0) as u8;
    NOW.swap(new, Ordering::Relaxed) != new
}

fn now() -> usize {
    NOW.load(Ordering::Relaxed) as usize
}

/// Поля, чьи значения уходят обратно программе: имя сети или программы переводить нельзя.
const KEPT: [&str; 6] = ["id", "ssid", "arg", "set", "open", "program"];

pub fn view(value: &Value) -> Value {
    walk(value, now())
}

fn walk(value: &Value, lang: usize) -> Value {
    if lang == 0 {
        return value.clone();
    }
    match value {
        Value::String(s) => Value::String(say(s, lang)),
        Value::Array(all) => Value::Array(all.iter().map(|v| walk(v, lang)).collect()),
        Value::Object(all) => Value::Object(all.iter().map(|(k, v)| (k.clone(), if KEPT.contains(&k.as_str()) { v.clone() } else { walk(v, lang) })).collect()),
        other => other.clone(),
    }
}

/// Одна строка на выбранном языке.
pub fn tr(text: &str) -> String {
    say(text, now())
}

fn say(text: &str, lang: usize) -> String {
    let pick = |w: &(&str, &'static str, &'static str)| if lang == 1 { w.1 } else { w.2 };
    // Латиница и цифры переводить нечего.
    if lang == 0 || !text.chars().any(|c| ('а'..='я').contains(&c) || ('А'..='Я').contains(&c)) {
        return text.into();
    }
    if let Some(w) = WORDS.iter().find(|w| w.0 == text) {
        return pick(w).into();
    }
    for w in WORDS.iter().filter(|w| w.0.contains('{')) {
        if let Some(found) = fit(w.0, text) {
            let mut found = found.into_iter();
            let mut out = String::new();
            let mut rest = pick(w);
            while let Some((before, after)) = rest.split_once('{') {
                out.push_str(before);
                out.push_str(&found.next().map_or_else(String::new, |f| say(f, lang)));
                rest = after.split_once('}').map_or("", |a| a.1);
            }
            out.push_str(rest);
            return out;
        }
    }
    text.into()
}

/// Что в строке стоит на местах `{}` и `{n}`.
fn fit<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let (head, mut pattern) = pattern.split_once('{')?;
    let mut text = text.strip_prefix(head)?;
    let mut found = vec![];
    loop {
        let (kind, after) = pattern.split_once('}')?;
        let (literal, next) = after.split_once('{').map_or((after, None), |(a, b)| (a, Some(b)));
        let end = match next {
            None => text.len().checked_sub(literal.len()).filter(|_| text.ends_with(literal))?,
            Some(_) => text.find(literal)?,
        };
        let part = &text[..end];
        if part.is_empty() || (kind == "n" && !part.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.')) {
            return None;
        }
        found.push(part);
        match next {
            None => return Some(found),
            Some(next) => {
                text = &text[end + literal.len()..];
                pattern = next;
            }
        }
    }
}

/// Слова для надписей, которые стоят прямо в QML: `Core.t("…")`.
pub fn words() -> Value {
    let lang = now();
    let all: Map<String, Value> = if lang == 0 { Map::new() } else { WORDS.iter().map(|w| (w.0.to_string(), Value::String(if lang == 1 { w.1 } else { w.2 }.into()))).collect() };
    Value::Object(all)
}

/// Русский, казахский, английский. Точные строки идут по разделам, шаблоны: более узкий выше.
pub const WORDS: &[(&str, &str, &str)] = &[
    // Общее
    ("Скрыть", "Жасыру", "Hide"),
    ("Стоп", "Тоқта", "Stop"),
    ("Отмена", "Болдырмау", "Cancel"),
    ("Выключить", "Өшіру", "Shut down"),
    ("Перезагрузить", "Қайта қосу", "Restart"),
    ("Заблокировать", "Құлыптау", "Lock"),
    ("Смотреть", "Қарау", "Watch"),
    ("Разобрать", "Талдау", "Investigate"),
    ("Починить", "Жөндеу", "Fix"),
    ("Сообщать", "Хабарлау", "Notify"),
    ("Не сообщать", "Хабарламау", "Don't notify"),
    ("Поставить", "Орнату", "Install"),
    ("Готово", "Дайын", "Done"),
    ("Послушать", "Тыңдау", "Listen"),
    ("Понятно", "Түсінікті", "Got it"),
    ("Очистить", "Тазалау", "Clear"),
    ("Спросить", "Сұрау", "Ask"),
    ("Подключить", "Қосу", "Connect"),
    ("Показать", "Көрсету", "Show"),
    ("Оставить", "Қалдыру", "Keep"),
    ("Вернуть", "Қайтару", "Revert"),
    ("включён", "қосулы", "on"),
    ("выключен", "өшірулі", "off"),
    ("включена", "қосулы", "on"),
    ("выключена", "өшірулі", "off"),
    // Названия программ
    ("Текст", "Мәтін", "Text"),
    ("Офис", "Кеңсе", "Office"),
    ("Видео и музыка", "Бейне мен музыка", "Video & Music"),
    ("Браузер", "Браузер", "Browser"),
    ("Настройки", "Баптаулар", "Settings"),
    ("Агенты", "Агенттер", "Agents"),
    ("ИИ в своём окне", "ЖИ өз терезесінде", "AI in its own window"),
    ("Файлы", "Файлдар", "Files"),
    ("Программы", "Бағдарламалар", "Programs"),
    ("Терминал", "Терминал", "Terminal"),
    // Описания плиток (Comment из .desktop)
    ("Заметки и текстовые файлы", "Жазбалар мен мәтіндік файлдар", "Notes and text files"),
    ("Документы, таблицы и презентации с помощником", "Көмекшісі бар құжаттар, кестелер мен таныстырылымдар", "Documents, sheets and slides with an assistant"),
    ("Открывается из «Файлов»", "«Файлдар» ішінен ашылады", "Opens from “Files”"),
    ("Сайты, почта, видео и карты", "Сайттар, пошта, бейне және карталар", "Web, mail, video and maps"),
    ("Экран, язык, звук, время", "Экран, тіл, дыбыс, уақыт", "Display, language, sound, time"),
    ("Спросить сразу несколько ИИ", "Бірнеше ЖИ-ден бірден сұрау", "Ask several AIs at once"),
    ("Документы, загрузки и корзина", "Құжаттар, жүктеулер және себет", "Documents, downloads and trash"),
    ("Найти, поставить, удалить", "Табу, орнату, жою", "Find, install, remove"),
    ("Команды и полный доступ к системе", "Командалар және жүйеге толық қатынас", "Commands and full access to the system"),
    // Полоса
    ("Сбой: {}", "Ақау: {}", "Crash: {}"),
    ("Настройте ИИ", "ЖИ-ді баптаңыз", "Set up AI"),
    ("Нет сети", "Желі жоқ", "No network"),
    ("ИИ в своём окне: {}", "ЖИ өз терезесінде: {}", "AI in its own window: {}"),
    // Сеть
    ("Сеть", "Желі", "Network"),
    ("Включить Wi‑Fi", "Wi‑Fi қосу", "Turn Wi‑Fi on"),
    ("Пароль сети", "Желі құпиясөзі", "Network password"),
    ("Подключаюсь, это до 40 секунд", "Қосылып жатырмын, 40 секундқа дейін", "Connecting, up to 40 seconds"),
    ("Не меньше 8 знаков. Раскладка: Alt+Shift", "Кемінде 8 таңба. Пернетақта тілі: Alt+Shift", "At least 8 characters. Layout: Alt+Shift"),
    ("Служба сети не отвечает", "Желі қызметі жауап бермейді", "The network service is not responding"),
    ("Запускаю сеть", "Желіні қосып жатырмын", "Starting the network"),
    ("Подключено по кабелю", "Кабель арқылы қосылды", "Connected by cable"),
    ("Нет подключения", "Байланыс жоқ", "Not connected"),
    ("Включить не получилось. Нажмите клавишу с самолётиком", "Қосылмады. Ұшақ белгісі бар пернені басыңыз", "Could not turn it on. Press the airplane-mode key"),
    ("Адаптер Wi‑Fi не найден. Подключите кабель или раздайте интернет с телефона по USB.", "Wi‑Fi адаптері табылмады. Кабель қосыңыз немесе телефоннан USB арқылы интернет таратыңыз.", "No Wi‑Fi adapter found. Plug in a cable or share the internet from your phone over USB."),
    ("Ищу сети Wi‑Fi", "Wi‑Fi желілерін іздеп жатырмын", "Looking for Wi‑Fi networks"),
    ("подключено", "қосылды", "connected"),
    ("подключаюсь", "қосылып жатырмын", "connecting"),
    ("нужен логин, пока не поддержано", "логин керек, әзірге қолдау жоқ", "needs a login, not supported yet"),
    ("знакомая", "таныс", "saved"),
    ("Служба сети не запущена", "Желі қызметі іске қосылмаған", "The network service is not running"),
    ("Пароль не подошёл. Проверьте раскладку и попробуйте ещё раз", "Құпиясөз сәйкес келмеді. Пернетақта тілін тексеріп, қайталаңыз", "Wrong password. Check the keyboard layout and try again"),
    ("Сеть пропала из виду. Подойдите ближе к роутеру", "Желі көрінбей қалды. Роутерге жақындаңыз", "The network went out of range. Move closer to the router"),
    ("Роутер не ответил. Попробуйте ещё раз", "Роутер жауап бермеді. Қайталап көріңіз", "The router did not answer. Try again"),
    ("Не получилось подключиться. Попробуйте ещё раз", "Қосылу мүмкін болмады. Қайталап көріңіз", "Could not connect. Try again"),
    ("Подключено к «{}»", "«{}» желісіне қосылды", "Connected to “{}”"),
    ("Адрес {}", "Мекенжай {}", "Address {}"),
    // Питание
    ("Выключить компьютер?", "Компьютерді өшіру керек пе?", "Shut down the computer?"),
    ("Перезагрузить компьютер?", "Компьютерді қайта қосу керек пе?", "Restart the computer?"),
    ("Чтобы вернуться в Windows, выньте флешку, когда экран погаснет.", "Windows-қа оралу үшін экран сөнгенде флешканы суырыңыз.", "To return to Windows, remove the USB stick when the screen goes dark."),
    ("Не получилось. Удерживайте кнопку питания 5 секунд.", "Болмады. Қуат түймесін 5 секунд басып тұрыңыз.", "That did not work. Hold the power button for 5 seconds."),
    // Домашний экран
    ("Удерживайте, пока говорите", "Сөйлегенде басып тұрыңыз", "Hold while you speak"),
    ("Не открылось", "Ашылмады", "Did not open"),
    ("Открываю", "Ашып жатырмын", "Opening"),
    ("Открыто", "Ашылды", "Opened"),
    ("Проверяю диски", "Дискілерді тексеріп жатырмын", "Checking disks"),
    ("Других дисков не видно", "Басқа дискілер көрінбейді", "No other disks"),
    ("AgOS работает с флешки.", "AgOS флешкадан жұмыс істеп тұр.", "AgOS is running from the USB stick."),
    ("Ваши диски под защитой", "Дискілеріңіз қорғалған", "Your disks are protected"),
    ("Диск открыт для записи", "Диск жазуға ашық", "A disk is writable"),
    ("AgOS работает с флешки и не может на них писать: {}.", "AgOS флешкадан жұмыс істейді және оларға жаза алмайды: {}.", "AgOS runs from the USB stick and cannot write to them: {}."),
    ("AgOS его не использует, но защита не включилась: {}.", "AgOS оны пайдаланбайды, бірақ қорғаныс қосылмады: {}.", "AgOS does not use it, but write protection did not turn on: {}."),
    ("Микрофон включён. Отпустите, когда закончите", "Микрофон қосулы. Аяқтағанда жіберіңіз", "Microphone on. Release when you finish"),
    ("Микрофон выключен, превращаю речь в текст", "Микрофон өшірулі, сөзді мәтінге айналдырып жатырмын", "Microphone off, turning speech into text"),
    ("Enter отправит вопрос. ИИ на этом компьютере, в интернет уйдёт только то, что нужно искать", "Enter сұрақты жібереді. ЖИ осы компьютерде, интернетке тек іздеу керек нәрсе кетеді", "Enter sends the question. The AI is on this computer; only what needs searching goes online"),
    ("Enter отправит вопрос. ИИ работает на этом компьютере", "Enter сұрақты жібереді. ЖИ осы компьютерде жұмыс істейді", "Enter sends the question. The AI runs on this computer"),
    ("Правый Ctrl: нажать и попросить ИИ, удерживать и диктовать. Речь остаётся здесь", "Оң Ctrl: бассаңыз ЖИ-ден сұрайсыз, ұстап тұрсаңыз жаздырасыз. Сөз осында қалады", "Right Ctrl: tap to ask the AI, hold to dictate. Speech stays here"),
    ("Процессор", "Процессор", "Processor"),
    ("Память", "Жад", "Memory"),
    ("Флешка", "Флешка", "USB stick"),
    ("нагрузка сейчас", "қазіргі жүктеме", "load now"),
    ("Модель", "Модель", "Model"),
    ("Видео", "Бейнекарта", "Graphics"),
    ("Экран рисует", "Экранды салатын", "Rendering on"),
    ("Драйвер", "Драйвер", "Driver"),
    ("Диск системы", "Жүйе дискісі", "System disk"),
    ("Звук", "Дыбыс", "Sound"),
    ("Ядро", "Ядро", "Kernel"),
    ("Компьютер", "Компьютер", "Computer"),
    ("Виртуальная машина", "Виртуалды машина", "Virtual machine"),
    ("Внутренний диск", "Ішкі диск", "Internal disk"),
    ("Флешка или внешний диск, USB 3", "Флешка немесе сыртқы диск, USB 3", "USB stick or external disk, USB 3"),
    ("Флешка или внешний диск, USB 2. В порту USB 3 будет быстрее", "Флешка немесе сыртқы диск, USB 2. USB 3 портында жылдамырақ болады", "USB stick or external disk, USB 2. A USB 3 port would be faster"),
    ("Флешка или внешний диск, USB 2 (медленно)", "Флешка немесе сыртқы диск, USB 2 (баяу)", "USB stick or external disk, USB 2 (slow)"),
    ("Не определена", "Анықталмады", "Unknown"),
    ("Не определён", "Анықталмады", "Unknown"),
    ("Не найдена", "Табылмады", "Not found"),
    ("Не найден", "Табылмады", "Not found"),
    ("Не найден (USB-адаптеры здесь не видны)", "Табылмады (USB адаптерлері мұнда көрінбейді)", "Not found (USB adapters are not listed here)"),
    ("вне образа", "образдан тыс", "outside the image"),
    ("меньше минуты", "бір минуттан аз", "less than a minute"),
    ("Понедельник", "Дүйсенбі", "Monday"),
    ("Вторник", "Сейсенбі", "Tuesday"),
    ("Среда", "Сәрсенбі", "Wednesday"),
    ("Четверг", "Бейсенбі", "Thursday"),
    ("Пятница", "Жұма", "Friday"),
    ("Суббота", "Сенбі", "Saturday"),
    ("Воскресенье", "Жексенбі", "Sunday"),
    ("января", "қаңтар", "January"),
    ("февраля", "ақпан", "February"),
    ("марта", "наурыз", "March"),
    ("апреля", "сәуір", "April"),
    ("мая", "мамыр", "May"),
    ("июня", "маусым", "June"),
    ("июля", "шілде", "July"),
    ("августа", "тамыз", "August"),
    ("сентября", "қыркүйек", "September"),
    ("октября", "қазан", "October"),
    ("ноября", "қараша", "November"),
    ("декабря", "желтоқсан", "December"),
    ("Устройство {}", "Құрылғы {}", "Device {}"),
    ("Видеокарта {}", "Бейнекарта {}", "Graphics card {}"),
    ("{}, работает ({})", "{}, жұмыс істейді ({})", "{}, working ({})"),
    ("{}, нет драйвера", "{}, драйвер жоқ", "{}, no driver"),
    ("Батарея {n}%, от сети", "Батарея {n}%, желіден", "Battery {n}%, plugged in"),
    ("Батарея {n}%", "Батарея {n}%", "Battery {n}%"),
    ("{n}% от сети", "{n}% желіден", "{n}% plugged in"),
    ("Включён {}", "Қосулы: {}", "Up {}"),
    ("{n} ч {n} мин", "{n} сағ {n} мин", "{n} h {n} min"),
    // Строка ИИ
    ("Спросите или продиктуйте", "Сұраңыз немесе айтып жаздырыңыз", "Ask or dictate"),
    ("Слушаю", "Тыңдап тұрмын", "Listening"),
    ("Разбираю", "Талдап жатырмын", "Working it out"),
    ("Говорить", "Сөйлеу", "Talk"),
    ("Ответы:", "Жауаптар:", "Answers:"),
    ("коротко", "қысқа", "short"),
    ("подробно", "толық", "detailed"),
    ("Поиск в интернете:", "Интернеттен іздеу:", "Web search:"),
    ("Озвучка:", "Дыбыстау:", "Speech:"),
    ("Память:", "Есте сақтау:", "Memory:"),
    ("Говорить с ИИ", "ЖИ-мен сөйлесу", "Talk to the AI"),
    ("Найти в интернете", "Интернеттен іздеу", "Search the web"),
    ("Скажите, что сделать: «Открой ютуб», «Прокрути вниз»", "Не істеу керегін айтыңыз (командалар орысша): «Открой ютуб», «Прокрути вниз»", "Say what to do (commands are in Russian): «Открой ютуб», «Прокрути вниз»"),
    ("Превращаю речь в текст", "Сөзді мәтінге айналдырып жатырмын", "Turning speech into text"),
    ("Думаю", "Ойланып жатырмын", "Thinking"),
    ("Говорю", "Айтып жатырмын", "Speaking"),
    ("Отвечаю", "Жауап беріп жатырмын", "Answering"),
    ("Ответ", "Жауап", "Answer"),
    ("Не вышло", "Болмады", "Failed"),
    ("Жду вашего ответа", "Жауабыңызды күтіп тұрмын", "Waiting for your answer"),
    ("Диктовка ещё не запустилась. Попробуйте через минуту", "Диктовка әлі іске қосылмады. Бір минуттан кейін көріңіз", "Dictation has not started yet. Try in a minute"),
    ("Диктовка прервалась. Попробуйте ещё раз", "Диктовка үзілді. Қайталап көріңіз", "Dictation was interrupted. Try again"),
    ("Ничего не расслышал. Говорите ближе к микрофону", "Ештеңе естілмеді. Микрофонға жақын сөйлеңіз", "Heard nothing. Speak closer to the microphone"),
    ("Микрофон уже занят", "Микрофон бос емес", "The microphone is busy"),
    ("Микрофон не найден или не отвечает", "Микрофон табылмады немесе жауап бермейді", "Microphone not found or not responding"),
    ("Нет модели распознавания речи", "Сөзді тану моделі жоқ", "No speech recognition model"),
    ("Распознавание ещё не запустилось. Попробуйте через минуту", "Тану әлі іске қосылмады. Бір минуттан кейін көріңіз", "Recognition has not started yet. Try in a minute"),
    ("Не получилось разобрать речь. Попробуйте ещё раз", "Сөзді тану мүмкін болмады. Қайталап көріңіз", "Could not recognise the speech. Try again"),
    ("Ответ оборвался. Попробуйте ещё раз", "Жауап үзіліп қалды. Қайталап көріңіз", "The answer was cut off. Try again"),
    ("Безопасный режим: ИИ и диктовка выключены", "Қауіпсіз режим: ЖИ мен диктовка өшірулі", "Safe mode: AI and dictation are off"),
    ("ИИ готов", "ЖИ дайын", "AI is ready"),
    ("ИИ загружается, это до минуты", "ЖИ жүктеліп жатыр, бір минутқа дейін", "AI is loading, up to a minute"),
    ("Модели ИИ нет в этом образе", "Бұл образда ЖИ моделі жоқ", "This image has no AI model"),
    ("Для ИИ не хватает памяти, нужно от 4 ГБ", "ЖИ-ге жад жетпейді, кемінде 4 ГБ керек", "Not enough memory for AI, 4 GB or more is needed"),
    ("ИИ ещё занят прошлым вопросом. Попробуйте снова", "ЖИ әлі алдыңғы сұрақпен айналысып жатыр. Қайталап көріңіз", "AI is still busy with the previous question. Try again"),
    ("Вопрос слишком длинный", "Сұрақ тым ұзын", "The question is too long"),
    ("ИИ не запустился", "ЖИ іске қосылмады", "AI did not start"),
    ("Модель выключена. Включить: ИИ-агенты, «Локальная модель»", "Модель өшірулі. Қосу: ЖИ агенттері, «Жергілікті модель»", "The model is off. Turn it on: AI agents, “Local model”"),
    // Панель агентов
    ("ИИ-агенты", "ЖИ агенттері", "AI agents"),
    ("Спросить главного", "Бас агенттен сұрау", "Ask the main agent"),
    ("Сделать игру", "Ойын жасау", "Make a game"),
    ("Подключить ИИ", "ЖИ қосу", "Connect an AI"),
    ("Локальная модель", "Жергілікті модель", "Local model"),
    ("Правила и навыки", "Ережелер мен дағдылар", "Rules and skills"),
    ("Компьютеру по силам {}, она умнее", "Компьютер {} моделін көтереді, ол ақылдырақ", "This computer can run {}, which is smarter"),
    ("Не сообщаю о сбоях: {}", "Мына ақаулар туралы хабарламаймын: {}", "Not reporting crashes of: {}"),
    ("Пределы появятся после входа и первого ответа", "Шектер кіргеннен және алғашқы жауаптан кейін пайда болады", "Limits appear after sign-in and the first answer"),
    ("ИИ компьютера", "Компьютердің ЖИ-і", "This computer's AI"),
    ("Звезда: главный агент, его зовёт Super+Shift+Ctrl+A. Деньги за токены видны на сайте сервиса.", "Жұлдыз: бас агент, оны Super+Shift+Ctrl+A шақырады. Токен ақысы қызмет сайтында көрінеді.", "The star marks the main agent, called with Super+Shift+Ctrl+A. Token costs are shown on the service's site."),
    ("Подключите ChatGPT, Claude, Gemini или другой ИИ. Он сможет отвечать, делать файлы и игры, разбирать сбои.", "ChatGPT, Claude, Gemini немесе басқа ЖИ қосыңыз. Ол жауап бере алады, файлдар мен ойындар жасайды, ақауларды талдайды.", "Connect ChatGPT, Claude, Gemini or another AI. It can answer, make files and games, and investigate crashes."),
    ("Служба внешних ИИ не отвечает", "Сыртқы ЖИ қызметі жауап бермейді", "The external AI service is not responding"),
    ("Служба моделей не отвечает", "Модельдер қызметі жауап бермейді", "The model service is not responding"),
    ("Модель выключена", "Модель өшірулі", "The model is off"),
    ("{} на видеокарте, {n} ток/с", "{} бейнекартада, {n} ток/с", "{} on the graphics card, {n} tok/s"),
    ("{}, {n} ток/с", "{}, {n} ток/с", "{}, {n} tok/s"),
    ("{} на видеокарте, без интернета, бесплатно", "{} бейнекартада, интернетсіз, тегін", "{} on the graphics card, offline, free"),
    ("{}, без интернета, бесплатно", "{}, интернетсіз, тегін", "{}, offline, free"),
    ("Токены: {} сегодня, {} за 7 дней", "Токендер: бүгін {}, 7 күнде {}", "Tokens: {} today, {} in 7 days"),
    ("Не записалось: {}", "Жазылмады: {}", "Not saved: {}"),
    (". С включения компьютера: {n}", ". Компьютер қосылғалы: {n}", ". Since power-on: {n}"),
    ("Claude Pro или Max", "Claude Pro немесе Max", "Claude Pro or Max"),
    ("ChatGPT Plus или Pro", "ChatGPT Plus немесе Pro", "ChatGPT Plus or Pro"),
    ("Основной", "Негізгі", "Main"),
    ("предел обновился", "шек жаңарды", "limit has reset"),
    ("5 часов", "5 сағат", "5 hours"),
    ("неделя", "апта", "week"),
    ("Основной {n}", "Негізгі {n}", "Main {n}"),
    ("сброс через {n} мин", "{n} мин кейін жаңарады", "resets in {n} min"),
    ("сброс через {n} ч {n} мин", "{n} сағ {n} мин кейін жаңарады", "resets in {n} h {n} min"),
    ("сброс через {n} д {n} ч", "{n} күн {n} сағ кейін жаңарады", "resets in {n} d {n} h"),
    ("Узнано {} назад, обновится при следующем разговоре", "{} бұрын белгілі болды, келесі әңгімеде жаңарады", "Seen {} ago, updates on the next conversation"),
    // Обучение
    ("Проверяю, стала ли модель лучше", "Модельдің жақсарғанын тексеріп жатырмын", "Checking whether the model got better"),
    ("Модель ещё ничему у вас не училась", "Модель сізден әлі ештеңе үйренген жоқ", "The model has not learned from you yet"),
    ("Выученное выключено, работает прежняя модель", "Үйренгені өшірулі, бұрынғы модель жұмыс істейді", "Learning is off, the original model is in use"),
    ("Несколько минут. Компьютером можно пользоваться", "Бірнеше минут. Компьютерді пайдалана беруге болады", "A few minutes. You can keep using the computer"),
    ("Модель выучила ваши примеры: {n}", "Модель мысалдарыңызды үйренді: {n}", "The model learned your examples: {n}"),
    ("Верных пар {n} из {n}. Пара появляется, когда вы говорите ИИ «верно» после ответа", "Дұрыс жұптар: {n} / {n}. Жауаптан кейін ЖИ-ге «верно» дегенде жұп пайда болады", "Correct pairs: {n} of {n}. A pair appears when you tell the AI «верно» after an answer"),
    ("Верных пар {n}. Обучение начинаете только вы", "Дұрыс жұптар: {n}. Оқытуды тек өзіңіз бастайсыз", "Correct pairs: {n}. Only you start training"),
    // Сбои и будильник
    ("Упала программа {}", "{} бағдарламасы құлады", "{} crashed"),
    ("Почему упала программа {}?", "{} бағдарламасы неге құлады?", "Why did {} crash?"),
    ("Будильник пропущен: компьютер был выключен", "Оятқыш өткізіп алынды: компьютер өшірулі болды", "Alarm missed: the computer was off"),
    ("Будильник", "Оятқыш", "Alarm"),
    ("Через 10 минут", "10 минуттан кейін", "In 10 minutes"),
    // Первый запуск
    ("Добро пожаловать в AgOS", "AgOS-қа қош келдіңіз", "Welcome to AgOS"),
    ("Всё уже настроено. Проверьте и нажмите «Готово» или Enter. Изменить можно потом.", "Бәрі бапталған. Тексеріп, «Дайын» немесе Enter басыңыз. Кейін өзгертуге болады.", "Everything is set up. Check it and press “Done” or Enter. You can change it later."),
    ("ИИ на этом компьютере", "Осы компьютердегі ЖИ", "AI on this computer"),
    ("Для модели в этом компьютере мало памяти.", "Бұл компьютерде модельге жад аз.", "This computer has too little memory for a model."),
    ("Голос", "Дауыс", "Voice"),
    ("Нажмите правый Ctrl и скажите, что нужно. Речь распознаётся на компьютере.", "Оң Ctrl басып, не керегін айтыңыз (орысша немесе ағылшынша). Сөз компьютерде танылады.", "Press the right Ctrl and say what you need. Speech is recognised on the computer."),
    ("Ответы вслух: да", "Дауыстап жауап: иә", "Spoken answers: yes"),
    ("Ответы вслух: нет", "Дауыстап жауап: жоқ", "Spoken answers: no"),
    ("Интернет и облачный ИИ", "Интернет және бұлттық ЖИ", "Internet and cloud AI"),
    ("Облачные ИИ (ChatGPT, Claude и другие) выключены, пока вы их не подключите.", "Бұлттық ЖИ (ChatGPT, Claude және басқалары) сіз қоспайынша өшірулі.", "Cloud AI (ChatGPT, Claude and others) is off until you connect it."),
    ("Поиск в интернете: да", "Интернеттен іздеу: иә", "Web search: yes"),
    ("Поиск в интернете: нет", "Интернеттен іздеу: жоқ", "Web search: no"),
    ("Подключить облачный ИИ", "Бұлттық ЖИ қосу", "Connect cloud AI"),
    ("Всё равно дальше", "Бәрібір жалғастыру", "Continue anyway"),
    ("Без модели", "Модельсіз", "No model"),
    ("Свой ИИ не отвечает. Быстрые команды работают", "Өз ЖИ-і жауап бермейді. Жылдам командалар жұмыс істейді", "The local AI does not answer. Quick commands still work"),
    ("Уже на компьютере, отвечает без интернета", "Компьютерде бар, интернетсіз жауап береді", "Already on the computer, answers offline"),
    ("Умнее встроенной, уже скачана", "Кіріктірілгеннен ақылдырақ, жүктеліп қойған", "Smarter than the built-in one, already downloaded"),
    ("Умнее встроенной. Скачается {}, нужен интернет", "Кіріктірілгеннен ақылдырақ. {} жүктеледі, интернет керек", "Smarter than the built-in one. Downloads {}, needs internet"),
    // Блокировка (сами надписи экрана блокировки лежат в lock.qml)
    ("Блокировка", "Құлыптау", "Screen lock"),
    ("Запирать после простоя", "Әрекетсіздіктен кейін құлыптау", "Lock when idle"),
    ("Пока идёт видео, экран не запирается.", "Бейне ойнап тұрғанда экран құлыпталмайды.", "The screen does not lock while a video plays."),
    ("Никогда", "Ешқашан", "Never"),
    // Настройки
    ("Экран", "Экран", "Display"),
    ("Яркость", "Жарықтық", "Brightness"),
    ("Масштаб", "Масштаб", "Scale"),
    ("Разрешение", "Ажыратымдылық", "Resolution"),
    ("Поворот", "Бұру", "Rotation"),
    ("Второй экран", "Екінші экран", "Second display"),
    ("Справа", "Оң жақта", "Right"),
    ("Слева", "Сол жақта", "Left"),
    ("То же самое", "Көшірме", "Mirror"),
    ("Выключен", "Өшірулі", "Off"),
    ("Включён", "Қосулы", "On"),
    ("Язык", "Тіл", "Language"),
    ("Язык надписей", "Жазулар тілі", "Interface language"),
    ("Окна агентов и программ, ответы ИИ и голосовые команды пока на русском.", "Агенттер мен бағдарламалар терезелері, ЖИ жауаптары мен дауыстық командалар әзірге орысша.", "Agent and program windows, AI answers and voice commands are still in Russian."),
    ("Клавиатура", "Пернетақта", "Keyboard"),
    ("Английская есть всегда.", "Ағылшынша әрқашан бар.", "English is always there."),
    ("Раскладки", "Пернетақта тілдері", "Layouts"),
    ("Переключать", "Ауыстыру", "Switch with"),
    ("Мышь и тачпад", "Тышқан және тачпад", "Mouse and touchpad"),
    ("Прокрутка", "Айналдыру", "Scrolling"),
    ("Как на телефоне", "Телефондағыдай", "Like a phone"),
    ("Как в Windows", "Windows-тағыдай", "Like Windows"),
    ("Касание — щелчок", "Түрту — шерту", "Tap to click"),
    ("Да", "Иә", "Yes"),
    ("Нет", "Жоқ", "No"),
    ("Скорость указателя", "Меңзер жылдамдығы", "Pointer speed"),
    ("Громкость", "Дыбыс деңгейі", "Volume"),
    ("Куда идёт звук", "Дыбыс қайда шығады", "Sound output"),
    ("Сам", "Авто", "Auto"),
    ("Уже открытая программа переключится после перезапуска.", "Ашық тұрған бағдарлама қайта іске қосылғаннан кейін ауысады.", "An open program switches after it is restarted."),
    ("Время", "Уақыт", "Time"),
    ("Часовой пояс", "Уақыт белдеуі", "Time zone"),
    ("Выберите пояс, по которому идут часы в Windows. Другой пояс покажет верное время только с интернетом.", "Windows сағаты жүретін белдеуді таңдаңыз. Басқа белдеу дұрыс уақытты тек интернетпен көрсетеді.", "Pick the zone your Windows clock uses. Another zone shows the right time only with internet."),
    ("Астана, Алматы", "Астана, Алматы", "Astana, Almaty"),
    ("Москва", "Мәскеу", "Moscow"),
    ("Стамбул", "Ыстанбұл", "Istanbul"),
    ("Дубай", "Дубай", "Dubai"),
    ("Берлин", "Берлин", "Berlin"),
    ("Лондон", "Лондон", "London"),
    ("Нью-Йорк", "Нью-Йорк", "New York"),
    ("Токио", "Токио", "Tokyo"),
    ("Настройку не удалось записать на диск", "Баптауды дискіге жазу мүмкін болмады", "Could not save the setting"),
    ("Яркостью этого экрана управлять нельзя", "Бұл экранның жарықтығын басқару мүмкін емес", "This display's brightness cannot be controlled"),
    ("Регулятор громкости не найден", "Дыбыс реттегіші табылмады", "No volume control found"),
    ("Часовой пояс не поменялся", "Уақыт белдеуі өзгермеді", "The time zone did not change"),
    ("Оставить такой экран? Вернётся прежний через {n} с", "Экранды осылай қалдыру керек пе? Бұрынғысы {n} с кейін қайтады", "Keep this display setting? Reverting in {n} s"),
    ("{n}×{n}, {n} Гц", "{n}×{n}, {n} Гц", "{n}×{n}, {n} Hz"),
    // Числа с единицами: самые общие шаблоны, поэтому в конце.
    ("{n} мин", "{n} мин", "{n} min"),
    ("{n} ч", "{n} сағ", "{n} h"),
    ("{n} д", "{n} күн", "{n} d"),
    ("{n} ТБ", "{n} ТБ", "{n} TB"),
    ("{n} ГБ", "{n} ГБ", "{n} GB"),
    ("{n} тыс.", "{n} мың", "{n}K"),
    ("{n} млн", "{n} млн", "{n}M"),
    ("{} из {}", "{} / {}", "{} of {}"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn en(s: &str) -> String {
        say(s, 2)
    }

    #[test]
    fn exact_strings_and_templates() {
        assert_eq!(en("Настройки"), "Settings");
        assert_eq!(say("Настройки", 1), "Баптаулар");
        assert_eq!(en("Батарея 45%, от сети"), "Battery 45%, plugged in");
        assert_eq!(en("7,6 ГБ из 23 ГБ"), "7,6 GB of 23 GB");
        assert_eq!(en("Включён 2 ч 5 мин"), "Up 2 h 5 min");
        assert_eq!(en("Подключено к «Дом»"), "Connected to “Дом”");
        assert_eq!(en("1920×1080, 144 Гц"), "1920×1080, 144 Hz");
        // Чужой текст не трогаем.
        assert_eq!(en("Отчёт за 5 д"), "Отчёт за 5 д");
        assert_eq!(en("Мой дом"), "Мой дом");
    }

    #[test]
    fn names_that_go_back_are_kept() {
        let view = json!({ "rows": [{ "id": "Сеть", "ssid": "Сеть", "name": "Сеть", "set": ["a", "Сеть"] }] });
        assert_eq!(walk(&view, 2), json!({ "rows": [{ "id": "Сеть", "ssid": "Сеть", "name": "Network", "set": ["a", "Сеть"] }] }));
    }

    #[test]
    fn every_word_is_said_once_and_fully() {
        for (i, (ru, kk, en)) in WORDS.iter().enumerate() {
            assert!(!kk.is_empty() && !en.is_empty(), "{ru}");
            assert!(WORDS[..i].iter().all(|w| w.0 != *ru), "дважды: {ru}");
            let holes = |s: &str| s.matches('{').count();
            assert!(holes(ru) == holes(kk) && holes(ru) == holes(en), "места не сходятся: {ru}");
        }
    }

    /// Всё, что стоит в QML как `Core.t("…")`, есть в таблице.
    #[test]
    fn screen_labels_are_in_the_table() {
        let mut seen = 0;
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/qml")).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            for part in text.split("Core.t(\"").skip(1) {
                let word = part.split('"').next().unwrap();
                assert!(WORDS.iter().any(|w| w.0 == word), "нет перевода: {word}");
                seen += 1;
            }
        }
        assert!(seen > 50, "{seen}");
    }
}
