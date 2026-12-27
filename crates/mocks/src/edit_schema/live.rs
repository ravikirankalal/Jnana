//! The first state of board `edit-schema`, which can be used: cells are edited
//! with the keys of the grid, types, keys and columns are chosen from a list,
//! lines are dropped at their end or from their menu, each kind of key has its
//! tab, and what runs is reviewed and applied in the panel at the right. Only
//! what it takes to judge the page by hand; nothing is sent.
//!
//! Not here: how it looks (`jnana_ui::system`), the table, its SQL and what
//! will be refused (`draft`), which types fit (`fits`), the other states (the
//! parent), and the page's real rules (docs/PHASE35.md).

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveUp, OutdentInline};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_ui::actions::{DRAFT_BOX_CONTEXT, ToggleDetails};
use jnana_ui::system::{
    ApplyBar, ChangePlan, CommitGuard, DraftCell, DraftRow, DraftShare, DraftSheet, DraftStatus, DraftTitle, DraftWidths, MarkKind, OpenCell, PickList, PlanStep,
    SheetTabs, Tone, TypeFamily,
};

use super::draft::{At, COMMENT, DEFAULT, Draft, KEY, KIND, Kind, METHODS, NAME, NOT_NULL, RULES, Refusal, Sheet, TABS, TARGET, TARGETS, at, split_type};
use super::fits::{Fit, fit};
use super::{
    ALL_OR_NOTHING, AROUND, BEGIN, CHOOSING, COMMIT, FIT_WORDS, Middle, PANEL, PANEL_LEAST, PANEL_MOST, REST, Runs, TYPING, column_headings, comment_cell,
    default_cell, key_headings, key_tabs, key_words, middle, panel, part, tabs, target_cell,
};

const ID: &str = "es-live-page";

/// A few of the server's types.
const TYPES: [(&str, &str); 18] = [
    ("text", "any length"),
    ("integer", "whole, to 2 billion"),
    ("bigint", "whole, larger"),
    ("smallint", "whole, to 32,767"),
    ("numeric", "exact, any size"),
    ("numeric(p,s)", "exact, p digits with s after the point"),
    ("double precision", "approximate"),
    ("boolean", "true or false"),
    ("date", "a day"),
    ("time", "a time of day"),
    ("timestamptz", "a moment, with time zone"),
    ("timestamp", "date and time, no zone"),
    ("interval", "a length of time"),
    ("uuid", "a unique id"),
    ("jsonb", "JSON, searchable"),
    ("varchar", "text, any length"),
    ("varchar(n)", "text, n characters at most"),
    ("char(n)", "exactly n characters"),
];
/// End an entry that isn't whole until numbers are typed for them.
const NUMBERS: [&str; 2] = ["(n)", "(p,s)"];

const UNPOINTED: &str = "Choose what it points to.";

/// What a cell of a key's line says.
#[derive(Clone, Copy, PartialEq)]
enum KeyPart {
    Over,
    Condition,
    Target,
    Rule,
    Method,
    Name,
}

/// The cells of a kind's lines, as [`key_headings`] names them.
fn key_parts(kind: Kind) -> &'static [KeyPart] {
    match kind {
        Kind::Foreign => &[KeyPart::Over, KeyPart::Target, KeyPart::Rule, KeyPart::Name],
        Kind::Index => &[KeyPart::Over, KeyPart::Method, KeyPart::Name],
        Kind::Unique | Kind::Primary => &[KeyPart::Over, KeyPart::Name],
        Kind::Check => &[KeyPart::Condition, KeyPart::Name],
    }
}

/// What is offered under a cell.
#[derive(Clone, Copy, PartialEq)]
enum List {
    Types,
    Targets,
    Rules,
    Methods,
    Columns,
}

/// What a cell takes from the user.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    Text,
    Chosen(List),
    /// On or off.
    Turn,
    Nothing,
}

/// The cell being typed into, and what is offered under it.
struct Field {
    input: Entity<InputState>,
    /// Its text is the user's, not the cell's any more.
    typed: bool,
    listed: bool,
    lit: Option<usize>,
    _heard: Subscription,
}

/// An entry of the list under a cell.
struct Offer {
    group: String,
    label: String,
    detail: String,
    family: Option<TypeFamily>,
    fits: bool,
}

/// What was applied: the table before it, what was wanted, and the statement
/// that was refused.
struct Ran {
    base: Draft,
    draft: Draft,
    failed: Option<usize>,
}

pub(super) struct Live {
    /// The table as the server has it.
    base: Draft,
    draft: Draft,
    /// What the draft was before each change, and after each one taken back;
    /// the nearest at the end.
    before: Vec<Draft>,
    after: Vec<Draft>,
    at: At,
    /// The kind whose tab is in front.
    front: Kind,
    field: Option<Field>,
    /// The selected line was just added, and goes again if it is left empty.
    pending: bool,
    /// Why something at a cell wasn't done.
    says: Option<(At, String)>,
    panel: bool,
    width: Option<Pixels>,
    share: DraftShare,
    guard: bool,
    ran: Option<Ran>,
    /// Of the columns, and of each tab's table.
    widths: [DraftWidths; 5],
    focus: FocusHandle,
}

/// What stands before the last part of "a, b", and that part.
fn last_part(text: &str) -> (&str, &str) {
    match text.rfind(',') {
        Some(comma) => (&text[..=comma], text[comma + 1..].trim()),
        None => ("", text.trim()),
    }
}

fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

