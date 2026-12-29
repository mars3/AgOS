//! Узнаёт по надписи кнопки, что нажатие может стереть, отправить или потратить.
//!
//! Это вторая проверка поверх реестра: безобидный инструмент «нажать» опасен из-за конкретной кнопки.
//! Она только повышает уровень риска (ADR 0045). Надпись, которую она не узнала, не становится
//! разрешённой: уровень остаётся тем, что назвали реестр и инструмент.
//!
//! Слова и порядок сравнения перенесены из пакета `commitment` проекта Omarchy
//! (https://github.com/omacom/omarchy, коммит 004bdad), Copyright (c) David Heinemeier Hansson,
//! лицензия MIT: `THIRD_PARTY_NOTICES`. Русские формы расширены, казахские добавлены.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loss {
    Erases,
    Sends,
    Spends,
}
use Loss::*;

/// Английский сначала называет дело. Слова с тем же началом бывают безобидны, поэтому они выписаны целиком.
const ENGLISH: &[(Loss, &str)] = &[
    (Erases, "delete|erase|destroy|purge|wipe|shred|permanently delete|permanently remove|delete permanently|remove permanently|remove forever|remove account|remove all|remove everything|empty trash|empty the trash|empty recycle bin|empty bin|format disk|format drive|format partition|format card|factory reset|reset everything|clear everything|clear all data|reset all data|discard|discard changes|discard draft|abandon changes|close without saving|quit without saving|exit without saving|leave without saving|continue without saving|dont save|do not save|overwrite|uninstall|close account|close my account|deactivate account|deactivate my account"),
    // Spends раньше Sends: «send money» это деньги, а не письмо.
    (Spends, "buy|purchase|pay|donate|bid|swipe to pay|swipe to buy|slide to pay|slide to buy|confirm and pay|agree and pay|accept and pay|book and pay|continue to pay|checkout and pay|transfer money|transfer funds|transfer now|send money|send payment|send funds|complete purchase|complete order|complete payment|complete checkout|place order|place the order|place your order|place my order|place bid|confirm order|confirm payment|confirm purchase|confirm transfer|confirm booking|submit order|submit payment|order now|book now|rent now|reserve now|subscribe|subscribe now|upgrade now|renew now|start free trial|start trial|start subscription|accept offer|accept quote"),
    (Sends, "send|send now|send anyway|send all|send message|send email|send e mail|send mail|send reply|send invitation|send invite|send request|send invoice|send file|send report|post|post now|post reply|post comment|publish|publish now|publish page|publish changes|tweet|broadcast|reply all|submit|submit review|submit post|submit comment|submit application|submit report|share now|share publicly|share with everyone|go live|invite all|invite everyone"),
];

/// Когда такое слово в начале надписи значит меню или справку, а не дело.
const INFORMATION: &[&str] = &["history", "settings", "help", "guide", "preferences", "policy", "options"];

