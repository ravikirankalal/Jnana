//! The small prompts groups need (phase 11f, boards ConnGroups and
//! ConnPageManage): Move to group…, New group, Rename group. Each is a
//! dialog with one field; Move to group's field lists the groups (typed
//! names make a new one).

use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListState,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, rems,
};
use uuid::Uuid;

use crate::dialog::pickers::GroupsDelegate;
use crate::profiles::{ProfileStore, group_label, normalize_group};

#[derive(Clone)]
enum Ask {
    /// Move connection `id` to the group typed or chosen (empty: no group).
    Move(Uuid),
    /// A new group inside `parent` (none: at the top).
    New(Option<String>),
    /// Rename group `path`.
    Rename(String),
}

struct GroupPrompt {
    ask: Ask,
    input: Entity<InputState>,
    list: Option<Entity<ListState<GroupsDelegate>>>,
    /// The field takes focus on the first frame (the dialog takes it as it opens).
    focused: bool,
    _subscription: Subscription,
}

impl GroupPrompt {
    fn done(&self, window: &mut Window, cx: &mut App) {
        let typed = self.input.read(cx).value().trim().to_string();
        let store = ProfileStore::global(cx);
        match &self.ask {
            Ask::Move(id) => store.update(cx, |s, cx| s.set_group(*id, normalize_group(&typed), cx)),
            Ask::New(parent) => {
                if let Some(name) = normalize_group(&typed) {
                    let path = match parent {
                        Some(p) => format!("{p}/{name}"),
                        None => name,
                    };
                    store.update(cx, |s, cx| {
                        s.add_group(&path, cx);
                    });
                }
            }
            Ask::Rename(from) => {
                if normalize_group(&typed).is_some() {
                    // A name typed without its parents stays where it was.
                    let to = match from.rsplit_once('/') {
                        Some((parent, _)) if !typed.contains('/') => format!("{parent}/{typed}"),
                        _ => typed,
                    };
                    store.update(cx, |s, cx| s.rename_group(from, &to, cx));
                }
            }
        }
        window.close_dialog(cx);
    }
}

impl Render for GroupPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.focused, true) {
            let handle = self.input.read(cx).focus_handle(cx);
            cx.defer_in(window, move |_, window, cx| handle.focus(window, cx));
        }
        let theme = cx.theme();
        let mut input = Input::new(&self.input).id("group-prompt-input").aria_label("Group");
        if let Some(list) = &self.list {
            input = input.list(list);
        }
        let hint = match &self.ask {
            Ask::Move(_) => "Choose a group, type a new name, or No group. “/” nests one: prod / finance.",
            Ask::New(_) => "“/” nests one: prod / finance.",
            Ask::Rename(_) => "Its connections and the groups inside it keep everything else.",
        };
        v_flex().gap_2().child(input).child(div().text_xs().text_color(theme.muted_foreground).child(hint))
    }
}

fn open(ask: Ask, window: &mut Window, cx: &mut App) {
    let store = ProfileStore::global(cx);
    let (title, ok, value): (SharedString, &'static str, String) = match &ask {
        Ask::Move(id) => {
            let p = store.read(cx).profile(*id);
            let name = p.map(|p| p.display_name()).unwrap_or_default();
            let group = p.and_then(|p| p.group.clone()).map(|g| group_label(&g)).unwrap_or_default();
            (format!("Move {name} to group").into(), "Move", group)
        }
        Ask::New(Some(parent)) => (format!("New group inside {}", group_label(parent)).into(), "Make group", String::new()),
        Ask::New(None) => ("New group".into(), "Make group", String::new()),
        Ask::Rename(path) => {
            let last = path.rsplit('/').next().unwrap_or(path).to_string();
            (format!("Rename group {}", group_label(path)).into(), "Rename", last)
        }
    };
    let view = cx.new(|cx| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Group name").default_value(value));
        let list = matches!(ask, Ask::Move(_)).then(|| {
            let groups = ProfileStore::global(cx).read(cx).groups();
            let input = input.clone();
            cx.new(|cx| ListState::new(GroupsDelegate::new(groups, input), window, cx))
        });
        let subscription = cx.subscribe_in(&input, window, |this: &mut GroupPrompt, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.done(window, cx);
            }
        });
        GroupPrompt { ask, input, list, focused: false, _subscription: subscription }
    });
    let width = rems(28.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, _| {
        let ok_view = view.clone();
        let enter = view.clone();
        dialog
            .w(width)
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| this.done(window, cx));
                false
            })
            .title(title.clone())
            .child(view.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("group-prompt-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("group-prompt-ok").primary().label(ok).on_click(move |_, window, cx| {
                        ok_view.update(cx, |this, cx| this.done(window, cx));
                    })),
            )
    });
}

/// Move to group…: connection `id` into a group chosen or typed.
pub fn open_move_to_group(id: Uuid, window: &mut Window, cx: &mut App) {
    open(Ask::Move(id), window, cx);
}

/// New group (inside `parent` when given).
pub fn open_new_group(parent: Option<String>, window: &mut Window, cx: &mut App) {
    open(Ask::New(parent), window, cx);
}

/// Rename group `path`; nested groups follow.
pub fn open_rename_group(path: String, window: &mut Window, cx: &mut App) {
    open(Ask::Rename(path), window, cx);
}

/// Delete group `path`, asking whether its connections go too or stay
/// without a group.
pub fn confirm_delete_group(path: String, window: &mut Window, cx: &mut App) {
    let count = {
        let store = ProfileStore::global(cx);
        let s = store.read(cx);
        s.profiles()
            .iter()
            .filter(|p| p.group.as_deref().is_some_and(|g| g == path || g.starts_with(&format!("{path}/"))))
            .count()
    };
    let title: SharedString = format!("Delete group {}?", group_label(&path)).into();
    let delete_too = std::rc::Rc::new(std::cell::Cell::new(false));
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let (toggle, read) = (delete_too.clone(), delete_too.clone());
        let what = match count {
            0 => "It has no connections.".to_string(),
            1 => "Its connection stays in Jnana without a group unless you tick below.".to_string(),
            n => format!("Its {n} connections stay in Jnana without a group unless you tick below."),
        };
        let path = path.clone();
        dialog
            .confirm()
            .title(title.clone())
            .description(
                v_flex()
                    .gap_3()
                    .child(what)
                    .when(count > 0, |d| {
                        d.child(
                            gpui_kit::component::checkbox::Checkbox::new("delete-group-connections")
                                .label("Delete its connections too")
                                .checked(delete_too.get())
                                .on_change(move |v: &bool, window, _| {
                                    toggle.set(*v);
                                    window.refresh();
                                }),
                        )
                        .child(div().text_xs().text_color(muted).child("Their scripts and History stay."))
                    }),
            )
            .ok_text("Delete group")
            .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
            .cancel_text("Cancel")
            .on_ok(move |_, _, cx| {
                let with = read.get();
                ProfileStore::global(cx).update(cx, |s, cx| s.delete_group(&path, with, cx));
                true
            })
    });
}
