//! «Обучение»: чему локальная модель учится у человека и как она настроена (ADR 0070).
//!
//! Примеры и настройку держит служба `agos-learn`, обучение запускает `agos-train` только по кнопке.

use agos_shell::learn::{self, Ask, Pair, View, harness::{Change, Skill}};
use agos_shell::ui::{self, ACCENT, BIG, BODY, LIGHT, Look, MUTED, RED, SMALL, TEXT, card, label, press, small, title};
use agos_shell::windows;
use iced::widget::{column, container, progress_bar, row, scrollable, slider, text, text_editor, text_input};
use iced::{Alignment, Color, Element, Length, Padding, Size, Task, border, time, window};
use std::io::{BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const WINDOW: &str = "agos-school";
const TRAIN: &str = "/usr/libexec/agos-train";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Page {
    #[default]
    Examples,
    Training,
    Tuning,
}

#[derive(Default)]
struct App {
    page: Page,
    state: Option<View>,
    trouble: Option<String>,
    ask: String,
    answer: String,
    /// Идёт обучение: номер процесса и строки, которые он пишет.
    running: Option<(u32, Receiver<Option<String>>)>,
    said: String,
    percent: f32,
    erasing: bool,
    instructions: text_editor::Content,
    /// Человек правит поле: ответ службы его не затирает.
    edited: bool,
    skill: (String, String, String),
    temperature: f32,
}

#[derive(Clone, Debug)]
enum Message {
    Tick,
    Came(Result<View, String>),
    Page(Page),
    Do(Ask),
    AskText(String),
    AnswerText(String),
    Add,
    Train,
    Halt,
    Erase(bool),
    Edit(text_editor::Action),
    Save,
    SkillName(String),
    SkillWords(String),
    SkillText(String),
    AddSkill,
    Temperature(f32),
    SetTemperature,
}

fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<T> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || tx.send(work()));
    Task::perform(async move { rx.await.expect("фоновая работа не падает") }, |t| t)
}

fn tell(what: Ask) -> Task<Message> {
    blocking(move || learn::ask(&what)).map(Message::Came)
}

/// Запускает обучение в своей группе процессов и читает всё, что оно пишет. `None`: кончилось.
fn start(program: &str) -> Result<(u32, Receiver<Option<String>>), String> {
    let mut child = Command::new("/bin/sh")
        .args(["-c", "exec \"$0\" 2>&1", program])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Обучение не запустилось: {e}"))?;
    let (to, from) = channel();
    let out = child.stdout.take().ok_or("Обучение не запустилось")?;
    let id = child.id();
    std::thread::spawn(move || {
        let (mut r, mut line, mut byte) = (BufReader::new(out), vec![], [0]);
        // Проценты программа пишет поверх строки, через \r.
        while r.read_exact(&mut byte).is_ok() {
            if byte[0] == b'\n' || byte[0] == b'\r' {
                let said = String::from_utf8_lossy(&line).trim().to_string();
                if !said.is_empty() && to.send(Some(said)).is_err() {
                    break;
                }
                line.clear();
            } else {
                line.push(byte[0]);
            }
        }
        let good = child.wait().is_ok_and(|s| s.success());
        if !good && !line.is_empty() {
            let _ = to.send(Some(String::from_utf8_lossy(&line).trim().to_string()));
        }
        let _ = to.send(None);
    });
    Ok((id, from))
}

fn percent(line: &str) -> Option<f32> {
    line.strip_prefix("Готово ")?.split('%').next()?.parse().ok()
}