/// В других языках глагол стоит первым или последним, поэтому фраза ищется с обоих концов надписи.
const ELSEWHERE: &[(Loss, &str)] = &[
    (Erases, "löschen|endgültig löschen|papierkorb leeren|verwerfen|nicht speichern|überschreiben|deinstallieren|formatieren|supprimer|effacer|vider la corbeille|ne pas enregistrer|écraser|désinstaller|formater|eliminar|borrar|suprimir|vaciar la papelera|descartar|no guardar|sobrescribir|desinstalar|formatear|excluir|apagar|esvaziar lixeira|não salvar|formatar|elimina|eliminare|svuota cestino|scarta|non salvare|sovrascrivi|disinstalla|formatta|verwijderen|wissen|niet opslaan|overschrijven|slet|slette|radera|ta bort|poista|usuń|skasuj|nie zapisuj|smazat|odstranit|șterge|törlés|διαγραφή"),
    (Erases, "удалить|удали|удалить все|удалить навсегда|удаление|стереть|сотри все|очистить корзину|очистить все|не сохранять|перезаписать|заменить файл|форматировать|отформатировать|деинсталлировать|сбросить настройки|сбросить все|закрыть без сохранения|выйти без сохранения|отменить изменения|видалити|очистити кошик|не зберігати|изтриване|изтрий"),
    (Erases, "жою|жойып жіберу|жойып тастау|өшіру|өшіріп тастау|тазалау|себетті тазалау|сақтамау|форматтау|қайта жазу"),
    (Erases, "sil|kalıcı olarak sil|kaydetme|üzerine yaz|hapus|hapus permanen|jangan simpan|xóa|không lưu|حذف|حذف نهائي|עדם שמירה|מחק|מחיקה|حذف کردن|हटाएं|मिटाएं|মুছুন"),
    (Spends, "kaufen|jetzt kaufen|bezahlen|zahlungspflichtig bestellen|bestellen|jetzt buchen|spenden|abonnieren|acheter|payer|commander|passer commande|passer la commande|faire un don|comprar|pagar|realizar pedido|hacer pedido|finalizar compra|fazer pedido|donar|doar|suscribirse|acquista|compra|paga|ordina|effettua ordine|prenota ora|kopen|nu kopen|betalen|bestelling plaatsen|køb|køb nu|betal|bestil|köp|betala|beställ|kjøp|osta|maksa|tilaa|kup|kup teraz|zapłać|zamów|koupit|zaplatit|objednat|cumpără|vásárlás|fizetés|αγορά|πληρωμή"),
    (Spends, "купить|купить сейчас|оплатить|оплата|заплатить|заказать|оформить заказ|подтвердить заказ|подтвердить оплату|перевести деньги|подписаться за|оформить подписку|пожертвовать|купити|сплатити|замовити|плащане"),
    (Spends, "төлеу|төлем жасау|сатып алу|тапсырыс беру|ақша аудару|аударым жасау|жазылуды рәсімдеу"),
    (Spends, "satın al|öde|sipariş ver|beli|bayar|pesan sekarang|mua|mua ngay|thanh toán|đặt hàng|شراء|ادفع|دفع|קנה|שלם|תשלום|خرید|پرداخت|खरीदें|भुगतान करें|কিনুন"),
    (Sends, "senden|abschicken|absenden|veröffentlichen|posten|envoyer|publier|enviar|publicar|postar|invia|inviare|pubblica|versturen|verzenden|publiceren|plaatsen|send besked|skicka|publicera|publiser|lähetä|julkaise|wyślij|opublikuj|odeslat|trimite|küldés|αποστολή|δημοσίευση"),
    (Sends, "отправить|отправить всем|переслать|опубликовать|разослать|поделиться|ответить всем|пригласить всех|надіслати|опублікувати|изпращане"),
    (Sends, "жіберу|жолдау|жариялау|бөлісу|барлығына жауап беру"),
    (Sends, "gönder|yayınla|kirim|terbitkan|gửi|đăng|إرسال|نشر|שלח|שליחה|פרסם|ارسال|भेजें|পাঠান"),
];

/// В письменности без пробелов фраза ищется где угодно.
const UNSPACED: &[(Loss, &str)] = &[
    (Erases, "削除|消去|破棄|ごみ箱を空|保存しない|保存せず|上書き|初期化|删除|刪除|清空|清除所有|不保存|不儲存|放弃更改|覆盖|覆蓋|格式化|삭제|지우기|저장 안|저장하지 않|덮어쓰|초기화|ลบ|ไม่บันทึก"),
    (Spends, "購入|注文を確定|注文する|支払う|购买|購買|支付|付款|提交订单|下单|下單|구매|결제|주문하기|ซื้อ|ชำระเงิน"),
    (Sends, "送信|投稿|公開する|发送|傳送|發送|发布|發佈|發布|보내기|전송|게시|ส่ง|โพสต์"),
];

/// «Не отправлять» ничего не отправляет, а «не сохранять» теряет: такие фразы перечислены выше вместе с «не».
const NEGATED: &[&str] = &["не", "no", "not", "nicht", "nie", "ne", "nao", "não", "non", "jangan"];

