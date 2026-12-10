//! Settings › 编辑 › 拼写和语法: the two checks, the language, and the
//! user's dictionary (学习拼写's words: add, remove).

use crate::app::Workspace;
use crate::design::{Button, ButtonSize, Field, FieldSize};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::{group, prefs, row, switch, tr, wide_row};
use crate::theme::Theme;
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// Each window's 添加单词 field (made when its 编辑 page is first shown).
    static FIELDS: RefCell<HashMap<EntityId, (Entity<TextField>, Subscription)>> = RefCell::new(HashMap::new());
}

/// Why there is no checking here, said where its switch would be.
fn unavailable() -> &'static str {
    if cfg!(target_family = "wasm") {
        tr("网页版的文字直接画在画布上，浏览器自带的拼写检查只作用于网页里的输入框，用不到这里。需要拼写检查请用桌面版。", "The web version draws its text on a canvas, and browsers spell check only their own text boxes, so it can’t check here. Use the desktop app for spell checking.")
    } else if cfg!(target_os = "linux") {
        tr("没有找到系统的拼写检查库。安装 Enchant（enchant-2）或 Hunspell，以及对应语言的 hunspell 词典，然后重新打开轻羽。", "No system spell checker was found. Install Enchant (enchant-2) or Hunspell and a hunspell dictionary for your language, then reopen QingYu.")
    } else if cfg!(target_os = "windows") {
        tr("这台电脑的 Windows 没有提供拼写检查服务（需要 Windows 8 或更新版本）。", "This copy of Windows offers no spell checking service (Windows 8 or later has one).")
    } else if cfg!(target_os = "android") {
        tr("系统的拼写检查已关闭或没有安装。在系统「设置 › 系统 › 语言 › 拼写检查工具」里打开，然后重新打开轻羽。", "The system’s spell checker is off or missing. Turn it on in the system’s Settings › System › Languages › Spell checker, then reopen QingYu.")
    } else {
        tr("这台设备的系统没有提供拼写检查服务。", "This system offers no spell checking service.")
    }
}