impl App {
    fn new() -> (App, Task<Message>) {
        (App { temperature: 0.2, ..App::default() }, tell(Ask::State))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                if let Some((_, from)) = &self.running {
                    let mut done = false;
                    for line in from.try_iter() {
                        match line {
                            Some(line) => {
                                if let Some(p) = percent(&line) {
                                    self.percent = p;
                                }
                                self.said = line;
                            }
                            None => done = true,
                        }
                    }
                    if done {
                        self.running = None;
                    }
                }
                return tell(Ask::State);
            }
            Message::Came(Ok(view)) => {
                self.trouble = Some(view.trouble.clone()).filter(|t| !t.is_empty());
                if !self.edited && self.instructions.text().trim_end() != view.harness.instructions {
                    self.instructions = text_editor::Content::with_text(&view.harness.instructions);
                }
                self.temperature = view.harness.temperature.map_or(0.2, |t| t as f32);
                self.state = Some(view);
            }
            Message::Came(Err(why)) => self.trouble = Some(why),
            Message::Page(page) => self.page = page,
            Message::Do(ask) => {
                self.erasing = false;
                return tell(ask);
            }
            Message::AskText(t) => self.ask = t,
            Message::AnswerText(t) => self.answer = t,
            Message::Add => {
                if !self.ask.trim().is_empty() && !self.answer.trim().is_empty() {
                    let (ask, answer) = (std::mem::take(&mut self.ask), std::mem::take(&mut self.answer));
                    return tell(Ask::Add { ask, answer });
                }
            }
            Message::Train => match start(TRAIN) {
                Ok(run) => (self.running, self.percent, self.said, self.trouble) = (Some(run), 0.0, "Начинаю".into(), None),
                Err(why) => self.trouble = Some(why),
            },
            Message::Halt => {
                if let Some((id, _)) = self.running.take() {
                    // Вся группа: программа обучения живёт внутри среды Ubuntu.
                    let _ = Command::new("kill").args(["-TERM", "--", &format!("-{id}")]).status();
                    self.said = "Обучение остановлено".into();
                }
            }
            Message::Erase(yes) => self.erasing = yes,
            Message::Edit(action) => {
                self.edited |= action.is_edit();
                self.instructions.perform(action);
            }
            Message::Save => {
                self.edited = false;
                return tell(Ask::Harness(Change { instructions: Some(self.instructions.text()), ..Change::default() }));
            }
            Message::SkillName(t) => self.skill.0 = t,
            Message::SkillWords(t) => self.skill.1 = t,
            Message::SkillText(t) => self.skill.2 = t,
            Message::AddSkill => {
                let (name, words, text) = self.skill.clone();
                if !name.trim().is_empty() && !text.trim().is_empty() {
                    self.skill = Default::default();
                    let words = words.split(',').map(String::from).collect();
                    return tell(Ask::Harness(Change { skills: vec![Skill { name, words, text }], ..Change::default() }));
                }
            }
            Message::Temperature(t) => self.temperature = t,
            Message::SetTemperature => return tell(Ask::Harness(Change { temperature: Some(f64::from(self.temperature * 10.0).round() / 10.0), ..Change::default() })),
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let tab = |words, page| press(label(words), if self.page == page { Look::Accent } else { Look::Glass }, Some(Message::Page(page))).padding([10, 18]);
        let tabs = row![tab("Примеры", Page::Examples), tab("Обучение", Page::Training), tab("Настройка ИИ", Page::Tuning)].spacing(8);
        let mut page = column![text("Обучение").size(BIG).font(LIGHT).color(TEXT), tabs].spacing(16);
        if let Some(why) = &self.trouble {
            page = page.push(text(why).size(BODY).color(RED));
        }
        let inside = match &self.state {
            None => column![small("Служба обучения не отвечает")],
            Some(s) => match self.page {
                Page::Examples => self.examples(s),
                Page::Training => self.training(s),
                Page::Tuning => self.tuning(s),
            },
        };
        let inside = column![page, scrollable(inside.spacing(10).width(Length::Fill).padding(Padding::ZERO.right(14))).direction(ui::thin()).height(Length::Fill)].spacing(20).max_width(820);
        container(inside).padding(24).center_x(Length::Fill).height(Length::Fill).into()
    }

    fn examples<'a>(&'a self, s: &'a View) -> iced::widget::Column<'a, Message> {
        let field = |hint, value: &str| text_input(hint, value).padding([10, 14]).size(BODY).style(ui::input_style);
        let mut out = column![
            small(format!("Принято {} из {} нужных. Пара принимается, когда вы говорите ИИ «верно», пишете её здесь или принимаете предложенную", s.pairs.len(), s.need)),
            field("Просьба", &self.ask).on_input(Message::AskText),
            field("Верный ответ", &self.answer).on_input(Message::AnswerText).on_submit(Message::Add),
            row![press(label("Добавить"), Look::Glass, Some(Message::Add)).padding([10, 16])],
        ];
        if !s.offered.is_empty() {
            out = out.push(row![container(title("Предложили подключённые ИИ")).width(Length::Fill), press(label("Принять все"), Look::Accent, Some(Message::Do(Ask::Accept(0)))).padding([10, 16])].align_y(Alignment::Center));
            for p in &s.offered {
                out = out.push(pair(p, Some(p.by.clone())));
            }
        }
        if !s.pairs.is_empty() {
            out = out.push(title("Принятые"));
            for p in s.pairs.iter().rev() {
                out = out.push(pair(p, None));
            }
        }
        out
    }

    fn training<'a>(&'a self, s: &'a View) -> iced::widget::Column<'a, Message> {
        let button = |words, m| press(label(words), Look::Glass, Some(m)).padding([10, 16]);
        let mut out = column![title(learn::headline(s)), small(if s.pairs.len() < s.need { format!("Не хватает примеров: {} из {}", s.pairs.len(), s.need) } else { format!("Примеров: {}. Обучение идёт на этом компьютере, около часа на 100 примеров, нужно 14 ГБ свободной памяти и подключение к сети в первый раз", s.pairs.len()) })];
        for line in [s.last.as_str(), self.said.as_str()].into_iter().filter(|l| !l.is_empty()) {
            out = out.push(small(line));
        }
        if self.running.is_some() {
            let bar = progress_bar(0.0..=100.0, self.percent).girth(6).length(Length::Fill).style(|_| progress_bar::Style { background: Color { a: 0.12, ..Color::WHITE }.into(), bar: ACCENT.into(), border: border::rounded(3) });
            return out.push(bar).push(small("Если закрыть окно, обучение остановится")).push(row![button("Остановить", Message::Halt)]);
        }
        let mut row_ = row![press(label("Обучить"), Look::Accent, (s.pairs.len() >= s.need && !s.exam).then_some(Message::Train)).padding([10, 20])].spacing(8);
        if s.learned_at > 0 {
            row_ = row_.push(button(if s.on { "Выключить" } else { "Включить" }, Message::Do(Ask::On(!s.on))));
        }
        if s.back {
            row_ = row_.push(button("Вернуть предыдущий", Message::Do(Ask::Back)));
        }
        if s.learned_at > 0 {
            row_ = if self.erasing {
                row_.push(press(label("Стереть всё выученное"), Look::Danger, Some(Message::Do(Ask::Reset))).padding([10, 16])).push(button("Нет", Message::Erase(false)))
            } else {
                row_.push(button("Стереть", Message::Erase(true)))
            };
        }
        out.push(row_)
    }

    fn tuning<'a>(&'a self, s: &'a View) -> iced::widget::Column<'a, Message> {
        let field = |hint, value: &str| text_input(hint, value).padding([10, 14]).size(BODY).style(ui::input_style);
        let mut out = column![
            small("Это настраивает, как локальная модель отвечает. Подключённые ИИ тоже могут это менять, каждое изменение видно в журнале. Права на действия настройка не меняет"),
            title("Указания, которые модель читает перед каждым ответом"),
            text_editor(&self.instructions).on_action(Message::Edit).height(160),
            row![press(label("Сохранить"), Look::Glass, Some(Message::Save)).padding([10, 16]), press(label("Вернуть как было"), Look::Glass, Some(Message::Do(Ask::HarnessBack))).padding([10, 16])].spacing(8),
            title(format!("Температура {:.1}: ниже строже, выше свободнее", self.temperature)),
            slider(0.1..=1.0, self.temperature, Message::Temperature).step(0.1_f32).on_release(Message::SetTemperature),
            title("Навыки"),
        ];
        for k in &s.harness.skills {
            let words = column![text(&k.name).size(BODY).color(TEXT), small(format!("Слова: {}\n{}", k.words.join(", "), k.text))].spacing(2);
            let drop = Ask::Harness(Change { skills: vec![Skill { name: k.name.clone(), ..Skill::default() }], ..Change::default() });
            out = out.push(card(row![container(words).width(Length::Fill), press(label("Убрать"), Look::Glass, Some(Message::Do(drop))).padding([8, 14])].spacing(12)));
        }
        out.push(field("Имя навыка", &self.skill.0).on_input(Message::SkillName))
            .push(field("Слова через запятую, по которым он включается", &self.skill.1).on_input(Message::SkillWords))
            .push(field("Что модель должна делать", &self.skill.2).on_input(Message::SkillText).on_submit(Message::AddSkill))
            .push(row![press(label("Добавить навык"), Look::Glass, Some(Message::AddSkill)).padding([10, 16])])
    }
}