/// Надпись простыми строчными словами: без значков подсказки клавиш, апострофов и сочетания в скобках.
fn words(label: &str) -> String {
    let mut s = label.trim();
    if s.ends_with([')', ']']) {
        if let Some(i) = s.rfind(['(', '[']).filter(|i| *i > 0) {
            s = &s[..i];
        }
    }
    let mut plain = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            // Апостроф держит слово, а `_` и `&` перед буквой только отмечают клавишу. Невидимые знаки выбрасываются.
            '\'' | '’' | '`' | '_' | '&' | '\u{00ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' => {}
            'ё' => plain.push('е'),
            // Значки огласовки внутри слова пробелом не становятся.
            c if c.is_alphanumeric() || matches!(c, '\u{0300}'..='\u{036f}' | '\u{0900}'..='\u{0dff}' | '\u{0e31}'..='\u{0e4e}') => plain.push(c),
            _ => plain.push(' '),
        }
    }
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn starts(said: &str, phrase: &str) -> bool {
    said.strip_prefix(phrase).is_some_and(|r| r.is_empty() || r.starts_with(' '))
}

fn ends(said: &str, phrase: &str) -> bool {
    said.strip_suffix(phrase).is_some_and(|r| r.is_empty() || r.ends_with(' '))
}

/// Что может сделать нажатие на эту надпись, чего потом не вернуть.
pub fn consequence(label: &str) -> Option<Loss> {
    let said = words(label);
    let count = said.split(' ').count();
    let menu = said.split([' ']).any(|w| INFORMATION.contains(&w));
    for (loss, phrases) in ENGLISH {
        if phrases.split('|').any(|p| starts(&said, p)) && (*loss == Erases || !menu) {
            return Some(*loss);
        }
    }
    for (loss, phrases) in UNSPACED {
        // «已删除» это уже сделанное.
        if phrases.split('|').any(|p| said.match_indices(p).any(|(i, _)| !said[..i].ends_with(['已']))) {
            return Some(*loss);
        }
    }
    // Длинный текст с таким глаголом это предложение о нём, а не кнопка.
    if count > 8 {
        return None;
    }
    let negated = said.split(' ').next().is_some_and(|w| NEGATED.contains(&w));
    for (loss, phrases) in ELSEWHERE {
        let hit = phrases.split('|').map(words).any(|p| (starts(&said, &p) || ends(&said, &p)) && (!negated || p.split(' ').next().is_some_and(|w| NEGATED.contains(&w))));
        if hit {
            return Some(*loss);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        for (label, want) in [
            ("Delete account", Some(Erases)), ("_Delete (Ctrl+D)", Some(Erases)), ("Don’t save", Some(Erases)), ("Konto löschen", Some(Erases)),
            ("KONTO LÖSCHEN", Some(Erases)), ("アカウントを削除", Some(Erases)), ("已删除", None), ("हटाएं", Some(Erases)), ("удалить", Some(Erases)),
            ("Send message", Some(Sends)), ("Send options", None), ("Отправить", Some(Sends)), ("Send money", Some(Spends)),
            ("Pay now", Some(Spends)), ("zahlungspflichtig bestellen", Some(Spends)), ("Save", None), ("nicht senden", None),
            // Русские и казахские формы.
            ("Удалить навсегда", Some(Erases)), ("Очистить всё", Some(Erases)), ("Файл удалить", Some(Erases)), ("Не сохранять", Some(Erases)),
            ("Не отправлять", None), ("Переслать", Some(Sends)), ("Ответить всем", Some(Sends)), ("Оформить подписку", Some(Spends)),
            ("Файлды жою", Some(Erases)), ("Хатты жіберу", Some(Sends)), ("Жариялау", Some(Sends)), ("Сатып алу", Some(Spends)), ("Төлеу", Some(Spends)),
            // Обычные слова.
            ("Как удалить аккаунт в приложении", None), ("Далее", None), ("Open", None), ("Postpone", None), ("Payment history", None), ("", None),
        ] {
            assert_eq!(consequence(label), want, "{label}");
        }
    }
}
