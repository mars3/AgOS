//! Страница локальной модели: какая работает, какая подходит этому компьютеру, скачать и включить.

use crate::{blocking, thin};
use agos_shell::learn;
use agos_shell::local::{self, Ask, BUILT_IN, NONE, Model, View, gb};
use agos_shell::ui::{BIG, BODY, Look, SMALL, icon, label, press, small, title};
use agos_shell::ui::paint;
use iced::widget::{column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Padding, Task, border};

/// Столько `agos-models` оставляет на диске под всё остальное.
const SPARE: u64 = 2 << 30;
const IN_MEMORY: &str = "На диске для неё нет места, поэтому модель будет жить в оперативной памяти. После каждого включения компьютер скачает её снова.";

#[derive(Default)]
pub struct Local {
    now: Option<View>,
    trouble: Option<String>,
    /// Нажато «Удалить», ждём второго нажатия.
    removing: Option<String>,
    school: Option<learn::View>,
    /// Нажато «Стереть выученное», ждём второго нажатия.
    erasing: bool,
    /// Открыт список пар.
    listed: bool,
    /// Что вышло из последнего нажатия, если это не ошибка.
    told: &'static str,
}

#[derive(Clone, Debug)]
pub enum Message {
    Back,
    Tick,
    Do(Ask),
    Sure(Option<String>),
    Learn(learn::Ask),
    Erase(bool),
    List(bool),
    Pack,
    Bring,
    Learned { asked: bool, view: Result<learn::View, String> },
    Came { asked: bool, view: Result<View, String> },
}

fn ask(what: Ask) -> Task<Message> {
    let asked = what != Ask::State;
    blocking(move || local::ask(&what)).map(move |view| Message::Came { asked, view })
}

fn study(what: learn::Ask) -> Task<Message> {
    let asked = what != learn::Ask::State;
    blocking(move || learn::ask(&what)).map(move |view| Message::Learned { asked, view })
}

fn look() -> Task<Message> {
    Task::batch([ask(Ask::State), study(learn::Ask::State)])
}

impl Local {
    pub fn new() -> (Local, Task<Message>) {
        (Local::default(), look())
    }

    /// `None`: человек уходит со страницы.
    pub fn update(&mut self, message: Message) -> Option<Task<Message>> {
        match message {
            Message::Back => return None,
            Message::Tick => return Some(look()),
            Message::Do(what) => {
                self.removing = None;
                return Some(ask(what));
            }
            Message::Sure(id) => self.removing = id,
            Message::List(open) => self.listed = open,
            Message::Pack => {
                self.told = learn::PACKED;
                return Some(blocking(|| learn::pack(&learn::folder())).map(|view| Message::Learned { asked: true, view }));
            }
            Message::Bring => {
                self.told = "";
                return Some(blocking(|| learn::bring(&learn::folder().join("layer.gguf"))).map(|view| Message::Learned { asked: true, view }));
            }
            Message::Learn(what) => {
                (self.erasing, self.told) = (false, "");
                return Some(study(what));
            }
            Message::Erase(yes) => self.erasing = yes,
            Message::Learned { asked, view: Ok(mut view) } => {
                // Отказ держится, пока человек не попросит о другом.
                if !asked && let Some(old) = self.school.as_ref().filter(|_| view.trouble.is_empty()) {
                    view.trouble = old.trouble.clone();
                }
                if asked && !view.trouble.is_empty() {
                    self.told = "";
                }
                self.school = Some(view);
            }
            Message::Learned { asked: true, view: Err(why) } => {
                self.told = "";
                if let Some(s) = &mut self.school {
                    s.trouble = why;
                }
            }
            // Службы нет в старом образе и в безопасном режиме: страница работает без этой карточки.
            Message::Learned { view: Err(_), .. } => self.school = None,
            Message::Came { asked, view: Ok(view) } => {
                // Ответ на просьбу держится, пока человек не попросит о другом.
                if asked || !view.trouble.is_empty() {
                    self.trouble = Some(view.trouble.clone()).filter(|t| !t.is_empty());
                }
                self.now = Some(view);
            }
            Message::Came { view: Err(why), .. } => self.trouble = Some(why),
        }
        Some(Task::none())
    }

