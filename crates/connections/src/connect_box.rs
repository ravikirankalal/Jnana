//! The box over a connection's tabs while its SSH tunnel connects, and after it
//! has failed: the same steps a tunnel test shows (boards `ssh-program`,
//! `ssh-test-tunnel`), with what a program or server said and Stop, Try again,
//! Copy details and Hide steps.
//!
//! Not here: the steps themselves (the registry's `connect_steps`), a step's
//! row (`dialog::tunnel`), or the question a step asks (`crate::ssh_asks`).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, Context, FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, rems,
};
use jnana_db::{SshStep, SshStepState};
use jnana_ui::AppIcon;
use jnana_ui::system::{IconButton, StatusDot, StepLog, Tone};
use uuid::Uuid;

use crate::dialog::ConnectionDialog;
use crate::dialog::tunnel::{details, scrub};
use crate::ssh_asks::SshAsks;
use crate::{Asked, ConnStatus, ConnectionRegistry};

/// The failures whose box was put away.
#[derive(Default)]
struct PutAway(HashSet<Uuid>);

impl Global for PutAway {}

fn put_away(id: Uuid, cx: &App) -> bool {
    cx.try_global::<PutAway>().is_some_and(|put| put.0.contains(&id))
}

/// Whether the box stands for `id`'s failed connect, with its own Try again:
/// the other places that offer one give way while it does.
pub fn connect_box_up(id: Uuid, cx: &App) -> bool {
    let Some(registry) = ConnectionRegistry::try_global(cx) else { return false };
    let registry = registry.read(cx);
    matches!(registry.status(id), ConnStatus::Failed(_)) && registry.connect_steps(id).is_some_and(|steps| !steps.is_empty()) && !put_away(id, cx)
}

pub struct ConnectBox {
    /// The connection whose tabs are in front.
    front: Option<Uuid>,
    /// Since when a program has been opening the way.
    program_since: Option<(Uuid, Instant)>,
    /// Draws again each second while one does.
    clock: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ConnectBox {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let registry = ConnectionRegistry::global(cx);
        let mut subscriptions = vec![cx.observe(&registry, |this: &mut Self, registry, cx| {
            // A new connect is shown again.
            let again: Vec<Uuid> = cx
                .try_global::<PutAway>()
                .map(|put| put.0.iter().copied().filter(|id| registry.read(cx).status(*id) == ConnStatus::Connecting).collect())
                .unwrap_or_default();
            for id in again {
                cx.default_global::<PutAway>().0.remove(&id);
            }
            cx.notify();
        })];
        if let Some(asks) = SshAsks::try_global(cx) {
            subscriptions.push(cx.observe(&asks, |_, _, cx| cx.notify()));
        }
        Self { front: None, program_since: None, clock: None, _subscriptions: subscriptions }
    }

    /// The connection in front, said by the window as it draws (it draws the
    /// box right after, so nothing is told again).
    pub fn set_front(&mut self, id: Option<Uuid>) {
        self.front = id;
    }

    /// How long the program among `steps` has run, keeping the clock that
    /// redraws it while it does.
    fn program_secs(&mut self, id: Uuid, steps: &[SshStep], cx: &mut Context<Self>) -> u64 {
        let runs = steps.iter().any(|s| s.label.starts_with("Run ") && matches!(s.state, SshStepState::Running { .. }));
        if !runs {
            self.program_since = None;
            self.clock = None;
            return 0;
        }
        let now = cx.background_executor().now();
        let since = match self.program_since {
            Some((of, since)) if of == id => since,
            _ => {
                self.program_since = Some((id, now));
                now
            }
        };
        if self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
        now.saturating_duration_since(since).as_secs()
    }
}