fn pair<'a>(p: &'a Pair, by: Option<String>) -> Element<'a, Message> {
    let note = match &by {
        Some(who) => format!("{}\nПредложил: {who}", p.answer),
        None if p.check => format!("{}\nТолько для проверки", p.answer),
        None => p.answer.clone(),
    };
    let words = column![text(&p.ask).size(BODY).color(TEXT), text(note).size(SMALL).color(MUTED)].spacing(2);
    let mut buttons = row![].spacing(8);
    if by.is_some() {
        buttons = buttons.push(press(label("Принять"), Look::Accent, Some(Message::Do(Ask::Accept(p.id)))).padding([8, 14]));
    }
    buttons = buttons.push(press(label("Убрать"), Look::Glass, Some(Message::Do(Ask::Skip(p.id)))).padding([8, 14]));
    card(row![container(words).width(Length::Fill), buttons].spacing(12)).into()
}

fn main() -> iced::Result {
    if windows::raise(WINDOW) {
        return Ok(());
    }
    let platform = window::settings::PlatformSpecific { application_id: WINDOW.into(), ..Default::default() };
    let app = iced::application(App::new, App::update, App::view)
        .subscription(|_: &App| time::every(Duration::from_millis(1000)).map(|_| Message::Tick))
        .title("Обучение")
        .theme(|_: &App| ui::theme())
        .default_font(ui::REGULAR)
        .window(window::Settings { size: Size::new(1280.0, 756.0), maximized: true, decorations: false, platform_specific: platform, ..window::Settings::default() });
    ui::FONTS.into_iter().fold(app, |app, font| app.font(font)).run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_training_says() {
        assert_eq!(percent("Готово 40%, осталось минут: 12, ошибка 0.1"), Some(40.0));
        assert_eq!(percent("Открываю модель"), None);
        let (_, from) = start("true").unwrap();
        assert_eq!(from.recv_timeout(Duration::from_secs(5)).unwrap(), None);
    }
}
