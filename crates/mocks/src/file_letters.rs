//! Board `file-letters`: a script that isn't UTF-8 (#243). Its letters are
//! right or Jnana asks; it is saved the way it was written.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The warning tint while the question is open, danger
//!   where the file could not be saved.
//! - Type: none new.
//! - Layout: the bar a file's news has today, over its text; answered, one
//!   quiet word beside "Saved" in the status bar.
//! - One idea: the words themselves are the question. Nobody has to know what
//!   an encoding is to see whether "München" is right, so the bar shows a few
//!   of the file's own words, and the list shows the same words read another
//!   way.
//!
//! Reviewed against the defaults it could fall into: a list of fifty encodings
//! by name asks for knowledge the file's reader rarely has; "encoding" in the
//! bar says the same to no one; a dialog on opening stops someone who only
//! wants to read.
//!
//! Not here: the bar (`jnana_ui::system::Band`), a list's row (`MenuRow`), the
//! guess and which ways can read a file (crates/scripts), the status bar (the
//! shell's); the editor and the bar's segment are drawn here.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems,
};
use jnana_ui::system::{Band, MenuRow, Tone};

use crate::connection_form::part;
use crate::editor_tools::code;
use crate::{Board, EntryPoint};

pub const FILE_LETTERS: Board = Board {
    id: "file-letters",
    phase: "45",
    title: "A script that isn't UTF-8: are its letters right?",
    note: "The bar asks with the file's own words; the list shows the same words read another way, without those that read the same or can't read the file. A statement with such letters waits for the answer. Answered, it is a quiet word in the status bar while the tab is open; the next time the file is opened it asks again. A file in UTF-8 shows none of this.",
    entry_points: &[
        EntryPoint { place: "opening a script whose letters can only be guessed, each time, and its tab coming back after a restart", opens: "the bar over its text, in place of today's \"This file isn't UTF-8 text\"", new: true },
        EntryPoint { place: "\"They're right\" in the bar", opens: "closes it; the answer holds while the tab is open", new: true },
        EntryPoint { place: "\"Other letters\" in the bar", opens: "the list; choosing shows the text again at once and is the answer", new: true },
        EntryPoint { place: "the word in the status bar (Western European, Cyrillic)", opens: "the same list, to change the answer", new: true },
        EntryPoint { place: "⌘K: \"Change this file's letters…\"", opens: "the same list, by keyboard; only with such a file in front", new: true },
        EntryPoint { place: "⌘↵ on a statement with guessed letters, yours or an agent's", opens: "the same bar, saying it wasn't sent", new: true },
        EntryPoint { place: "typing a letter the file can't hold", opens: "the bar that says it wasn't saved; it goes when the letter does", new: true },
        EntryPoint { place: "Save as…", opens: "unchanged, and writes UTF-8", new: false },
    ],
    size: (1320., 1010.),
    root: "file-letters",
    render,
};

const MUNICH: &[&str] = &["-- Customers in München and Geneva", "SELECT id, name, city", "FROM customers", "WHERE name = 'Zoë' OR city = 'München';"];
/// A letter Western European has no place for.
const ARROW: &[&str] = &["-- Customers in München → Geneva", "SELECT id, name, city", "FROM customers", "WHERE name = 'Zoë' OR city = 'München';"];
/// One file, as guessed and as chosen.
const MOSCOW_WRONG: &[&str] = &["SELECT id, total", "FROM orders", "WHERE city = 'Ìîñêâà'", "  AND customer = 'Àííà';"];
const MOSCOW: &[&str] = &["SELECT id, total", "FROM orders", "WHERE city = 'Москва'", "  AND customer = 'Анна';"];
/// The same words read the other ways that can read the file.
const OTHERS: [(&str, &str); 4] =
    [("Москва, Анна", "Cyrillic · Windows-1251"), ("Ěîńęâŕ, Ŕííŕ", "Central European · Windows-1250"), ("Μξρκβΰ, ΐννΰ", "Greek · Windows-1253"), ("ÃÓÒÍ‚‡, ¿ÌÌ‡", "Western European · old Mac")];

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// The question, after what brought it up.
fn asks(id: &str, words: &'static str, open: bool) -> AnyElement {
    let others = Button::new(key(id, "others")).outline().xsmall().label("Other letters").dropdown_caret(true);
    let others = if open { others.accessibility_label("Other letters, open") } else { others };
    Band::sub_header(key(id, "bar"))
        .tone(Tone::Warning)
        .as_bar()
        .words(words, None)
        .child(div().flex_none().child(Button::new(key(id, "right")).outline().xsmall().label("They’re right")))
        .child(div().flex_none().child(others))
        .into_any_element()
}

/// The list under "Other letters"; the first is under the pointer.
fn list(id: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(key(id, "list"))
        .test_support()
        .absolute()
        .top(rems(0.2))
        .right(rems(0.75))
        .w(rems(25.))
        .p_1()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .shadow_md()
        .children(OTHERS.iter().enumerate().map(|(n, (read, name))| MenuRow::new(key(id, &format!("other-{n}")), *read).hint(*name).highlighted(n == 0)))
        .into_any_element()
}

