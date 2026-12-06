//! Asks for the password of a connection that keeps none (phase 11f, QA
//! #1): Ask each time, or a found connection whose place had no password.
//! Opening it asks first; the connection tab opens once there is one.

use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, rems,
};
use jnana_db::PasswordSource;
use uuid::Uuid;

use crate::{ConnectionRegistry, ProfileStore};

/// Whether opening connection `id` needs a password first: it keeps none
/// (Ask each time, or none was found) and has no session open.
pub fn needs_password(id: Uuid, cx: &App) -> bool {
    let Some(p) = ProfileStore::global(cx).read(cx).profile(id) else { return false };
    if !p.password.is_empty() || p.password_source != PasswordSource::AskEachTime {
        return false;
    }
    !matches!(ConnectionRegistry::global(cx).read(cx).status(id), crate::ConnStatus::Connected | crate::ConnStatus::Connecting)
}

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

struct PasswordPrompt {
    id: Uuid,
    password: Entity<InputState>,
    save: bool,
    then: Option<Then>,
    _subscription: Subscription,
}

impl PasswordPrompt {
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.password.read(cx).value().to_string();
        if typed.is_empty() {
            return;
        }
        let store = ProfileStore::global(cx);
        if let Some(mut p) = store.read(cx).profile(self.id).cloned() {
            p.password = typed;
            // Kept for this run only, unless the user asked to save it.
            if self.save {
                p.password_source = PasswordSource::Keychain;
            }
            store.update(cx, |s, cx| s.save(p, cx));
        }
        window.close_dialog(cx);
        if let Some(then) = self.then.take() {
            then(window, cx);
        }
    }
}

impl Render for PasswordPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_3()
            .child(Input::new(&self.password).id("ask-password").aria_label("Password").mask_toggle())
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Checkbox::new("ask-password-save")
                            .label("Save it in the keychain")
                            .checked(self.save)
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                this.save = *on;
                                cx.notify();
                            })),
                    )
                    .child(div().pl(rems(1.375)).text_xs().text_color(muted).child("Otherwise Jnana asks again after it quits.")),
            )
    }
}

/// Asks for connection `id`'s password, then runs `then` (which opens it).
pub fn ask_password(id: Uuid, window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    let Some(p) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
    let title: SharedString = format!("Sign in to {}", p.display_name()).into();
    let user = if p.user.is_empty() { p.engine.default_user().to_string() } else { p.user.clone() };
    let subtitle: SharedString = format!("Password for {user} on {}", if p.host.is_empty() { "this computer".into() } else { p.host.clone() }).into();
    let view = cx.new(|cx| {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subscription = cx.subscribe_in(&password, window, |this: &mut PasswordPrompt, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.done(window, cx);
            }
        });
        let handle = password.read(cx).focus_handle(cx);
        handle.focus(window, cx);
        PasswordPrompt { id, password, save: false, then: Some(Box::new(then)), _subscription: subscription }
    });
    let width = rems(28.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let ok = view.clone();
        dialog
            .w(width)
            .title(v_flex().gap_0p5().child(title.clone()).child(div().text_sm().text_color(muted).child(subtitle.clone())))
            .child(view.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("ask-password-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("ask-password-connect").primary().label("Connect").on_click(move |_, window, cx| {
                        ok.update(cx, |this, cx| this.done(window, cx));
                    })),
            )
    });
}