    pub fn view(&self) -> Element<'_, Message> {
        let back = press(icon("back", 20.0, paint::text()), Look::Row { selected: false }, Some(Message::Back)).padding(12);
        let head = row![back, text("Локальная модель").size(BIG).font(paint::light()).color(paint::text())].spacing(10).align_y(Alignment::Center);
        let mut page = column![head, small("Эта модель отвечает прямо на компьютере. Ей не нужен интернет, и ваши вопросы никуда не уходят.")].spacing(16);
        if let Some(why) = &self.trouble {
            page = page.push(text(why).size(BODY).color(paint::red()));
        }
        let Some(now) = &self.now else { return page.padding(24).into() };
        page = page.push(self.summary(now));
        if let Some(s) = &self.school {
            page = page.push(title("Обучение модели")).push(self.school(s));
        }
        page = page.push(title("Все модели"));
        page = page.push(self.built_in(now));
        page = page.push(self.off(now));
        for m in &now.models {
            page = page.push(self.model(now, m));
        }
        page = page.push(small("Модели Qwen, лицензия Apache 2.0. Они скачиваются с huggingface.co, AgOS сверяет файл с записанной суммой."));
        let page = scrollable(page.max_width(820).padding(Padding::ZERO.right(14))).direction(thin());
        container(page).padding(24).center_x(Length::Fill).height(Length::Fill).into()
    }

    /// Что посоветовать именно этому компьютеру.
    fn summary<'a>(&self, now: &'a View) -> Element<'a, Message> {
        let c = &now.computer;
        let gib = |mb: u64| mb.div_ceil(1024);
        let has = small(format!("В компьютере {} ГБ памяти, ядер процессора: {}, на диске свободно {} ГБ", gib(c.ram_mb), c.cores, c.free_mb / 1024));
        let best = now.models.iter().find(|m| m.id == now.best);
        let words = match best {
            Some(m) if m.id == now.choice => format!("Включена лучшая модель для этого компьютера: {}", m.name),
            Some(m) => format!("Этому компьютеру подойдёт {}", m.name),
            None => format!("Этому компьютеру лучше всего подходит встроенная {BUILT_IN}"),
        };
        let by = if now.running.gpu.is_empty() { "Считает процессор".into() } else { format!("Считает видеокарта {}", now.running.gpu) };
        let mut card = column![text(words).size(BODY).font(paint::medium()).color(paint::text()), has, small(by)].spacing(6);
        if let Some(m) = best.filter(|m| m.id != now.choice && now.loading.is_none()) {
            let button = if now.ready.contains(&m.id) { "Включить".into() } else { format!("Скачать и включить, {}", gb(m.size_bytes)) };
            card = card.push(container(press(text(button).size(BODY).font(paint::medium()), Look::Accent, Some(Message::Do(Ask::Get { id: m.id.clone() })))).padding(Padding::ZERO.top(8)));
            if now.memory.contains(&m.id) && !now.ready.contains(&m.id) {
                card = card.push(small(IN_MEMORY));
            }
        }
        framed(card.into(), true)
    }

    /// Чему модель выучилась у человека и как это вернуть назад.
    fn school<'a>(&self, s: &'a learn::View) -> Element<'a, Message> {
        let mut head = row![container(column![text(learn::headline(s)).size(BODY).font(paint::medium()).color(paint::text()), small(learn::details(s))].spacing(4)).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
        if s.learned_at > 0 && !s.exam {
            head = head.push(button(if s.on { "Выключить" } else { "Включить" }, Some(Message::Learn(learn::Ask::On(!s.on)))));
        }
        let mut card = column![head].spacing(10);
        for line in [s.last.as_str(), self.told].into_iter().filter(|l| !l.is_empty()) {
            card = card.push(small(line));
        }
        if !s.trouble.is_empty() {
            card = card.push(text(&s.trouble).size(SMALL).color(paint::red()));
        }
        let mut buttons = row![].spacing(8);
        if s.exam {
            buttons = buttons.push(button("Остановить", Some(Message::Learn(learn::Ask::Stop))));
        } else if self.erasing {
            buttons = buttons.push(press(label("Стереть всё выученное"), Look::Danger, Some(Message::Learn(learn::Ask::Reset))).padding([10, 16])).push(button("Нет", Some(Message::Erase(false))));
        } else {
            if !s.pairs.is_empty() {
                buttons = buttons.push(button(if self.listed { "Скрыть пары" } else { "Показать пары" }, Some(Message::List(!self.listed))));
            }
            if s.pairs.len() >= s.need {
                buttons = buttons.push(button("Собрать для обучения", Some(Message::Pack))).push(button("Проверить готовый слой", Some(Message::Bring)));
            }
            if s.back {
                buttons = buttons.push(button("Вернуть предыдущий", Some(Message::Learn(learn::Ask::Back))));
            }
            if s.learned_at > 0 {
                buttons = buttons.push(button("Стереть", Some(Message::Erase(true))));
            }
        }
        // Человек видит ровно то, на чём модель будет учиться, и убирает лишнее.
        if self.listed {
            for p in &s.pairs {
                let words = column![text(&p.ask).size(BODY).color(paint::text()), small(if p.check { format!("{}\nТолько для проверки", p.answer) } else { p.answer.clone() })].spacing(2);
                card = card.push(row![container(words).width(Length::Fill), button("Убрать", Some(Message::Learn(learn::Ask::Skip(p.id))))].spacing(12).align_y(Alignment::Center));
            }
        }
        let buttons = buttons.wrap();
        framed(card.push(buttons).into(), s.learned_at > 0)
    }

    fn built_in<'a>(&self, now: &'a View) -> Element<'a, Message> {
        let on = now.choice.is_empty();
        let words = column![text(BUILT_IN).size(BODY).font(paint::medium()).color(paint::text()), small("Есть в самой AgOS. Быстрая, для простых просьб")].spacing(2);
        let right: Element<_> = if on { state(now, "") } else { button("Включить", Some(Message::Do(Ask::Use { id: String::new() }))) };
        framed(row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center).into(), on)
    }

    fn off<'a>(&self, now: &'a View) -> Element<'a, Message> {
        let on = now.choice == NONE;
        let words = column![text("Без модели").size(BODY).font(paint::medium()).color(paint::text()), small("Свой ИИ не отвечает и не занимает память. Быстрые команды работают")].spacing(2);
        let right: Element<_> = if on { small("Выбрано").into() } else { button("Выключить", Some(Message::Do(Ask::Use { id: NONE.into() }))) };
        framed(row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center).into(), on)
    }

    fn model<'a>(&self, now: &'a View, m: &'a Model) -> Element<'a, Message> {
        let (on, in_memory) = (now.choice == m.id, now.memory.contains(&m.id));
        let words = column![text(&m.name).size(BODY).font(paint::medium()).color(paint::text()), small(format!("{}. Файл {}{}", m.about, gb(m.size_bytes), if in_memory { ", только в памяти до выключения" } else { "" })), small(room(now, m))].spacing(2);
        let id = || m.id.clone();
        let loading = now.loading.as_ref().filter(|l| l.id == m.id);
        let (ready, fits) = (now.ready.contains(&m.id), now.computer.fits(m));
        if self.removing.as_deref() == Some(&m.id) {
            let sure = text(format!("Удалить {} с компьютера?", m.name)).size(BODY).font(paint::medium());
            let yes = press(label("Удалить"), Look::Danger, Some(Message::Do(Ask::Remove { id: id() }))).padding([10, 16]);
            return framed(row![container(sure).width(Length::Fill), yes, button("Нет", Some(Message::Sure(None)))].spacing(8).align_y(Alignment::Center).into(), on);
        }
        let mut right = row![].spacing(8).align_y(Alignment::Center);
        if loading.is_some() {
            right = right.push(button("Остановить", Some(Message::Do(Ask::Stop))));
        } else if !fits {
            right = right.push(small("Не хватит памяти"));
        } else if now.homeless.contains(&m.id) {
            right = right.push(small(format!("Нужно {} на диске", gb(m.size_bytes + SPARE))));
        } else if on {
            right = right.push(state(now, &m.id));
        } else {
            right = right.push(button(if ready { "Включить" } else { "Скачать" }, now.loading.is_none().then(|| Message::Do(Ask::Get { id: id() }))));
        }
        if ready {
            right = right.push(press(icon("trash", 18.0, paint::muted()), Look::Row { selected: false }, Some(Message::Sure(Some(id())))).padding([13, 8]));
        }
        let mut card = column![row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center)].spacing(10);
        if let Some(l) = loading {
            let words = if l.got >= m.size_bytes { "Скачано, проверяю файл".into() } else { format!("Скачано {} из {}. Окно можно закрыть", gb(l.got), gb(m.size_bytes)) };
            card = card.push(bar(l.got as f32 / m.size_bytes as f32 * 100.0)).push(small(words));
        }
        framed(card.into(), on)
    }
}