impl Live {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            base: Draft::orders(),
            draft: Draft::orders(),
            before: Vec::new(),
            after: Vec::new(),
            at: at(Sheet::Columns, 0, NAME),
            front: Kind::Foreign,
            field: None,
            pending: false,
            says: None,
            panel: false,
            width: None,
            share: DraftShare::default(),
            guard: false,
            ran: None,
            widths: Default::default(),
            focus: cx.focus_handle(),
        }
    }

    // --- changing -----------------------------------------------------------

    /// The draft becomes `draft`, as one step of undo.
    fn change_to(&mut self, draft: Draft, cx: &mut Context<Self>) {
        cx.notify();
        if draft == self.draft {
            return;
        }
        self.before.push(std::mem::replace(&mut self.draft, draft));
        self.after.clear();
        (self.says, self.ran, self.guard) = (None, None, false);
        self.settle();
    }

    fn change(&mut self, cx: &mut Context<Self>, with: impl FnOnce(&mut Draft)) {
        let mut draft = self.draft.clone();
        with(&mut draft);
        self.change_to(draft, cx);
    }

    fn undo(&mut self, back: bool, cx: &mut Context<Self>) {
        let (from, to) = if back { (&mut self.before, &mut self.after) } else { (&mut self.after, &mut self.before) };
        let Some(draft) = from.pop() else { return };
        to.push(std::mem::replace(&mut self.draft, draft));
        (self.ran, self.guard, self.pending) = (None, false, false);
        self.settle();
        cx.notify();
    }

    /// The selection stays on a line that is there.
    fn settle(&mut self) {
        if self.lines(self.at.sheet) == 0 {
            self.at = at(Sheet::Columns, 0, NAME);
        }
        self.at.row = self.at.row.min(self.lines(self.at.sheet).saturating_sub(1));
        self.at.cell = self.at.cell.min(self.stops(self.at.sheet).end - 1);
    }

    /// Takes away a line that never got what makes it one, as if it was never
    /// added.
    fn forget_pending(&mut self) {
        if std::mem::take(&mut self.pending)
            && let Some(before) = self.before.pop()
        {
            self.draft = before;
            self.settle();
        }
    }

    fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(cx, |draft| _ = draft.add_column());
        self.at = at(Sheet::Columns, self.draft.cols.len() - 1, NAME);
        self.pending = true;
        self.open(None, false, window, cx);
    }

    /// A new key of the kind in front, its columns offered at once: it is
    /// nothing without them.
    fn add_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.front;
        self.change(cx, |draft| _ = draft.add_key(kind, Vec::new()));
        self.at = at(Sheet::Keys(kind), self.lines(Sheet::Keys(kind)) - 1, 0);
        self.pending = true;
        self.open(None, true, window, cx);
    }

    fn index_on(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(uid) = self.draft.cols.get(row).map(|col| col.uid) else { return };
        self.change(cx, |draft| _ = draft.add_key(Kind::Index, vec![uid]));
        self.front = Kind::Index;
        self.at = at(Sheet::Keys(Kind::Index), self.lines(Sheet::Keys(Kind::Index)) - 1, 0);
    }

    /// Space or a click on Key or Not null.
    fn turn(&mut self, cx: &mut Context<Self>) {
        let here = self.at;
        let Some(uid) = self.draft.cols.get(here.row).map(|col| col.uid) else { return };
        let primary = self.draft.is_primary(uid);
        if here.cell == NOT_NULL {
            if primary {
                self.says = Some((here, "A primary key is always not null.".into()));
                return cx.notify();
            }
            return self.change(cx, |draft| draft.cols[here.row].not_null = !draft.cols[here.row].not_null);
        }
        let had = self.base.keys.iter().find(|key| key.kind == Kind::Primary).cloned();
        self.change(cx, |draft| {
            let Some(place) = draft.keys.iter().position(|key| key.kind == Kind::Primary) else {
                draft.add_key(Kind::Primary, vec![uid]);
                return;
            };
            if draft.keys[place].dropped {
                (draft.keys[place].dropped, draft.keys[place].over) = (false, vec![uid]);
            } else if !primary {
                draft.keys[place].over.push(uid);
            } else {
                draft.keys[place].over.retain(|over| *over != uid);
                if draft.keys[place].over.is_empty() {
                    match had {
                        Some(had) if draft.keys[place].was => draft.keys[place] = super::draft::Key { dropped: true, ..had },
                        _ => _ = draft.keys.remove(place),
                    }
                }
            }
        });
    }

    /// The line goes: as the server has it, what else was changed in it is
    /// gone from the draft. One the server doesn't have just goes.
    fn drop_line(&mut self, line: At, cx: &mut Context<Self>) {
        let (base, place) = (self.base.clone(), self.place(line));
        self.change(cx, |draft| match line.sheet {
            Sheet::Title => {}
            Sheet::Columns => {
                let Some(uid) = draft.cols.get(line.row).map(|col| col.uid) else { return };
                match base.col(uid) {
                    Some(was) => draft.cols[line.row] = super::draft::Col { dropped: true, ..was.clone() },
                    None => {
                        draft.cols.remove(line.row);
                        draft.keys.retain(|key| key.was || !key.over.contains(&uid));
                    }
                }
            }
            Sheet::Keys(_) => {
                let Some(place) = place else { return };
                match base.key(draft.keys[place].uid) {
                    Some(was) => draft.keys[place] = super::draft::Key { dropped: true, ..was.clone() },
                    None => _ = draft.keys.remove(place),
                }
            }
        });
    }

    /// Takes back all that was changed in a line.
    fn take_back(&mut self, line: At, cx: &mut Context<Self>) {
        let (base, place) = (self.base.clone(), self.place(line));
        // An added column goes, and what was made on it.
        if line.sheet == Sheet::Columns && self.draft.cols.get(line.row).is_some_and(|col| !col.was) {
            return self.drop_line(line, cx);
        }
        self.change(cx, |draft| match line.sheet {
            Sheet::Title => {}
            Sheet::Columns => {
                let Some(was) = draft.cols.get(line.row).and_then(|col| base.col(col.uid)) else { return };
                draft.cols[line.row] = was.clone();
                // What it points to is a cell of its line.
                draft.point(was.uid, "");
                if let Some(key) = base.foreign(was.uid) {
                    draft.keys.retain(|other| other.uid != key.uid);
                    draft.keys.insert(0, key.clone());
                }
            }
            Sheet::Keys(_) => {
                let Some(place) = place else { return };
                let Some(was) = base.key(draft.keys[place].uid) else {
                    draft.keys.remove(place);
                    return;
                };
                draft.keys[place] = was.clone();
                // One that went with its column comes back with it.
                for col in &mut draft.cols {
                    if col.dropped && was.over.contains(&col.uid)
                        && let Some(had) = base.col(col.uid)
                    {
                        *col = had.clone();
                    }
                }
            }
        });
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.field = None;
        self.forget_pending();
        self.change_to(self.base.clone(), cx);
    }

    // --- what the cells hold ------------------------------------------------

    fn lines(&self, sheet: Sheet) -> usize {
        match sheet {
            Sheet::Title => 1,
            Sheet::Columns => self.draft.cols.len(),
            Sheet::Keys(kind) => self.draft.of(kind).len(),
        }
    }

    /// The cells of a sheet Tab can stop at.
    fn stops(&self, sheet: Sheet) -> std::ops::Range<usize> {
        match sheet {
            Sheet::Title => 0..2,
            Sheet::Columns => NAME..COMMENT + 1,
            Sheet::Keys(kind) => 0..key_parts(kind).len(),
        }
    }

    /// The place among all keys of the one in this line.
    fn place(&self, line: At) -> Option<usize> {
        match line.sheet {
            Sheet::Keys(kind) => self.draft.of(kind).get(line.row).copied(),
            _ => None,
        }
    }

    /// What a key's cell says, and its key.
    fn key_cell(&self, at: At) -> Option<(&super::draft::Key, KeyPart)> {
        let Sheet::Keys(kind) = at.sheet else { return None };
        Some((&self.draft.keys[self.place(at)?], *key_parts(kind).get(at.cell)?))
    }

    fn takes(&self, at: At) -> Takes {
        match at.sheet {
            Sheet::Title => Takes::Text,
            Sheet::Columns => match (self.draft.cols.get(at.row).is_some_and(|col| !col.dropped), at.cell) {
                (false, _) => Takes::Nothing,
                (_, KEY | NOT_NULL) => Takes::Turn,
                (_, KIND) => Takes::Chosen(List::Types),
                (_, TARGET) => Takes::Chosen(List::Targets),
                _ => Takes::Text,
            },
            Sheet::Keys(_) => match self.key_cell(at) {
                None => Takes::Nothing,
                Some((key, _)) if self.draft.is_gone(key) => Takes::Nothing,
                Some((_, KeyPart::Over)) => Takes::Chosen(List::Columns),
                Some((_, KeyPart::Target)) => Takes::Chosen(List::Targets),
                Some((_, KeyPart::Rule)) => Takes::Chosen(List::Rules),
                Some((_, KeyPart::Method)) => Takes::Chosen(List::Methods),
                Some((_, KeyPart::Condition | KeyPart::Name)) => Takes::Text,
            },
        }
    }

    /// The text of a cell, as it opens.
    fn text(&self, at: At) -> String {
        let draft = &self.draft;
        match (at.sheet, at.cell) {
            (Sheet::Title, 0) => draft.name.clone(),
            (Sheet::Title, _) => draft.comment.clone(),
            (Sheet::Columns, cell) => match draft.cols.get(at.row) {
                Some(col) if cell == TARGET => draft.foreign(col.uid).map(|key| key.target.clone()).unwrap_or_default(),
                Some(col) => col.text[cell].clone(),
                None => String::new(),
            },
            (Sheet::Keys(_), _) => match self.key_cell(at) {
                None => String::new(),
                Some((key, KeyPart::Over)) => draft.over(key),
                Some((key, KeyPart::Condition)) => draft.condition(&self.base, key),
                Some((key, KeyPart::Target)) => key.target.clone(),
                Some((key, KeyPart::Rule)) => RULES[key.rule].0.into(),
                Some((key, KeyPart::Method)) => METHODS[key.method].0.into(),
                Some((key, KeyPart::Name)) => draft.key_name(key),
            },
        }
    }

    /// The draft with `value` in a cell, or why it can't be there.
    fn written(&self, at: At, value: &str) -> Result<Draft, String> {
        let mut draft = self.draft.clone();
        let had = self.text(at);
        let needed = |what: &str| format!("{what}, so it is {had} again.");
        let target = |value: &str| match TARGETS.iter().find(|(column, ..)| *column == value) {
            None if !value.is_empty() => Err(format!("No key can point to “{value}”: it isn’t a table’s primary key or a unique column.")),
            found => Ok(found),
        };
        match at.sheet {
            Sheet::Title => match (at.cell, value) {
                (0, "") => return Err(needed("A table needs a name")),
                (0, _) => draft.name = value.into(),
                _ => draft.comment = value.into(),
            },
            Sheet::Columns => match at.cell {
                KIND => {
                    let (kind, not_null, default) = split_type(value);
                    if kind.is_empty() {
                        return Err(needed("A column needs a type"));
                    }
                    if NUMBERS.iter().any(|numbers| kind.ends_with(numbers)) {
                        return Err(needed(&format!("{kind} needs its numbers")));
                    }
                    let col = &mut draft.cols[at.row];
                    (col.text[KIND], col.chosen) = (kind, true);
                    col.not_null |= not_null;
                    if let Some(default) = default {
                        col.text[DEFAULT] = default;
                    }
                }
                TARGET => {
                    let found = target(value)?;
                    let uid = draft.cols[at.row].uid;
                    draft.point(uid, value);
                    // A new column is of the type it points to, unless the
                    // user chose one.
                    if let Some((_, kind, _)) = found.filter(|_| !draft.cols[at.row].chosen) {
                        draft.cols[at.row].text[KIND] = kind.to_string();
                    }
                }
                NAME if value.is_empty() => return Err(needed("A column needs a name")),
                cell => draft.cols[at.row].text[cell] = value.into(),
            },
            Sheet::Keys(_) => {
                let (Some(place), Some((_, part))) = (self.place(at), self.key_cell(at)) else { return Ok(draft) };
                match part {
                    KeyPart::Over if value.is_empty() => return Err(needed("It needs a column")),
                    KeyPart::Over => draft.keys[place].over = draft.columns_named(value).map_err(|name| format!("The table has no column called “{name}”."))?,
                    KeyPart::Condition if value.is_empty() => return Err(needed("A check needs a condition")),
                    KeyPart::Condition => draft.keys[place].condition = value.into(),
                    KeyPart::Target if value.is_empty() => return Err(UNPOINTED.into()),
                    KeyPart::Target => {
                        target(value)?;
                        draft.keys[place].target = value.into();
                    }
                    KeyPart::Rule => {
                        let low = value.to_lowercase();
                        // Its words, or the server's own.
                        let rule = RULES.iter().position(|(label, words, _)| label.to_lowercase() == low || *words == low || (!low.is_empty() && label.to_lowercase().contains(&format!("({low}"))));
                        draft.keys[place].rule = rule.ok_or("On delete is one of: refuse, delete too, set to nothing.")?;
                    }
                    KeyPart::Method => draft.keys[place].method = METHODS.iter().position(|(name, _)| *name == value).ok_or("It is one of: btree, hash, gin, gist, brin.")?,
                    KeyPart::Name => draft.keys[place].name = value.into(),
                }
            }
        }
        Ok(draft)
    }

    // --- typing -------------------------------------------------------------

    /// Opens the selected cell, holding `typed` in place of its value; `listed`
    /// with what it can be filled with.
    fn open(&mut self, typed: Option<String>, listed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let takes = self.takes(self.at);
        if !matches!(takes, Takes::Text | Takes::Chosen(_)) {
            return cx.notify();
        }
        self.says.take_if(|(cell, _)| *cell != self.at);
        let shown = if typed.is_none() { self.text(self.at) } else { String::new() };
        let more = matches!(takes, Takes::Chosen(List::Columns)) && !shown.is_empty();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(shown));
        let heard = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.heard(window, cx),
            InputEvent::Blur => _ = this.keep(cx),
            _ => {}
        });
        self.field = Some(Field { input: input.clone(), typed: false, listed: listed && matches!(takes, Takes::Chosen(_)), lit: None, _heard: heard });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            match typed {
                // Typed in, so that the caret stands after it.
                Some(typed) => input.replace(SharedString::from(typed), window, cx),
                // An index opens to be added to, not to be typed over.
                None if more => {
                    let end = input.value().len();
                    input.set_selected_range(end..end, cx);
                }
                None => input.select_all(window, cx),
            }
        });
        cx.notify();
    }

    fn typed(&self, cx: &App) -> String {
        self.field.as_ref().map(|field| field.input.read(cx).value().to_string()).unwrap_or_default()
    }

    /// Puts `text` in the open field, the caret after it or `selected` marked.
    fn fill(&mut self, text: String, selected: Option<std::ops::Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &mut self.field else { return };
        field.typed = true;
        let end = text.len();
        field.input.clone().update(cx, |input, cx| {
            input.set_value(SharedString::from(text), window, cx);
            input.set_selected_range(selected.unwrap_or(end..end), cx);
        });
    }

    /// The text changed: the list follows it, its best match lit. A comma
    /// takes what was lit and asks for the next.
    fn heard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let takes = self.takes(self.at);
        let columns = takes == Takes::Chosen(List::Columns);
        if columns && let Some(done) = self.typed(cx).strip_suffix(',').map(str::to_string) {
            let (before, name) = last_part(&done);
            let best = self.columns_like(before, name).into_iter().next().filter(|_| !name.is_empty() && self.draft.columns_named(name).is_err());
            if let Some(best) = best {
                self.fill(format!("{}{}{best}, ", before, if before.is_empty() { "" } else { " " }), None, window, cx);
            }
        }
        let text = self.typed(cx);
        let part = if columns { last_part(&text).1 } else { text.trim() };
        let typed = part.to_lowercase();
        let Some(field) = &mut self.field else { return };
        (field.typed, field.listed) = (true, matches!(takes, Takes::Chosen(_)));
        // What is typed whole; else the first, and those that fit come first.
        let offers = self.offers(cx);
        let best = if typed.is_empty() { None } else { offers.iter().position(|offer| offer.label.to_lowercase() == typed).or((!offers.is_empty()).then_some(0)) };
        if let Some(field) = &mut self.field {
            field.lit = best;
        }
        cx.notify();
    }

    /// The table's columns with `part` in their name, but those in `before`.
    fn columns_like(&self, before: &str, part: &str) -> Vec<String> {
        let (taken, part) = (before.to_lowercase(), part.to_lowercase());
        let taken: Vec<&str> = taken.split(',').map(str::trim).collect();
        let names = self.draft.cols.iter().filter(|col| !col.dropped).map(|col| col.text[NAME].clone());
        names.filter(|name| !name.is_empty() && name.to_lowercase().contains(&part) && !taken.contains(&name.to_lowercase().as_str())).collect()
    }

    /// The types for a column. With values in it: what fits, what depends on
    /// them, what the server won't do, in this order.
    fn types_for(&self, col: &super::draft::Col, typed: &str) -> Vec<Offer> {
        // The column's own, those used beside it, the others.
        let mut types: Vec<(String, String, bool)> = Vec::new();
        let old = self.base.col(col.uid).map(|old| old.text[KIND].clone());
        if let Some(old) = &old {
            types.push((old.clone(), "now".into(), true));
        }
        for other in self.draft.cols.iter().filter(|other| other.uid != col.uid && !other.dropped && !other.text[KIND].is_empty()) {
            if types.iter().all(|(kind, ..)| *kind != other.text[KIND]) {
                types.push((other.text[KIND].clone(), other.text[NAME].clone(), true));
            }
        }
        for (kind, words) in TYPES {
            if types.iter().all(|(other, ..)| other != kind) {
                types.push((kind.into(), words.into(), false));
            }
        }
        types.retain(|(kind, ..)| kind.starts_with(typed));
        let mut offers: Vec<(usize, Offer)> = types
            .into_iter()
            .map(|(label, words, used)| {
                let family = Some(TypeFamily::of(&label));
                let (group, detail) = match old.as_deref().map(|old| fit(old, &label)) {
                    None => (usize::from(!used), words),
                    Some(Fit::Fits) => (0, words),
                    Some(Fit::Depends(how)) => (1, how.into()),
                    Some(Fit::Cannot(why)) => (2, why.into()),
                    Some(Fit::Unknown) => (1, "the server decides".into()),
                };
                let groups = if old.is_some() { FIT_WORDS } else { ["In this table", "Types", ""] };
                (group, Offer { group: groups[group].into(), label, detail, family, fits: old.is_none() || group < 2 })
            })
            .collect();
        offers.sort_by_key(|(group, _)| *group);
        offers.into_iter().map(|(_, offer)| offer).collect()
    }

    /// What the open cell can be filled with, as far as it is typed.
    fn offers(&self, cx: &App) -> Vec<Offer> {
        let (Some(field), Takes::Chosen(list)) = (self.field.as_ref().filter(|field| field.listed), self.takes(self.at)) else { return Vec::new() };
        let text = self.typed(cx);
        let typed = if field.typed { text.trim().to_lowercase() } else { String::new() };
        let offer = |group: &str, label: &str, detail: &str| Offer { group: group.into(), label: label.into(), detail: detail.into(), family: None, fits: true };
        // The column a type or a target is for: of its line, or the key's only
        // one.
        let col = match self.at.sheet {
            Sheet::Columns => self.draft.cols.get(self.at.row),
            _ => self.key_cell(self.at).and_then(|(key, _)| if let [uid] = key.over.as_slice() { self.draft.col(*uid) } else { None }),
        };
        match list {
            List::Types => col.map(|col| self.types_for(col, &typed)).unwrap_or_default(),
            List::Targets => {
                // A new column takes the type of what it points to.
                let kind = col.filter(|col| col.chosen).map(|col| (col.text[KIND].as_str(), col.text[NAME].as_str()));
                let (alike, others): (Vec<_>, Vec<_>) = TARGETS.iter().partition(|(_, to, _)| kind.is_none_or(|(kind, _)| *to == kind));
                let group = match (kind, col) {
                    (Some((kind, name)), _) => format!("{kind}, like {name}"),
                    (None, Some(_)) => "Its type comes with it".to_string(),
                    (None, None) => "One column each".to_string(),
                };
                let mut offers: Vec<Offer> = alike.into_iter().map(|(column, to, key)| Offer { family: Some(TypeFamily::of(to)), ..offer(&group, column, key) }).collect();
                offers.extend(others.into_iter().map(|(column, to, _)| Offer { family: Some(TypeFamily::of(to)), fits: false, ..offer("Of another type", column, &format!("is {to}")) }));
                offers.retain(|offer| offer.label.contains(&typed));
                offers
            }
            List::Rules => RULES.iter().filter(|(label, ..)| label.to_lowercase().contains(&typed)).map(|(label, ..)| offer("When the row it points to is deleted", label, "")).collect(),
            List::Methods => METHODS.iter().filter(|(name, _)| name.starts_with(&typed)).map(|(name, words)| offer("How it is kept", name, words)).collect(),
            List::Columns => {
                let (before, part) = last_part(&text);
                // Untouched, what it holds stays and the others are offered.
                let (before, part) = if field.typed { (before, part) } else { (text.as_str(), "") };
                let names = self.columns_like(before, part).into_iter();
                names
                    .map(|name| {
                        let kind = self.draft.cols.iter().find(|col| col.text[NAME] == name).map(|col| col.text[KIND].clone()).unwrap_or_default();
                        Offer { family: Some(TypeFamily::of(&kind)), ..offer("Columns", &name, &kind) }
                    })
                    .collect()
            }
        }
    }

    /// Fills the field with an entry; its list goes. `false` for one that isn't
    /// whole yet: the field stays, what is to be typed selected.
    fn take(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(label) = self.offers(cx).into_iter().nth(ix).map(|offer| offer.label) else { return true };
        let text = self.typed(cx);
        let typed = self.field.as_ref().is_some_and(|field| field.typed);
        let filled = match self.takes(self.at) {
            Takes::Chosen(List::Columns) => {
                // An untouched value is added to.
                let before = if typed { last_part(&text).0.trim_end_matches([',', ' ']) } else { text.trim_end_matches([',', ' ']) };
                if before.is_empty() { label } else { format!("{before}, {label}") }
            }
            _ => label,
        };
        let numbers = NUMBERS.iter().find(|numbers| filled.ends_with(*numbers)).map(|numbers| filled.len() - numbers.len() + 1..filled.len() - 1);
        let whole = numbers.is_none();
        self.fill(filled, numbers, window, cx);
        if let Some(field) = &mut self.field {
            (field.listed, field.lit) = (false, None);
        }
        cx.notify();
        whole
    }

    /// A click on an entry keeps it; in an index it asks for the next.
    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let columns = self.takes(self.at) == Takes::Chosen(List::Columns);
        if !self.take(ix, window, cx) {
            return;
        }
        if columns {
            let text = self.typed(cx);
            self.fill(format!("{text}, "), None, window, cx);
            if let Some(field) = &mut self.field {
                field.listed = true;
                let input = field.input.clone();
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            return;
        }
        self.keep(cx);
        self.focus.focus(window, cx);
    }

    /// Keeps what was typed; `false` where that can't be, which the cell then
    /// says. A new line left empty goes again.
    fn keep(&mut self, cx: &mut Context<Self>) -> bool {
        if self.field.is_none() {
            return true;
        }
        let typed = self.typed(cx).trim().to_string();
        self.field = None;
        cx.notify();
        let here = self.at;
        let value = if self.takes(here) == Takes::Chosen(List::Columns) { typed.trim_end_matches([',', ' ']).to_string() } else { typed };
        if self.pending && value.is_empty() {
            self.forget_pending();
            return true;
        }
        if !self.pending && value == self.text(here) {
            return true;
        }
        match self.written(here, &value) {
            // Adding a line and filling it are one change.
            Ok(draft) if self.pending => (self.draft, self.pending) = (draft, false),
            Ok(draft) => self.change_to(draft, cx),
            Err(why) => {
                self.says = Some((here, why));
                return false;
            }
        }
        true
    }

    /// Esc: closes the list alone; without one, drops what was typed.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choosing = !self.offers(cx).is_empty();
        // A new index has nothing but its list: it goes with it.
        let empty = self.pending && self.typed(cx).trim().is_empty();
        if let Some(field) = self.field.as_mut().filter(|_| choosing && !empty) {
            (field.listed, field.lit) = (false, None);
        } else {
            self.field = None;
            self.forget_pending();
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    // --- moving -------------------------------------------------------------

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lit = self.field.as_ref().filter(|field| field.listed).and_then(|field| field.lit);
        if lit.is_some_and(|lit| !self.take(lit, window, cx)) {
            return;
        }
        let foreign = Sheet::Keys(Kind::Foreign);
        let (is_new, count) = (self.pending && self.at.sheet == foreign, self.lines(foreign));
        self.step(true, true, window, cx);
        // A foreign key is nothing without what it points to: on to that.
        if is_new && !self.pending && self.lines(foreign) == count {
            self.at.cell = 1;
            self.open(None, true, window, cx);
        }
    }

    /// Selects a cell and opens it, without its list; one that is turned is
    /// only selected.
    fn go_on(&mut self, to: At, window: &mut Window, cx: &mut Context<Self>) {
        self.at = to;
        self.focus.focus(window, cx);
        self.open(None, false, window, cx);
    }

    /// Keeps, and goes to the cell below (or above), as in the grid; after the
    /// last column a new one.
    fn step(&mut self, down: bool, adds: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.lines(self.at.sheet);
        let kept = self.keep(cx);
        self.focus.focus(window, cx);
        // A new line that went again: the keyboard stays.
        if !kept || self.lines(self.at.sheet) < count {
            return;
        }
        let here = self.at;
        if here.sheet == Sheet::Title {
            if down {
                self.at = at(Sheet::Columns, 0, NAME);
            }
            return;
        }
        let mut lines: Box<dyn Iterator<Item = usize>> = if down { Box::new(here.row + 1..count) } else { Box::new((0..here.row).rev()) };
        if let Some(row) = lines.find(|row| self.takes(At { row: *row, ..here }) != Takes::Nothing) {
            self.go_on(At { row, ..here }, window, cx);
        } else if adds && down && here.sheet == Sheet::Columns {
            self.add_column(window, cx);
        }
    }

    /// An arrow while typing: moves in the list, opens it, else goes to the
    /// line beside.
    fn arrow(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if down && matches!(self.takes(self.at), Takes::Chosen(_)) && let Some(field) = &mut self.field {
            field.listed = true;
        }
        let count = self.offers(cx).len();
        let Some(field) = self.field.as_mut().filter(|_| count > 0) else { return self.step(down, false, window, cx) };
        field.lit = Some(match (field.lit, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(lit), true) => (lit + 1) % count,
            (Some(lit), false) => (lit + count - 1) % count,
        });
        cx.notify();
    }

    /// Tab: the next cell that takes something, on the next line after the
    /// last one; past the sheet's end the field closes.
    fn aside(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let lit = self.field.as_ref().filter(|field| field.listed).and_then(|field| field.lit);
        if lit.is_some_and(|lit| !self.take(lit, window, cx)) {
            return;
        }
        let count = self.lines(self.at.sheet);
        let kept = self.keep(cx);
        self.focus.focus(window, cx);
        if !kept || self.lines(self.at.sheet) < count {
            return;
        }
        let here = self.at;
        let cells: Vec<At> = (0..count)
            .flat_map(|row| self.stops(here.sheet).map(move |cell| At { row, cell, ..here }))
            .filter(|cell| self.takes(*cell) != Takes::Nothing)
            .collect();
        let place = |cell: &At| (cell.row, cell.cell);
        let next = match back {
            true => cells.iter().rev().find(|cell| place(cell) < place(&here)),
            false => cells.iter().find(|cell| place(cell) > place(&here)),
        };
        match next {
            Some(next) => self.go_on(*next, window, cx),
            None if here.sheet == Sheet::Title && !back => self.go_on(at(Sheet::Columns, 0, NAME), window, cx),
            None => {}
        }
    }

    fn press(&mut self, to: At, times: usize, window: &mut Window, cx: &mut Context<Self>) {
        // A click in the open field is the field's own.
        if self.field.is_some() && self.at == to {
            return;
        }
        let again = self.at == to && self.focus.is_focused(window);
        self.keep(cx);
        self.forget_pending();
        self.at = to;
        if let Sheet::Keys(kind) = to.sheet {
            self.front = kind;
        }
        self.settle();
        (self.says, self.guard) = (None, false);
        self.focus.focus(window, cx);
        match self.takes(self.at) {
            // The primary key isn't lost to a click that only meant the line.
            Takes::Turn if times > 0 && (to.cell == NOT_NULL || again) => self.turn(cx),
            Takes::Text | Takes::Chosen(_) if times > 1 => self.open(None, true, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// To the cell a change was made in; its tab comes forward.
    fn go(&mut self, to: At, window: &mut Window, cx: &mut Context<Self>) {
        self.press(to, 0, window, cx);
    }

    /// Another tab: its first line, where it has one.
    fn show(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.forget_pending();
        self.front = kind;
        if matches!(self.at.sheet, Sheet::Keys(_)) || self.lines(Sheet::Keys(kind)) > 0 {
            self.at = at(Sheet::Keys(kind), 0, 0);
        }
        self.settle();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn move_line(&mut self, down: bool) {
        let here = self.at;
        let keys = Sheet::Keys(self.front);
        self.at = match (here.sheet, down) {
            (sheet, true) if here.row + 1 < self.lines(sheet) => At { row: here.row + 1, ..here },
            (_, false) if here.row > 0 => At { row: here.row - 1, ..here },
            (Sheet::Title, true) => at(Sheet::Columns, 0, NAME),
            (Sheet::Columns, true) if self.lines(keys) > 0 => at(keys, 0, 0),
            (Sheet::Columns, false) => at(Sheet::Title, 0, 0),
            (Sheet::Keys(_), false) => at(Sheet::Columns, self.lines(Sheet::Columns).saturating_sub(1), NAME),
            _ => here,
        };
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.field.is_some() || !self.focus.is_focused(window) {
            return;
        }
        let stroke = &event.keystroke;
        let cell = self.at.cell;
        let says = self.says.take();
        if stroke.modifiers.secondary(cx) {
            match stroke.key.as_str() {
                "backspace" | "delete" => self.drop_line(self.at, cx),
                "z" => self.undo(!stroke.modifiers.shift, cx),
                // Held down it is one press: it never reviews and sends.
                "enter" if event.is_held => {}
                "enter" => self.review(cx),
                "i" => self.panel = !self.panel,
                _ => {
                    self.says = says;
                    return;
                }
            }
        } else {
            let turns = self.takes(self.at) == Takes::Turn;
            match stroke.key.as_str() {
                "up" => self.move_line(false),
                "down" => self.move_line(true),
                "left" => self.at.cell = cell.saturating_sub(1),
                "right" => self.at.cell = (cell + 1).min(self.stops(self.at.sheet).end - 1),
                "space" if turns => self.turn(cx),
                "enter" if turns => self.step(true, true, window, cx),
                "enter" | "f2" => self.open(None, false, window, cx),
                "backspace" | "delete" | "tab" | "escape" => return,
                _ => match &stroke.key_char {
                    Some(typed) if !turns && !stroke.modifiers.alt && !stroke.modifiers.control => self.open(Some(typed.clone()), true, window, cx),
                    _ => return,
                },
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    // --- what runs ----------------------------------------------------------

    fn loses(&self) -> Vec<&str> {
        self.draft.cols.iter().filter(|col| col.dropped).map(|col| col.text[NAME].as_str()).collect()
    }

    /// ⌘↵ and Review SQL: shows what runs; with that in sight, runs it.
    fn review(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.keep(cx) || self.draft.statements(&self.base).is_empty() {
            return;
        }
        if !self.panel {
            self.panel = true;
        } else if self.loses().is_empty() {
            self.apply(cx);
        } else {
            self.guard = true;
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let failed = self.draft.statements(&self.base).iter().position(|step| step.refusal.is_some());
        let ran = Ran { base: self.base.clone(), draft: self.draft.clone(), failed };
        if failed.is_none() {
            self.base = self.draft.applied();
            self.draft = self.base.clone();
            self.before.clear();
            self.after.clear();
            self.settle();
        }
        (self.ran, self.guard, self.panel) = (Some(ran), false, true);
        cx.notify();
    }

    fn runs(&self, changes: usize, cx: &mut Context<Self>) -> Runs {
        let (base, draft) = self.ran.as_ref().map_or((&self.base, &self.draft), |ran| (&ran.base, &ran.draft));
        let failed = self.ran.as_ref().map(|ran| ran.failed);
        let done = failed == Some(None);
        let made = draft.statements(base);
        let count = made.len();
        let mut places: Vec<Vec<At>> = Vec::new();
        let steps: Vec<PlanStep> = made
            .into_iter()
            .enumerate()
            .map(|(n, step)| {
                places.push(step.does.iter().map(|does| does.at).collect());
                let line = |place: At| (place.sheet, place.row) == (self.at.sheet, self.at.row);
                // The cell's own change, else the first of its line; a foreign
                // key is lit from its column too.
                let own = step.does.iter().position(|does| does.at == self.at || does.twin == Some(self.at));
                let selected = own.or_else(|| step.does.iter().position(|does| line(does.at))).filter(|_| !done);
                let mut drawn = PlanStep::new(step.sql.clone());
                if let Some(selected) = selected {
                    drawn = drawn.lit(selected, step.does[selected].clause.clone());
                }
                for does in step.does {
                    drawn = drawn.does(does.kind, does.words);
                }
                for (tone, words) in step.warns {
                    drawn = drawn.warns(tone, words);
                }
                let refused = failed == Some(Some(n));
                if let Some(Refusal { why, server, rows, .. }) = step.refusal {
                    drawn = if refused { drawn.refused(server, why) } else { drawn.warns(Tone::Warning, why) };
                    if rows {
                        drawn = drawn.fix("Show those rows", |_, _, _| {});
                    }
                }
                match failed {
                    None => drawn,
                    Some(None) => drawn.state(MarkKind::Committed),
                    Some(Some(at)) if n < at => drawn.state(MarkKind::RolledBack),
                    Some(Some(at)) if n > at => drawn.state(MarkKind::NotRun),
                    Some(Some(_)) => drawn,
                }
            })
            .collect();
        let on_go = cx.entity().downgrade();
        let plan = ChangePlan::new(part(ID, "plan"), steps)
            .within(BEGIN, COMMIT)
            .folded(AROUND)
            .nothing("Nothing to run", "Change a cell, and the SQL that does it is written here.")
            .on_go(move |step, change, window, cx| {
                if let Some(at) = places.get(step).and_then(|places| places.get(change)).copied() {
                    _ = on_go.update(cx, |this, cx| this.go(at, window, cx));
                }
            });
        let foot = (changes > 0).then(|| {
            let bar = ApplyBar::new(part(ID, "bar"), format!("Apply {}", counted(changes, "change"))).foot();
            let bar = match failed {
                Some(_) => bar.says(Tone::Warning, "Nothing was changed: orders is as it was, and so is your draft."),
                None => bar.says(Tone::Muted, ALL_OR_NOTHING),
            };
            let on_guard = cx.entity().downgrade();
            let bar = bar.on_apply(cx.listener(|this, _, _, cx| this.apply(cx))).on_guard(move |open, _, cx| {
                _ = on_guard.update(cx, |this, cx| {
                    this.guard = open;
                    cx.notify();
                })
            });
            let dropped = self.loses();
            if dropped.is_empty() {
                return bar;
            }
            let others = changes - dropped.len();
            let rest = if others == 0 { String::new() } else { format!(" and make {}", counted(others, "other change")) };
            bar.loses_data().guard(CommitGuard {
                question: format!("Drop {}{rest}?", dropped.join(", ")).into(),
                strong: None,
                also: Some("Values in about 48,200 rows can't be brought back.".into()),
                open: self.guard,
            })
        });
        let count = match failed {
            None if count == 0 => "no changes".into(),
            None => counted(count, "statement"),
            Some(None) => "done".into(),
            Some(Some(_)) => format!("stopped, {count} undone or not run"),
        };
        Runs { count: count.into(), plan, foot }
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let made: Vec<String> = self.draft.statements(&self.base).into_iter().map(|step| step.sql).collect();
        if !made.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(format!("{BEGIN}\n{}\n{COMMIT}", made.join("\n"))));
        }
    }

    // --- drawing ------------------------------------------------------------

    /// A cell with what it was, why it can't be so, or that it will be refused.
    fn marked(&self, at: At, cell: DraftCell, was: Option<String>, refusals: &[Refusal]) -> DraftCell {
        let cell = match was {
            Some(was) => cell.was(was),
            None => cell,
        };
        match (&self.says, refusals.iter().find(|refusal| refusal.at == at || refusal.twin == Some(at))) {
            (Some((here, why)), _) if *here == at => cell.wrong(why.clone()),
            (_, Some(refusal)) => cell.will_be_refused(refusal.why.clone()),
            _ => cell,
        }
    }

    fn column_rows(&self, refusals: &[Refusal]) -> Vec<DraftRow> {
        let line = |(row, col): (usize, &super::draft::Col)| {
            let had = self.base.col(col.uid);
            let yes = |on: bool| String::from(if on { "yes" } else { "no" });
            let was = |cell: usize| match (had?, cell) {
                (_, KEY) => {
                    let before = self.base.is_primary(col.uid);
                    (before != self.draft.is_primary(col.uid) && !col.dropped).then(|| String::from(if before { "primary key" } else { "none" }))
                }
                (had, NOT_NULL) => (had.not_null != col.not_null).then(|| yes(had.not_null)),
                (_, TARGET) => (self.base.points_to(col.uid) != self.draft.points_to(col.uid)).then(|| self.base.points_to(col.uid)),
                (had, _) => (had.text[cell] != col.text[cell]).then(|| had.text[cell].clone()),
            };
            let text = |cell: usize| col.text[cell].clone();
            let values = [
                DraftCell::keys(self.draft.is_primary(col.uid), self.draft.leads_to(col.uid)),
                DraftCell::name(text(NAME)),
                DraftCell::data_type(text(KIND)),
                DraftCell::tick(col.not_null),
                default_cell(&col.text[DEFAULT]),
                target_cell(self.draft.points_to(col.uid)),
                comment_cell(text(COMMENT)),
            ];
            let changed = (KEY..=COMMENT).any(|cell| was(cell).is_some());
            let cells = values.into_iter().enumerate().map(|(cell, value)| self.marked(at(Sheet::Columns, row, cell), value, was(cell), refusals)).collect();
            let line = DraftRow::new(cells);
            match had {
                None => line.added(),
                Some(_) if col.dropped => line.dropped(),
                Some(_) if changed => line.changed(),
                _ => line,
            }
        };
        self.draft.cols.iter().enumerate().map(line).collect()
    }

    fn key_rows(&self, kind: Kind, refusals: &[Refusal]) -> Vec<DraftRow> {
        let line = |(row, place): (usize, usize)| {
            let key = &self.draft.keys[place];
            let had = self.base.key(key.uid);
            let whole = !key.over.is_empty() || !key.condition.is_empty();
            // The name it is getting is made of its columns.
            let name = if whole { self.draft.key_name(key) } else { String::new() };
            let cells: Vec<(DraftCell, Option<String>)> = key_parts(kind)
                .iter()
                .map(|part| {
                    let differs = |same: bool, was: String| (!same).then_some(was);
                    match part {
                        KeyPart::Over => (DraftCell::name(self.draft.over(key)), had.and_then(|had| differs(had.over == key.over, self.base.over(had)))),
                        KeyPart::Condition => (DraftCell::code(self.draft.condition(&self.base, key)), had.and_then(|had| differs(had.condition == key.condition, had.condition.clone()))),
                        KeyPart::Target => (target_cell(key.target.clone()).if_empty(UNPOINTED), had.and_then(|had| differs(had.target == key.target, had.target.clone()))),
                        KeyPart::Rule => (DraftCell::text(RULES[key.rule].0), had.and_then(|had| differs(had.rule == key.rule, RULES[had.rule].0.into()))),
                        KeyPart::Method => (DraftCell::text(METHODS[key.method].0), had.and_then(|had| differs(had.method == key.method, METHODS[had.method].0.into()))),
                        KeyPart::Name => (DraftCell::text(name.clone()), had.and_then(|had| differs(had.name == name, had.name.clone()))),
                    }
                })
                .collect();
            let differs = cells.iter().any(|(_, was)| was.is_some());
            let unpointed = kind == Kind::Foreign && whole && key.target.is_empty();
            let cells = cells.into_iter().enumerate().map(|(cell, (value, was))| {
                let value = if unpointed && cell == 1 { value.wrong(UNPOINTED) } else { value };
                self.marked(at(Sheet::Keys(kind), row, cell), value, was, refusals)
            });
            let line = DraftRow::new(cells.collect());
            match had {
                None => line.added(),
                Some(_) if self.draft.is_gone(key) => line.dropped(),
                Some(_) if differs => line.changed(),
                _ => line,
            }
        };
        self.draft.of(kind).into_iter().enumerate().map(line).collect()
    }

    fn open_field(&self) -> Option<OpenCell> {
        let field = self.field.as_ref()?;
        Some(OpenCell::new("es-live-open", Input::new(&field.input).appearance(false).bordered(false).small().px_0().w_full()))
    }

    /// Selection, the open cell with what it offers, and the handlers of a
    /// sheet.
    fn wired(&self, sheet: Sheet, lines: DraftSheet, cx: &mut Context<Self>) -> DraftSheet {
        let this = cx.entity().downgrade();
        let (on_cell, on_undo, on_drop) = (this.clone(), this.clone(), this.clone());
        let mut lines = lines
            .on_cell(move |row, cell, times, window, cx| _ = on_cell.update(cx, |this, cx| this.press(at(sheet, row, cell), times, window, cx)))
            .on_undo(move |row, window, cx| {
                _ = on_undo.update(cx, |this, cx| {
                    this.go(at(sheet, row, 1), window, cx);
                    this.take_back(at(sheet, row, 0), cx);
                })
            })
            .on_drop_line(move |row, window, cx| {
                _ = on_drop.update(cx, |this, cx| {
                    this.go(at(sheet, row, 1), window, cx);
                    this.drop_line(at(sheet, row, 0), cx);
                })
            });
        if self.at.sheet != sheet {
            return lines;
        }
        let (row, cell) = (self.at.row, self.at.cell);
        lines = lines.selected(row, cell);
        let Some(field) = &self.field else { return lines };
        let (input, lit) = (field.input.clone(), field.lit);
        lines = lines.open(row, cell, move |_, _: &mut App| {
            let field = Input::new(&input).appearance(false).bordered(false).small().px_0().w_full();
            OpenCell::new("es-live-open", field).into_any_element()
        });
        let offers = self.offers(cx);
        if offers.is_empty() {
            return lines;
        }
        let note = match self.takes(self.at) {
            Takes::Chosen(List::Types) => "Any type can be typed, and more: numeric(8,3) not null default 0",
            Takes::Chosen(List::Columns) => "A comma adds the next, ↵ is done. Order counts.",
            Takes::Chosen(List::Targets) => "Only columns a key can point to are listed.",
            _ => "",
        };
        lines.beneath(move |_, _: &mut App| {
            let this = this.clone();
            let mut list = PickList::new("es-live-list").lit(lit);
            if !note.is_empty() {
                list = list.note(note);
            }
            let mut group = "";
            for offer in &offers {
                if offer.group != group {
                    group = &offer.group;
                    list = list.heading(group.to_string());
                }
                list = list.item(offer.label.clone(), offer.detail.clone());
                if let Some(family) = offer.family {
                    list = list.data_type(family);
                }
                if !offer.fits {
                    list = list.unfit();
                }
            }
            list.on_pick(move |ix, window, cx| _ = this.update(cx, |this, cx| this.pick(ix, window, cx))).into_any_element()
        })
    }

    /// The line under the page: why, or what the keys do here. What the open
    /// panel says is not said twice.
    fn hint(&self, refusals: &[Refusal], cx: &App) -> String {
        if let Some((_, why)) = self.says.as_ref().filter(|(here, _)| *here == self.at) {
            return why.clone();
        }
        if self.field.is_some() {
            return if self.offers(cx).is_empty() { TYPING.into() } else { CHOOSING.into() };
        }
        if let Some(refusal) = refusals.iter().find(|refusal| (refusal.at == self.at || refusal.twin == Some(self.at)) && !self.panel) {
            return refusal.why.clone();
        }
        match (self.takes(self.at), self.at.sheet, self.at.cell) {
            (Takes::Turn, _, KEY) => "Space, or a click on the selected cell, puts it into the primary key or takes it out".into(),
            (Takes::Turn, ..) => "Space or a click turns it · ↵ goes on".into(),
            (Takes::Nothing, Sheet::Columns | Sheet::Keys(_), _) => "To be dropped · the button at its end keeps it".into(),
            _ => REST.into(),
        }
    }

    fn columns(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> DraftSheet {
        let this = cx.entity().downgrade();
        let on_add = this.clone();
        let sheet = DraftSheet::new(part(ID, "columns"), column_headings(), self.column_rows(refusals)).numbered().roomy();
        let sheet = sheet.keeps(&self.widths[0]).add("New column").on_add(move |_, window, cx| {
            _ = on_add.update(cx, |this, cx| {
                if this.keep(cx) {
                    this.forget_pending();
                    this.add_column(window, cx);
                }
            })
        });
        let lines: Vec<(String, bool, bool)> = self
            .draft
            .cols
            .iter()
            .map(|col| (col.text[NAME].clone(), self.base.col(col.uid) != Some(col), col.dropped))
            .collect();
        let sheet = sheet.menu(move |row, menu, _, _| {
            let Some((name, changed, dropped)) = lines.get(row).cloned() else { return menu };
            let copied = name.clone();
            let menu = match dropped {
                true => menu,
                false => menu
                    .item(item(&this, format!("Index on {name}"), move |live, _, cx| live.index_on(row, cx)))
                    .item(item(&this, format!("Drop {name}"), move |live, _, cx| live.drop_line(at(Sheet::Columns, row, 0), cx))),
            };
            let menu = if changed { menu.item(item(&this, "Undo changes".into(), move |live, _, cx| live.take_back(at(Sheet::Columns, row, 0), cx))) } else { menu };
            menu.separator().item(item(&this, "Copy name".into(), move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))))
        });
        self.wired(Sheet::Columns, sheet, cx)
    }

    fn keys(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> DraftSheet {
        let this = cx.entity().downgrade();
        let kind = self.front;
        let widths = 1 + TABS.iter().position(|tab| *tab == kind).unwrap_or_default();
        // One name for each tab's table: each has its own place and widths.
        let id = part(ID, ["foreign", "indexes", "unique", "checks"][widths - 1]);
        let sheet = DraftSheet::new(id, key_headings(kind), self.key_rows(kind, refusals)).roomy().nothing(key_words(kind).2).keeps(&self.widths[widths]);
        let lines: Vec<(bool, bool)> = self.draft.of(kind).into_iter().map(|place| &self.draft.keys[place]).map(|key| (self.draft.is_gone(key), self.base.keys.iter().all(|had| had != key))).collect();
        let sheet = sheet.menu(move |row, menu, _, _| {
            let (gone, changed) = lines.get(row).copied().unwrap_or((false, false));
            let line = at(Sheet::Keys(kind), row, 0);
            let menu = if gone { menu } else { menu.item(item(&this, "Drop it".into(), move |live, _, cx| live.drop_line(line, cx))) };
            if gone || changed { menu.item(item(&this, "Undo changes".into(), move |live, _, cx| live.take_back(line, cx))) } else { menu }
        });
        self.wired(Sheet::Keys(kind), sheet, cx)
    }

    /// The tabs, each with what waits in it.
    fn kinds(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> SheetTabs {
        let tab = |kind: Kind| {
            let places = self.draft.of(kind);
            let changed = places.iter().any(|place| self.base.keys.iter().all(|had| *had != self.draft.keys[*place]) || self.draft.is_gone(&self.draft.keys[*place]));
            let here = |at: Option<At>| at.is_some_and(|at| at.sheet == Sheet::Keys(kind));
            (places.len(), changed, refusals.iter().any(|refusal| here(Some(refusal.at)) || here(refusal.twin)))
        };
        let on_select = cx.entity().downgrade();
        let tabs = key_tabs(ID, self.front, tab, move |kind, window, cx| _ = on_select.update(cx, |this, cx| this.show(kind, window, cx)));
        tabs.add(key_words(self.front).1, cx.listener(|this, _, window, cx| {
            if this.keep(cx) {
                this.forget_pending();
                this.add_key(window, cx);
            }
        }))
    }

    fn title(&self, cx: &mut Context<Self>) -> DraftTitle {
        let (name, comment) = (DraftCell::text(self.draft.name.clone()), &self.draft.comment);
        let name = if self.draft.name == self.base.name { name } else { name.was(self.base.name.clone()) };
        let note = if comment.is_empty() { DraftCell::quiet("Add a comment") } else { DraftCell::text(comment.clone()) };
        let note = if *comment == self.base.comment { note } else { note.was(self.base.comment.clone()) };
        let on_cell = cx.entity().downgrade();
        let title = DraftTitle::new(part(ID, "title"), name, note)
            .on_cell(move |cell, times, window, cx| _ = on_cell.update(cx, |this, cx| this.press(at(Sheet::Title, 0, cell), times, window, cx)));
        if self.at.sheet != Sheet::Title {
            return title;
        }
        let title = title.selected(self.at.cell);
        match self.open_field() {
            Some(field) => title.open(self.at.cell, field),
            None => title,
        }
    }
}

/// An entry of a line's menu; the page has the keyboard again after it.
fn item(this: &WeakEntity<Live>, label: String, run: impl Fn(&mut Live, &mut Window, &mut Context<Live>) + 'static) -> PopupMenuItem {
    let this = this.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        _ = this.update(cx, |live, cx| {
            live.focus.focus(window, cx);
            run(live, window, cx);
            cx.notify();
        })
    })
}

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changes = self.draft.statements(&self.base).iter().map(|step| step.does.len()).sum::<usize>();
        let refusals = self.draft.refusals(&self.base);
        let status = (changes > 0).then(|| {
            let status = DraftStatus::new(part(ID, "draft"), counted(changes, "change")).on_discard(cx.listener(|this, _, _, cx| this.discard(cx)));
            let status = match refusals.first().map(|refusal| refusal.at) {
                Some(first) => status.refusal(format!("{} will be refused", refusals.len()), cx.listener(move |this, _, window, cx| this.go(first, window, cx))),
                None => status,
            };
            if self.panel {
                return status;
            }
            status.review("Review SQL", cx.listener(|this, _, window, cx| {
                // The table keeps the keyboard: ⌘↵ goes on from here.
                this.focus.focus(window, cx);
                this.review(cx);
            }))
        });
        let main = Middle {
            title: self.title(cx),
            production: false,
            status,
            count: self.draft.cols.len(),
            columns: self.columns(&refusals, cx),
            tabs: self.kinds(&refusals, cx),
            keys: self.keys(&refusals, cx),
            share: self.share.clone(),
            hint: self.hint(&refusals, cx).into(),
        };
        let side = self.panel.then(|| {
            let runs = self.runs(changes, cx);
            let (on_copy, on_close) = (
                cx.listener(|this, _, _, cx| this.copy(cx)),
                cx.listener(|this, _, window, cx| {
                    this.panel = false;
                    this.focus.focus(window, cx);
                    cx.notify();
                }),
            );
            panel(ID, runs, on_copy, on_close, cx)
        });
        let rem = window.rem_size();
        let width = self.width.unwrap_or(rems(PANEL).to_pixels(rem));
        let kept = cx.entity().downgrade();
        let split = h_resizable("es-live-split")
            .on_resize(move |state, _, cx| {
                if let Some(width) = state.read(cx).sizes().get(1).copied() {
                    _ = kept.update(cx, |this, _| this.width = Some(width));
                }
            })
            .child(resizable_panel().child(middle(ID, main, cx)))
            .child(
                resizable_panel()
                    .visible(self.panel)
                    .size(width)
                    .size_range(rems(PANEL_LEAST).to_pixels(rem)..rems(PANEL_MOST).to_pixels(rem))
                    .fixed()
                    .child(div().size_full().children(side)),
            );
        let toggle = cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            this.panel = !this.panel;
            cx.notify();
        });
        let bar = tabs(self.panel, toggle, cx);
        // Tab goes from cell to cell while one is typed into, and from a box.
        let on_box = self.field.is_none() && self.focus.is_focused(window) && self.takes(self.at) == Takes::Turn;
        v_flex()
            .id("es-live")
            .w_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &ToggleDetails, _, cx| {
                this.panel = !this.panel;
                cx.notify();
            }))
            .when(self.field.is_some(), |d| {
                d.capture_action(cx.listener(|this, action: &Enter, window, cx| {
                    cx.stop_propagation();
                    if action.secondary {
                        this.focus.focus(window, cx);
                        this.review(cx);
                    } else {
                        this.enter(window, cx);
                    }
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                    cx.stop_propagation();
                    this.arrow(true, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                    cx.stop_propagation();
                    this.arrow(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.escape(window, cx);
                }))
            })
            .when(on_box, |d| d.key_context(DRAFT_BOX_CONTEXT))
            .when(on_box || self.field.is_some(), |d| {
                d.capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                    cx.stop_propagation();
                    this.aside(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                    cx.stop_propagation();
                    this.aside(true, window, cx);
                }))
            })
            .child(bar)
            .child(div().w_full().h(rems(60.)).overflow_hidden().border_1().border_color(cx.theme().border).child(split))
    }
}