/// The status bar's right end; `letters`: how the file is written, once that
/// is no question in this tab.
fn status(id: &str, letters: Option<&'static str>, saved: bool, lines: &[&str], cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let segment = |text: SharedString| div().flex_none().px_2().text_xs().text_color(muted).child(text);
    let column = lines.last().map_or(0, |line| line.chars().count()) + 1;
    let letters = letters.map(|name| Button::new(key(id, "letters")).ghost().xsmall().label(name).text_color(muted));
    StatusBar::new()
        .child(h_flex().w_full().min_w_0().child(segment("Shop".into())))
        .children(letters.map(|button| div().flex_none().child(button)))
        .children(saved.then(|| segment("Saved".into())))
        .child(segment(format!("Ln {}, Col {column}", lines.len()).into()))
        .into_any_element()
}

/// The file's tab under its path: the bar, the text, the status bar.
struct File {
    id: &'static str,
    width: f32,
    bar: Option<AnyElement>,
    lines: &'static [&'static str],
    /// The list is open.
    choosing: bool,
    letters: Option<&'static str>,
    saved: bool,
}

const WIDE: f32 = 41.;

impl File {
    fn new(id: &'static str, lines: &'static [&'static str]) -> Self {
        Self { id, width: WIDE, bar: None, lines, choosing: false, letters: None, saved: true }
    }

    fn draw(self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let end = (self.lines.len() - 1, self.lines[self.lines.len() - 1].len());
        let text = div().relative().w_full().h(rems(if self.choosing { 8.4 } else { 6.4 })).child(code(self.id, self.lines, Some(end), cx)).children(self.choosing.then(|| list(self.id, cx)));
        v_flex()
            .id(self.id)
            .flex_none()
            .w(rems(self.width))
            .overflow_hidden()
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .children(self.bar)
            .child(text)
            .child(status(self.id, self.letters, self.saved, self.lines, cx))
            .into_any_element()
    }
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    const GUESSED: &str = "Jnana guessed this file’s letters. Are these right: München, Zoë?";
    let guess = File { bar: Some(asks("fl-guess", GUESSED, false)), ..File::new("fl-guess", MUNICH) };
    let wrong = "Jnana guessed this file’s letters. Are these right: Ìîñêâà, Àííà?";
    let choosing = File { bar: Some(asks("fl-choosing", wrong, true)), choosing: true, ..File::new("fl-choosing", MOSCOW_WRONG) };
    let chosen = File { letters: Some("Cyrillic"), ..File::new("fl-chosen", MOSCOW) };
    let known = File { letters: Some("UTF-16"), ..File::new("fl-known", MUNICH) };
    let held = "Not sent: this statement has letters Jnana guessed. Are these right: München, Zoë?";
    let held = File { bar: Some(asks("fl-held", held, false)), ..File::new("fl-held", MUNICH) };
    let agent = "LedgerBot’s statement wasn’t sent: it has letters Jnana guessed. Are these right: München, Zoë?";
    let agent = File { bar: Some(asks("fl-agent", agent, false)), ..File::new("fl-agent", MUNICH) };
    let not_saved = Band::sub_header("fl-letter-bar")
        .tone(Tone::Danger)
        .as_bar()
        .words("Not saved: Western European has no “→” (line 1). UTF-8 has every letter.", None)
        .child(div().flex_none().child(Button::new("fl-letter-utf8").outline().xsmall().label("Change file to UTF-8")))
        .into_any_element();
    let letter = File { bar: Some(not_saved), letters: Some("Western European"), saved: false, ..File::new("fl-letter", ARROW) };
    let narrow = File { width: 27., bar: Some(asks("fl-narrow", GUESSED, false)), ..File::new("fl-narrow", MUNICH) };
    let column = || v_flex().flex_none().gap(rems(1.));
    h_flex()
        .id(FILE_LETTERS.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.6))
        .child(
            column()
                .child(part("fl-h-guess", "Opened: the letters are a guess", guess.draw(cx)))
                .child(part("fl-h-choosing", "A wrong guess, choosing others", choosing.draw(cx)))
                .child(part("fl-h-chosen", "Chosen, or said to be right", chosen.draw(cx)))
                .child(part("fl-h-known", "Known for certain", known.draw(cx))),
        )
        .child(
            column()
                .child(part("fl-h-held", "Run before the answer", held.draw(cx)))
                .child(part("fl-h-agent", "Run by an agent before the answer", agent.draw(cx)))
                .child(part("fl-h-letter", "A letter this file can’t hold", letter.draw(cx)))
                .child(part("fl-h-narrow", "A narrow tab", narrow.draw(cx))),
        )
        .test_support()
        .into_any_element()
}