/// Сколько памяти займёт модель: по замеру на этом компьютере, а пока его нет, примерно.
fn room(now: &View, m: &Model) -> String {
    let ram = |mb: u64| gb(mb << 20);
    match now.measured.iter().find(|x| x.id == m.id && x.memory_mb > 0) {
        Some(x) => format!("Замерено здесь: {} памяти, {:.0} токенов в секунду{}", ram(x.memory_mb), x.speed, if x.speed < local::SLOW { ". Слишком медленно для разговора" } else { "" }),
        None => format!("Займёт примерно {} из {} памяти компьютера", ram(local::guess_mb(m)), ram(now.computer.ram_mb)),
    }
}

fn bar<'a>(percent: f32) -> Element<'a, Message> {
    progress_bar(0.0..=100.0, percent)
        .girth(6)
        .length(Length::Fill)
        .style(|_| progress_bar::Style { background: paint::veil(0.12).into(), bar: paint::accent().into(), border: border::rounded(3) })
        .into()
}

fn button<'a>(words: &'a str, m: Option<Message>) -> Element<'a, Message> {
    press(label(words), Look::Glass, m).padding([10, 16]).into()
}

/// Выбранная модель работает, загружается или не запустилась.
fn state<'a>(now: &View, id: &str) -> Element<'a, Message> {
    let r = &now.running;
    let (words, color) = match () {
        () if r.choice != id || r.name.is_empty() => ("Загружается".into(), paint::muted()),
        () if r.fell => ("Не запустилась, отвечает встроенная".into(), paint::red()),
        () if r.speed > 0.0 => (format!("Включена, {:.0} токенов в секунду", r.speed), paint::accent()),
        () if id.is_empty() => ("Включена".into(), paint::accent()),
        () => ("Загружается".into(), paint::muted()),
    };
    text(words).size(SMALL).color(color).into()
}

fn framed<'a>(inside: Element<'a, Message>, bright: bool) -> Element<'a, Message> {
    let edge = if bright { Color { a: 0.5, ..paint::accent() } } else { paint::edge() };
    container(inside)
        .padding(16)
        .width(Length::Fill)
        .style(move |_| container::Style { background: Some(paint::veil(0.05).into()), border: border::rounded(paint::field()).width(1).color(edge), ..container::Style::default() })
        .into()
}