impl Workspace {
    fn spelling_field(&self, cx: &mut Context<Self>) -> Entity<TextField> {
        let me = cx.entity_id();
        if let Some(f) = FIELDS.with(|m| m.borrow().get(&me).map(|(f, _)| f.clone())) {
            // made in one look, shown in the other: its placeholder follows
            if f.read(cx).placeholder_color != Theme::text_disabled() { f.update(cx, |f, _| f.placeholder_color = Theme::text_disabled()); }
            return f
        }
        let f = cx.new(|cx| {
            let mut t = TextField::new(tr("添加单词", "Add a word"), cx);
            t.placeholder_color = Theme::text_disabled();
            t
        });
        let sub = cx.subscribe(&f, |w, _, ev: &TextFieldEvent, cx| match ev {
            TextFieldEvent::Submit => w.add_spelling_word(cx),
            TextFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        FIELDS.with(|m| m.borrow_mut().insert(me, (f.clone(), sub)));
        f
    }

    /// 添加: the field's word joins the dictionary.
    fn add_spelling_word(&mut self, cx: &mut Context<Self>) {
        let Some(f) = FIELDS.with(|m| m.borrow().get(&cx.entity_id()).map(|(f, _)| f.clone())) else { return };
        let word = f.read(cx).text.trim().to_string();
        if word.is_empty() { return }
        if word.contains(char::is_whitespace) {
            self.show_toast_kind(crate::ui::ToastKind::Error, tr("一次添加一个单词，不能有空格。", "Add one word at a time, without spaces."), cx);
            return;
        }
        match super::learn(&word) {
            Ok(_) => f.update(cx, |f, cx| f.set_text("", cx)),
            Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &format!("{}: {e}", tr("词典保存失败", "Saving the dictionary failed")), cx),
        }
        cx.refresh_windows();
    }

    fn remove_spelling_word(&mut self, word: &str, cx: &mut Context<Self>) {
        if let Err(e) = super::unlearn(word) {
            self.show_toast_kind(crate::ui::ToastKind::Error, &format!("{}: {e}", tr("词典保存失败", "Saving the dictionary failed")), cx);
        }
        cx.refresh_windows();
    }

    /// The 拼写和语法 group of 编辑.
    pub(crate) fn spelling_group(&self, cx: &mut Context<Self>) -> Div {
        let title = Some(tr("拼写和语法", "Spelling and grammar"));
        let phone = self.settings_phone.get();
        if !super::available() {
            if phone {
                return crate::settings::phone_group("group-spelling", title, Some(unavailable()),
                    vec![crate::design::mobile::ListRow::new("pref-spell-off").passive().title(tr("拼写检查", "Spell checking")).detail(tr("不可用", "Unavailable"))]);
            }
            return group("group-spelling", title, vec![row(tr("拼写检查", "Spell checking"), Some(unavailable().into()), div()).into_any_element()]);
        }
        let p = prefs();
        if phone {
            let mut rows: Vec<AnyElement> = vec![
                self.phone_switch_row("pref-spell", tr("输入时检查拼写", "Check spelling while typing"), None, p.spell_check,
                    |w, _, _, cx| w.set_pref(|p| p.spell_check = !p.spell_check, cx), cx).ends(true, false).into_any_element(),
            ];
            if super::grammar_available() && p.spell_check {
                rows.push(self.phone_switch_row("pref-grammar", tr("检查语法", "Check grammar"), None, p.grammar_check,
                    |w, _, _, cx| w.set_pref(|p| p.grammar_check = !p.grammar_check, cx), cx).into_any_element());
            }
            let choices = super::language_choices();
            if p.spell_check && choices.len() > 1 {
                let sel = choices.iter().position(|(v, _)| *v == p.spell_lang).unwrap_or(0);
                let values: Vec<String> = choices.iter().map(|(v, _)| v.clone()).collect();
                let labels: Vec<String> = choices.into_iter().map(|(_, n)| n).collect();
                // the whole row opens the choices, as every other choice row does
                rows.push(self.phone_choice_row("spell-lang", tr("语言", "Language"), None, labels, sel,
                    move |w, i, cx| { let v = values[i].clone(); w.set_pref(|p| p.spell_lang = v, cx) }, cx).into_any_element());
            }
            rows.push(self.dictionary_row(cx));
            let footer = tr("拼错的单词下面画红色波浪线，点按选正确的拼写，或学习、忽略它。中文、代码、链接、公式、标签和文件名不检查。",
                "Misspelled words get a red wavy underline; tap one to pick the right spelling, learn it or ignore it. Chinese, code, links, formulas, tags and file names aren’t checked.");
            return crate::settings::phone_group_mixed("group-spelling", title, Some(footer), rows);
        }
        let mut rows = vec![
            row(tr("输入时检查拼写", "Check spelling while typing"),
                Some(if cfg!(mobile) {
                    tr("拼错的单词下面画红色波浪线，点按选正确的拼写，或者学习、忽略它。中文、代码、链接、公式、标签和文件名不检查。", "Misspelled words get a red wavy underline; tap one to pick the right spelling, learn it or ignore it. Chinese, code, links, formulas, tags and file names aren’t checked.")
                } else {
                    tr("拼错的单词下面画红色波浪线，右键选正确的拼写，或者学习、忽略它。中文、代码、链接、公式、标签和文件名不检查。", "Misspelled words get a red wavy underline; right-click one to pick the right spelling, learn it or ignore it. Chinese, code, links, formulas, tags and file names aren’t checked.")
                }.into()),
                switch("pref-spell", p.spell_check).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.spell_check = !p.spell_check, cx)))).into_any_element(),
        ];
        if super::grammar_available() && p.spell_check {
            rows.push(row(tr("检查语法", "Check grammar"), Some(if cfg!(mobile) {
                tr("语法问题下面画绿色波浪线，点按查看说明和建议。", "Grammar issues get a green wavy underline; tap one for what’s wrong and suggestions.")
            } else {
                tr("语法问题下面画绿色波浪线，右键查看说明和建议。", "Grammar issues get a green wavy underline; right-click one for what’s wrong and suggestions.")
            }.into()),
                switch("pref-grammar", p.grammar_check).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.grammar_check = !p.grammar_check, cx)))).into_any_element());
        }
        let choices = super::language_choices();
        // one choice (Android: the system's spell checker settings pick it) is no choice
        if p.spell_check && choices.len() > 1 {
            let sel = choices.iter().position(|(v, _)| *v == p.spell_lang).unwrap_or(0);
            let values: Vec<String> = choices.iter().map(|(v, _)| v.clone()).collect();
            let auto = if super::backend().is_some_and(|b| b.detects()) {
                tr("「自动识别」按系统的设置识别每段文字的语言；中英混排时只检查英文。", "Automatic follows the system’s detection for each paragraph; in mixed Chinese and English only the English is checked.")
            } else {
                tr("「自动识别」按每段文字判断语言；中英混排时只检查英文。", "Automatic tells each paragraph’s language; in mixed Chinese and English only the English is checked.")
            };
            rows.push(row(tr("语言", "Language"), Some(auto.into()),
                self.select("spell-lang", choices.into_iter().map(|(_, n)| n).collect(), sel, move |w, i, cx| { let v = values[i].clone(); w.set_pref(|p| p.spell_lang = v, cx) }, cx)).into_any_element());
        }
        rows.push(self.dictionary_row(cx));
        group("group-spelling", title, rows)
    }

    /// 自定义词典: the add field, then each word as a chip that removes it.
    fn dictionary_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let words = super::words();
        let field = self.spelling_field(cx);
        let typed = !field.read(cx).text.trim().is_empty();
        let about = if words.is_empty() {
            if cfg!(mobile) {
                tr("学习过的单词不再标出。点按拼错的单词选「学习拼写」，或在这里添加。", "Words you teach are never marked. Tap a word and choose Learn Spelling, or add it here.")
            } else {
                tr("学习过的单词不再标出。在拼错的单词上右键选「学习拼写」，或在这里添加。", "Words you teach are never marked. Right-click a word and choose Learn Spelling, or add it here.")
            }.to_string()
        } else {
            crate::localized_format!("学习过的单词不再标出（{} 个），点单词可以移除。", "Words you teach are never marked ({}); click one to remove it.", words.len())
        };
        let phone = self.settings_phone.get();
        let control = div().flex_none().flex().items_center().gap(px(8.)).when(phone, |d| d.w_full())
            .child(Field::new("spell-word").sized(FieldSize::Sm).when(phone, |f| f.flex_1()).when(!phone, |f| f.w(px(160.))).child(div().flex_1().min_w_0().child(field)))
            .child(Button::outline("spell-add").sized(ButtonSize::Sm).label(tr("添加", "Add")).disabled(!typed).on_click(cx.listener(|w, _, _, cx| w.add_spelling_word(cx))));
        let head = wide_row(tr("自定义词典", "Custom dictionary"), Some(about.into()), control);
        if words.is_empty() { return head.into_any_element() }
        let chips = div().w_full().px(px(16.)).pb(px(14.)).flex().flex_wrap().gap(px(6.)).children(words.into_iter().enumerate().map(|(i, w)| {
            let word = w.clone();
            Button::secondary(("spell-word-chip", i)).sized(ButtonSize::Xs).label(w).icon_end("x")
                .on_click(cx.listener(move |ws, _, _, cx| ws.remove_spelling_word(&word, cx)))
        }));
        div().w_full().flex().flex_col().child(head).child(chips).into_any_element()
    }
}
