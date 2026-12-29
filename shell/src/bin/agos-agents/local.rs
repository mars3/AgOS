//! Страница локальной модели: какая работает, какая подходит этому компьютеру, скачать и включить.

use crate::{blocking, thin};
use agos_shell::local::{self, Ask, BUILT_IN, NONE, Model, View, gb};
use agos_shell::ui::{self, ACCENT, BIG, BODY, LIGHT, Look, MUTED, RED, SMALL, TEXT, icon, label, press, small, title};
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
}

#[derive(Clone, Debug)]
pub enum Message {
    Back,
    Tick,
    Do(Ask),
    Sure(Option<String>),
    Came { asked: bool, view: Result<View, String> },
}

fn ask(what: Ask) -> Task<Message> {
    let asked = what != Ask::State;
    blocking(move || local::ask(&what)).map(move |view| Message::Came { asked, view })
}

impl Local {
    pub fn new() -> (Local, Task<Message>) {
        (Local::default(), ask(Ask::State))
    }

    /// `None`: человек уходит со страницы.
    pub fn update(&mut self, message: Message) -> Option<Task<Message>> {
        match message {
            Message::Back => return None,
            Message::Tick => return Some(ask(Ask::State)),
            Message::Do(what) => {
                self.removing = None;
                return Some(ask(what));
            }
            Message::Sure(id) => self.removing = id,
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
        let back = press(icon("back", 20.0, TEXT), Look::Row { selected: false }, Some(Message::Back)).padding(12);
        let head = row![back, text("Локальная модель").size(BIG).font(LIGHT).color(TEXT)].spacing(10).align_y(Alignment::Center);
        let mut page = column![head, small("Эта модель отвечает прямо на компьютере. Ей не нужен интернет, и ваши вопросы никуда не уходят.")].spacing(16);
        if let Some(why) = &self.trouble {
            page = page.push(text(why).size(BODY).color(RED));
        }
        let Some(now) = &self.now else { return page.padding(24).into() };
        page = page.push(self.summary(now)).push(title("Все модели"));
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
        let mut card = column![text(words).size(BODY).font(ui::MEDIUM).color(TEXT), has, small(by)].spacing(6);
        if let Some(m) = best.filter(|m| m.id != now.choice && now.loading.is_none()) {
            let button = if now.ready.contains(&m.id) { "Включить".into() } else { format!("Скачать и включить, {}", gb(m.size_bytes)) };
            card = card.push(container(press(text(button).size(BODY).font(ui::MEDIUM), Look::Accent, Some(Message::Do(Ask::Get { id: m.id.clone() })))).padding(Padding::ZERO.top(8)));
            if now.memory.contains(&m.id) && !now.ready.contains(&m.id) {
                card = card.push(small(IN_MEMORY));
            }
        }
        framed(card.into(), true)
    }

    fn built_in<'a>(&self, now: &'a View) -> Element<'a, Message> {
        let on = now.choice.is_empty();
        let words = column![text(BUILT_IN).size(BODY).font(ui::MEDIUM).color(TEXT), small("Есть в самой AgOS. Быстрая, для простых просьб")].spacing(2);
        let right: Element<_> = if on { state(now, "") } else { button("Включить", Some(Message::Do(Ask::Use { id: String::new() }))) };
        framed(row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center).into(), on)
    }

    fn off<'a>(&self, now: &'a View) -> Element<'a, Message> {
        let on = now.choice == NONE;
        let words = column![text("Без модели").size(BODY).font(ui::MEDIUM).color(TEXT), small("Свой ИИ не отвечает и не занимает память. Быстрые команды работают")].spacing(2);
        let right: Element<_> = if on { small("Выбрано").into() } else { button("Выключить", Some(Message::Do(Ask::Use { id: NONE.into() }))) };
        framed(row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center).into(), on)
    }

    fn model<'a>(&self, now: &'a View, m: &'a Model) -> Element<'a, Message> {
        let (on, in_memory) = (now.choice == m.id, now.memory.contains(&m.id));
        let words = column![text(&m.name).size(BODY).font(ui::MEDIUM).color(TEXT), small(format!("{}. Файл {}{}", m.about, gb(m.size_bytes), if in_memory { ", только в памяти до выключения" } else { "" })), small(room(now, m))].spacing(2);
        let id = || m.id.clone();
        let loading = now.loading.as_ref().filter(|l| l.id == m.id);
        let (ready, fits) = (now.ready.contains(&m.id), now.computer.fits(m));
        if self.removing.as_deref() == Some(&m.id) {
            let sure = text(format!("Удалить {} с компьютера?", m.name)).size(BODY).font(ui::MEDIUM);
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
            right = right.push(press(icon("trash", 18.0, MUTED), Look::Row { selected: false }, Some(Message::Sure(Some(id())))).padding([13, 8]));
        }
        let mut card = column![row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center)].spacing(10);
        if let Some(l) = loading {
            let bar = progress_bar(0.0..=100.0, l.got as f32 / m.size_bytes as f32 * 100.0).girth(6).length(Length::Fill).style(|_| progress_bar::Style {
                background: Color { a: 0.12, ..Color::WHITE }.into(),
                bar: ACCENT.into(),
                border: border::rounded(3),
            });
            let words = if l.got >= m.size_bytes { "Скачано, проверяю файл".into() } else { format!("Скачано {} из {}. Окно можно закрыть", gb(l.got), gb(m.size_bytes)) };
            card = card.push(bar).push(small(words));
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

fn button<'a>(words: &'a str, m: Option<Message>) -> Element<'a, Message> {
    press(label(words), Look::Glass, m).padding([10, 16]).into()
}

/// Выбранная модель работает, загружается или не запустилась.
fn state<'a>(now: &View, id: &str) -> Element<'a, Message> {
    let r = &now.running;
    let (words, color) = match () {
        () if r.choice != id || r.name.is_empty() => ("Загружается".into(), MUTED),
        () if r.fell => ("Не запустилась, отвечает встроенная".into(), RED),
        () if r.speed > 0.0 => (format!("Включена, {:.0} токенов в секунду", r.speed), ACCENT),
        () if id.is_empty() => ("Включена".into(), ACCENT),
        () => ("Загружается".into(), MUTED),
    };
    text(words).size(SMALL).color(color).into()
}

fn framed<'a>(inside: Element<'a, Message>, bright: bool) -> Element<'a, Message> {
    let edge = if bright { Color { a: 0.5, ..ACCENT } } else { ui::EDGE };
    container(inside)
        .padding(16)
        .width(Length::Fill)
        .style(move |_| container::Style { background: Some(Color { a: 0.05, ..Color::WHITE }.into()), border: border::rounded(14).width(1).color(edge), ..container::Style::default() })
        .into()
}