impl Render for ConnectBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let none = || div().into_any_element();
        let Some(id) = self.front else { return none() };
        let registry = ConnectionRegistry::global(cx).read(cx);
        let running = match registry.status(id) {
            ConnStatus::Connecting => true,
            ConnStatus::Failed(_) => false,
            _ => return none(),
        };
        let Some(mut steps) = registry.connect_steps(id).filter(|s| !s.is_empty()).map(<[SshStep]>::to_vec) else { return none() };
        if !running && put_away(id, cx) {
            return none();
        }
        let profile = registry.profile(id).cloned();
        let secs = self.program_secs(id, &steps, cx);
        for step in &mut steps {
            // A program's words while it runs are not among the steps.
            if step.label.starts_with("Run ")
                && secs >= 5
                && let SshStepState::Running { said: said @ None } = &mut step.state
            {
                *said = jnana_db::ssh_program_said(id);
            }
            // What a server or a program said is shown and copied: no secret
            // of the connection's among it.
            if let Some(profile) = &profile {
                scrub(&mut step.state, profile);
            }
        }
        let title = if running { "Connecting" } else { "Couldn’t connect" };
        let mut log = StepLog::chain("connect-box-steps", "Steps of the tunnel");
        for step in &steps {
            let row = ConnectionDialog::log_step(step, secs, id, cx);
            let row = if matches!(step.state, SshStepState::Failed { .. }) {
                row.fix("Try again", move |_, _, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect(id, Asked::ByPerson, cx)))
            } else {
                row
            };
            log = log.step(row);
        }
        let theme = cx.theme();
        let (border, radius) = (theme.border, theme.radius);
        let head = h_flex().w_full().h(rems(1.8)).px_3().gap_2().items_center();
        let head = if running { head } else { head.bg(Tone::Danger.faint(cx)).child(StatusDot::new(Tone::Danger)) };
        let head = head
            .child(div().id("connect-box-title").test_support().role(Role::Label).aria_label(title).text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().flex_1());
        let head = if running {
            head.child(Button::new("connect-box-stop").ghost().xsmall().label("Stop").on_click(move |_, _, cx| {
                ConnectionRegistry::global(cx).update(cx, |c, cx| {
                    c.cancel_connect(id, cx);
                });
            }))
        } else {
            let text = details(title, &steps);
            head.child(Button::new("connect-box-copy").ghost().xsmall().label("Copy details").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }))
            .child(IconButton::in_bar("connect-box-hide", AppIcon::Expanded, "Hide steps").on_click(cx.listener(move |_, _, window, cx| {
                cx.default_global::<PutAway>().0.insert(id);
                cx.notify();
                // The other places offer their Try again once more.
                window.refresh();
            })))
        };
        div()
            .w_full()
            .flex_none()
            .p_2()
            .child(
                v_flex()
                    .id("connect-box")
                    .test_support()
                    .role(if running { Role::Status } else { Role::Alert })
                    .aria_label(SharedString::from(title))
                    .w_full()
                    .border_1()
                    .border_color(border)
                    .rounded(radius)
                    .overflow_hidden()
                    .child(head)
                    .child(div().w_full().px_3().py_1().child(log)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};
    use jnana_db::{ConnectionProfile, Engine, SshTunnel};

    use super::*;
    use crate::ProfileStore;

    fn step(label: &str, state: SshStepState) -> SshStep {
        SshStep { label: label.into(), state }
    }

    /// A window with the box of a connection that has an SSH tunnel.
    fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Uuid) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            crate::model::init_for_test(cx);
        });
        let mut profile = ConnectionProfile::new(Engine::Postgres);
        profile.ssh = Some(SshTunnel::new("bastion.example.com", "app"));
        let id = profile.id;
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
        let (handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |_, cx| {
                    cx.new(|cx| {
                        let mut shown = ConnectBox::new(cx);
                        shown.set_front(Some(id));
                        shown
                    })
                })
            })
            .expect("open the test window");
        cx.run_until_parked();
        (handle.into(), id)
    }

    fn look(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("the window is open");
    }

    #[gpui_kit::test]
    fn a_failed_connect_shows_its_steps_and_the_programs_words(cx: &mut TestAppContext) {
        let (window, id) = open(cx);
        cx.update(|cx| {
            ConnectionRegistry::global(cx).update(cx, |c, cx| {
                c.fail_for_test(id, "The program for bastion didn’t open the way. Its own words say why.", std::time::SystemTime::now(), cx);
                c.set_connect_steps_for_test(
                    id,
                    vec![
                        step(
                            "Run cloudflared",
                            SshStepState::Failed { detail: "It ended with code 1".into(), help: "Its own words say why.".into(), said: Some("login expired".into()), ms: 1240 },
                        ),
                        step("SSH app@bastion.example.com:22", SshStepState::Waiting),
                    ],
                    cx,
                );
            })
        });
        look(cx, window, |window, _| {
            assert_eq!(window.find("connect-box-title").label(), Some("Couldn’t connect"));
            assert!(window.find("connect-box-steps-0").label().is_some_and(|l| l.starts_with("Run cloudflared, failed")));
            assert!(window.try_find("connect-box-steps-0-said").is_some(), "the program's words stand under it");
            assert!(window.try_find("connect-box-steps-0-fix").is_some(), "Try again");
        });
        // What they are is read where it can be: in what Copy details takes.
        look(cx, window, |window, cx| window.click("connect-box-copy", cx));
        let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text())).unwrap_or_default();
        assert!(copied.contains("login expired"), "{copied}");
        look(cx, window, |window, cx| window.click("connect-box-hide", cx));
        look(cx, window, |window, _| assert!(window.try_find("connect-box").is_none(), "put away"));
    }

    #[gpui_kit::test]
    fn a_program_that_takes_long_says_what_it_may_want(cx: &mut TestAppContext) {
        let (window, id) = open(cx);
        cx.update(|cx| {
            ConnectionRegistry::global(cx).update(cx, |c, cx| {
                c.connecting_for_test(id, cx);
                c.set_connect_steps_for_test(id, vec![step("Run cloudflared", SshStepState::Running { said: None })], cx);
            })
        });
        look(cx, window, |window, _| assert_eq!(window.find("connect-box-title").label(), Some("Connecting")));
        cx.executor().advance_clock(Duration::from_secs(7));
        look(cx, window, |window, _| {
            let line = window.find("connect-box-steps-0").label().unwrap_or_default().to_string();
            assert!(line.contains("no way through yet"), "{line}");
            assert!(window.try_find("connect-box-stop").is_some());
        });
    }
}
