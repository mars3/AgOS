//! Правила и навыки: одни на всех внешних агентов.

use crate::thin;
use agos_shell::agents::rules::{self, MAX_RULES, Skill};
use agos_shell::ui::{BIG, BODY, Look, SMALL, icon, label, press, small, title};
use agos_shell::ui::paint;
use iced::widget::{checkbox, column, container, row, scrollable, text, text_editor};
use iced::{Alignment, Color, Element, Length, border};

pub struct Rules {
    text: text_editor::Content,
    saved: String,
    error: Option<String>,
    skills: Vec<Skill>,
    trusted: bool,
}

#[derive(Clone, Debug)]
pub enum Message {
    Back,
    Edit(text_editor::Action),
    Save,
    Trust(bool),
}

impl Rules {
    pub fn new() -> Rules {
        let saved = rules::rules();
        Rules { text: text_editor::Content::with_text(&saved), saved, error: None, skills: rules::skills(), trusted: rules::trusted() }
    }

    fn now(&self) -> String {
        self.text.text().trim().to_string()
    }

    /// `false`: человек уходит со страницы.
    pub fn update(&mut self, message: Message) -> bool {
        match message {
            Message::Back => return false,
            Message::Edit(action) => self.text.perform(action),
            Message::Save => {
                let now = self.now();
                match rules::save_rules(&now) {
                    Ok(()) => (self.saved, self.error) = (now, None),
                    Err(e) => self.error = Some(format!("Не записалось: {e}")),
                }
            }
            Message::Trust(on) => match rules::set_trusted(on) {
                Ok(()) => self.trusted = on,
                Err(e) => self.error = Some(format!("Не записалось: {e}")),
            },
        }
        true
    }

    pub fn view(&self) -> Element<'_, Message> {
        let back = press(icon("back", 20.0, paint::text()), Look::Row { selected: false }, Some(Message::Back)).padding(12);
        let head = row![back, text("Правила и навыки").size(BIG).font(paint::light()).color(paint::text())].spacing(10).align_y(Alignment::Center);
        let editor = text_editor(&self.text)
            .placeholder("Например: отвечай коротко. Файлы называй по-русски. Цены пиши в тенге.")
            .on_action(Message::Edit)
            .padding(16)
            .size(BODY)
            .font(paint::regular())
            .height(220)
            .style(|_, status| text_editor::Style {
                background: paint::shade().into(),
                border: border::rounded(paint::field()).width(1).color(if matches!(status, text_editor::Status::Focused { .. }) { paint::accent() } else { paint::edge() }),
                placeholder: paint::muted(),
                value: paint::text(),
                selection: Color { a: 0.35, ..paint::accent() },
            });
        let (now, long) = (self.now(), self.text.text().trim().chars().count());
        let state = if long > MAX_RULES {
            text(format!("Слишком длинно: {long} знаков, предел {MAX_RULES}")).color(paint::red())
        } else if now == self.saved {
            text(if now.is_empty() { "Правил пока нет" } else { "Сохранено" }).color(paint::muted())
        } else {
            text("Не сохранено").color(paint::accent())
        };
        let save = press(label("Сохранить"), Look::Accent, (now != self.saved && long <= MAX_RULES).then_some(Message::Save));
        let trust = checkbox(self.trusted).label("Мелкие дела и команды агенты делают без вопроса").on_toggle(Message::Trust).size(20).spacing(12).text_size(BODY).font(paint::medium()).style(crate::mark);
        let mut page = column![
            head,
            small("Правила уходят каждому подключённому ИИ вместе с вопросом. Личное, вроде паролей, сюда не пишите."),
            editor,
            row![save, state.size(SMALL)].spacing(16).align_y(Alignment::Center),
        ]
        .spacing(16);
        if let Some(why) = &self.error {
            page = page.push(text(why).size(BODY).color(paint::red()));
        }
        page = page.push(trust).push(small("Громкость, яркость, заметки, отмена и команды в папке «Агенты». Команды не видят ваших файлов и интернета. Всё записывается в журнал. О чужих серверах MCP вопрос остаётся всегда."));
        page = page.push(title("Навыки")).push(small("Готовые указания для частых дел. Агент видит названия и читает навык, когда он нужен. Свои кладите в папку .agents/skills: по папке на навык, внутри файл SKILL.md."));
        for s in &self.skills {
            page = page.push(column![text(&s.name).size(BODY).font(paint::medium()).color(paint::text()), text(&s.about).size(SMALL).color(paint::muted())].spacing(2));
        }
        let page = scrollable(page.max_width(820).padding(iced::Padding::ZERO.right(14))).direction(thin());
        container(page).padding(24).center_x(Length::Fill).height(Length::Fill).into()
    }
}
