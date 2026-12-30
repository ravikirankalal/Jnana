//! The SSH page's tunnel test (board `ssh-test-tunnel`): the switch with its
//! words and Test tunnel beside it, and the test's steps right under them as
//! they come, with Stop, Copy details and Hide steps.
//!
//! Not here: the SSH fields (`render.rs`), the question a step asks
//! (`crate::ssh_asks`), or signing in (`jnana_db`).

use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Task, Window, div, rems,
};
use jnana_db::{ConnectionProfile, SshChangedKey, SshQuestion, SshStep, SshStepState};
use jnana_ui::system::{Caption, IconButton, LogStep, StatusDot, StepLog, Tone};
use jnana_ui::AppIcon;

use super::ConnectionDialog;
use crate::ssh_asks::SshAsks;

/// The last test, and what it was a test of.
#[derive(Default)]
pub(crate) struct TunnelTest {
    steps: Vec<SshStep>,
    /// The form as it was tested: any change puts the steps away.
    of: Option<ConnectionProfile>,
    /// Whether it worked, once it has ended.
    ended: Option<bool>,
    /// Dropped, it stops the test on the runtime.
    stop: Option<futures::channel::oneshot::Sender<()>>,
    task: Option<Task<()>>,
    /// How long the program that opens the way has run, and what counts it.
    program_secs: u64,
    clock: Option<Task<()>>,
}

/// From here on a program that hasn't opened the way says what it may want.
const SLOW: u64 = 5;

/// How the test stands, as the head over its steps says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stands {
    Testing,
    Works,
    Broken,
}

impl Stands {
    fn title(self) -> &'static str {
        match self {
            Stands::Testing => "Testing the tunnel",
            Stands::Works => "The tunnel works",
            Stands::Broken => "The tunnel doesn’t work",
        }
    }
}

impl TunnelTest {
    /// A test of `profile` is under way.
    pub(crate) fn begin(&mut self, profile: ConnectionProfile) {
        *self = Self { of: Some(profile), ..Self::default() };
    }

    fn progressed(&mut self, steps: Vec<SshStep>) {
        self.steps = steps;
    }

    fn program_runs(&self) -> bool {
        self.steps.iter().any(|s| s.label.starts_with("Run ") && matches!(s.state, SshStepState::Running { .. }))
    }

    pub(crate) fn ended(&mut self, works: bool) {
        self.ended = Some(works);
        self.stop = None;
        self.clock = None;
    }

    /// How the test of the form as it is now stands; `None` once a field
    /// changed.
    fn stands(&self, now: &ConnectionProfile) -> Option<Stands> {
        if self.of.as_ref() != Some(now) {
            return None;
        }
        Some(match self.ended {
            None => Stands::Testing,
            Some(true) => Stands::Works,
            Some(false) => Stands::Broken,
        })
    }
}

/// Takes the secrets of `profile` out of what a step says.
pub(crate) fn scrub(state: &mut SshStepState, profile: &ConnectionProfile) {
    let clean = |words: &mut String| *words = jnana_db::without_secrets(words, profile);
    match state {
        SshStepState::Running { said } => said.iter_mut().for_each(clean),
        SshStepState::Queued { said } => clean(said),
        SshStepState::Passed { detail, .. } => clean(detail),
        SshStepState::Failed { detail, help, said, .. } => {
            clean(detail);
            clean(help);
            said.iter_mut().for_each(clean);
        }
        SshStepState::Waiting | SshStepState::Asking => {}
    }
}

/// "cloudflared" of "/opt/homebrew/bin/cloudflared access ssh …".
fn program_name(command: &str) -> &str {
    let first = command.split_whitespace().next().unwrap_or(command);
    first.rsplit(['/', '\\']).next().unwrap_or(first)
}

/// Whose words a step quotes.
fn speaker(label: &str) -> String {
    match label.strip_prefix("Run ") {
        Some(program) => format!("{program} said"),
        None => "The server said".to_string(),
    }
}

/// The steps as text, for Copy details. The layer below says nothing secret.
pub(crate) fn details(title: &str, steps: &[SshStep]) -> String {
    let mut text = title.to_string();
    for step in steps {
        let how = match &step.state {
            SshStepState::Waiting => "not tried".to_string(),
            SshStepState::Running { .. } => "under way".to_string(),
            SshStepState::Queued { said } => said.clone(),
            SshStepState::Asking => "waiting for your answer".to_string(),
            SshStepState::Passed { detail, ms } if detail.is_empty() => format!("done, {ms} ms"),
            SshStepState::Passed { detail, ms } => format!("done, {detail}, {ms} ms"),
            SshStepState::Failed { detail, help, said, .. } => {
                let mut how = format!("failed: {detail}");
                for more in [Some(help.as_str()), said.as_deref()].into_iter().flatten().filter(|m| !m.is_empty()) {
                    how.push_str("\n  ");
                    how.push_str(more);
                }
                how
            }
        };
        text.push_str(&format!("\n{}: {how}", step.label));
    }
    text
}

impl ConnectionDialog {
    pub(crate) fn test_tunnel(&mut self, cx: &mut Context<Self>) {
        let profile = match self.collect(cx) {
            Ok(p) => p,
            Err((_, e)) => {
                self.advanced_error = Some(e);
                cx.notify();
                return;
            }
        };
        if profile.ssh.is_none() {
            return;
        }
        jnana_db::send_again(&profile);
        crate::ssh_asks::pressed(profile.id, cx);
        self.tunnel.begin(self.preview_profile(cx));
        // Test tunnel is off while it runs: the keyboard moves to Cancel.
        self.pending_focus = Some(super::Focus::Cancel);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<SshStep>>();
        let (stop, stopped) = futures::channel::oneshot::channel::<()>();
        self.tunnel.stop = Some(stop);
        let test = async move {
            let run = jnana_db::by_person(jnana_db::test_tunnel_live(&profile, move |steps: &[SshStep]| {
                _ = tx.unbounded_send(steps.to_vec());
            }));
            match futures::future::select(Box::pin(run), stopped).await {
                futures::future::Either::Left((works, _)) => Some(works),
                futures::future::Either::Right(_) => None,
            }
        };
        let fut = jnana_ui::on_tokio_stoppable(cx, test);
        self.tunnel.task = Some(cx.spawn(async move |this, cx| {
            // The channel ends with the test, so every step is in first.
            while let Some(steps) = rx.next().await {
                let drawn = this.update(cx, |this, cx| this.tunnel_progressed(steps, cx));
                if drawn.is_err() {
                    return;
                }
            }
            if let Some(works) = fut.await {
                _ = this.update(cx, |this, cx| {
                    this.tunnel.ended(works);
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }

    /// Puts a secret that has just signed in, for a hop not saved yet, into
    /// the form's hop, so it is saved with the connection and not asked for
    /// again.
    pub(super) fn take_ssh_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asks) = SshAsks::try_global(cx) else { return };
        let before = self.preview_profile(cx);
        let Some(mut ssh) = before.ssh.clone() else { return };
        if !asks.read(cx).hand_over(self.profile.id, &mut ssh) {
            return;
        }
        self.jumps = ssh.jumps;
        let secret = ssh.secret;
        self.inputs.ssh_secret.update(cx, |input, cx| input.set_value(secret, window, cx));
        // The test that proved it stays shown.
        if self.tunnel.of.as_ref() == Some(&before) {
            self.tunnel.of = Some(self.preview_profile(cx));
        }
        cx.notify();
    }

    /// The changed key this form's last try met.
    pub(super) fn changed_key(&self, cx: &App) -> Option<SshChangedKey> {
        SshAsks::try_global(cx)?.read(cx).changed_key(self.profile.id)
    }

    /// Takes a test's steps as they come, and counts how long a program has
    /// been running without a way through.
    pub(crate) fn tunnel_progressed(&mut self, mut steps: Vec<SshStep>, cx: &mut Context<Self>) {
        // A server's and a program's words are shown and copied: no secret
        // of the form's among them.
        if let Some(tested) = &self.tunnel.of {
            for step in &mut steps {
                scrub(&mut step.state, tested);
            }
        }
        self.tunnel.progressed(steps);
        if !self.tunnel.program_runs() {
            self.tunnel.clock = None;
            self.tunnel.program_secs = 0;
        } else if self.tunnel.clock.is_none() {
            self.tunnel.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let counted = this.update(cx, |this, cx| {
                        this.tunnel.program_secs += 1;
                        cx.notify();
                    });
                    if counted.is_err() {
                        return;
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Stop and Hide steps: the page without them.
    fn put_test_away(&mut self, cx: &mut Context<Self>) {
        self.tunnel = TunnelTest::default();
        // What was pressed goes with the box: the keyboard stays in the form,
        // so that Esc still closes it.
        self.pending_focus = Some(super::Focus::Cancel);
        cx.notify();
    }

    /// Whether the last test failed, for the mark on the page's name.
    pub(super) fn tunnel_failed(&self, now: &ConnectionProfile) -> bool {
        self.tunnel.stands(now) == Some(Stands::Broken)
    }

    /// The switch with its words, and the test beside it.
    pub(super) fn render_tunnel_top(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.tunnel.stands(&self.preview_profile(cx)) == Some(Stands::Testing);
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Connect through an SSH tunnel"))
            .child(Caption::new("ssh-tunnel-note", "Jnana opens the tunnel, then reaches the host on the Connection page through it."));
        let test = self.ssh_on.then(|| {
            Button::new("test-tunnel")
                .outline()
                .small()
                .label("Test tunnel")
                .accessibility_label("Test tunnel")
                .disabled(running)
                .on_click(cx.listener(|this, _, _, cx| this.test_tunnel(cx)))
        });
        h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(words)
            .children(test)
            .child(
                Switch::new("ssh-on")
                    .checked(self.ssh_on)
                    .accessibility_label("Connect through an SSH tunnel")
                    .on_change(cx.listener(|this, on: &bool, window, cx| this.set_ssh_on(*on, window, cx))),
            )
            .into_any_element()
    }

    /// One step as a tunnel's box shows it, here and on a connection's page
    /// (`crate::connect_box`); a step that asks offers its question.
    pub(crate) fn log_step(step: &SshStep, program_secs: u64, profile: uuid::Uuid, cx: &App) -> LogStep {
        let label = step.label.clone();
        let timed = |row: LogStep, ms: u64| if ms > 0 { row.time(Duration::from_millis(ms)) } else { row };
        match &step.state {
            SshStepState::Waiting => LogStep::waiting(label),
            SshStepState::Queued { said } => LogStep::running(label).detail(said.clone()),
            SshStepState::Running { said } => {
                let row = LogStep::running(label);
                let secs = program_secs;
                let row = if step.label.starts_with("Run ") && secs >= SLOW {
                    row.detail("no way through yet")
                        .time(Duration::from_secs(secs))
                        .help("It may want you to do something first, such as signing in on a page it opened in your browser.")
                } else {
                    row
                };
                match said.as_ref().filter(|said| !said.is_empty()) {
                    Some(said) => row.said(speaker(&step.label), said.clone()),
                    None => row,
                }
            }
            SshStepState::Asking => {
                let waiting = SshAsks::try_global(cx).and_then(|asks| asks.read(cx).of_profile(profile).cloned());
                let row = match waiting.as_ref().map(|w| &w.question) {
                    Some(SshQuestion::NewServer { .. }) => {
                        LogStep::asking(label).detail("New server").help("Jnana hasn’t met this server before. Nothing secret has been sent to it.")
                    }
                    Some(_) => LogStep::asking(label).help(waiting.as_ref().map(|w| w.words()).unwrap_or_default()),
                    None => LogStep::asking(label),
                };
                match waiting {
                    Some(w) => row.fix("Answer…", move |_, window, cx| crate::ssh_asks::act(w.id, window, cx)),
                    None => row,
                }
            }
            SshStepState::Passed { detail, ms } => {
                let row = LogStep::passed(label);
                timed(if detail.is_empty() { row } else { row.detail(detail.clone()) }, *ms)
            }
            SshStepState::Failed { detail, help, said, ms } => {
                let mut row = LogStep::failed(label).detail(detail.clone());
                if !help.is_empty() {
                    row = row.help(help.clone());
                }
                if let Some(said) = said.as_ref().filter(|said| !said.is_empty()) {
                    row = row.said(speaker(&step.label), said.clone());
                }
                timed(row, *ms)
            }
        }
    }

    /// The programs allowed to open the way to this tunnel's servers, one
    /// line each, with the way to take that back ("Runs cloudflared ·
    /// Forget").
    pub(super) fn render_allowed_programs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ssh = self.preview_profile(cx).ssh?;
        let programs = jnana_db::allowed_programs(&ssh);
        let lines = programs.into_iter().enumerate().map(|(ix, program)| {
            let name = program_name(&program.command);
            h_flex()
                .gap_1()
                .items_center()
                .child(Caption::new(SharedString::from(format!("ssh-program-{ix}")), format!("Runs {name} ·")))
                .child(
                    Button::new(SharedString::from(format!("ssh-program-forget-{ix}")))
                        .link()
                        .xsmall()
                        .label("Forget")
                        .accessibility_label(format!("Forget {name} for {}", program.host))
                        // The command as allowed, expanded.
                        .tooltip(program.runs.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.advanced_error = jnana_db::forget_program(&program).err();
                            cx.notify();
                        })),
                )
        });
        let lines: Vec<_> = lines.collect();
        (!lines.is_empty()).then(|| v_flex().children(lines).into_any_element())
    }

    /// The test's outcome and its steps, in a box of their own.
    pub(super) fn render_tunnel_answer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ssh_on {
            return None;
        }
        let stands = self.tunnel.stands(&self.preview_profile(cx))?;
        let mut log = StepLog::chain("route", "Steps of the tunnel");
        for step in &self.tunnel.steps {
            log = log.step(Self::log_step(step, self.tunnel.program_secs, self.profile.id, cx));
        }
        let text = (stands != Stands::Testing).then(|| details(stands.title(), &self.tunnel.steps));
        let refused = (stands == Stands::Broken).then(|| self.changed_key(cx)).flatten();
        let refused = refused.map(|key| crate::ssh_asks::refusal::changed_key_facts(&key));
        let theme = cx.theme();
        let (border, radius) = (theme.border, theme.radius);
        let tone = match stands {
            Stands::Testing => None,
            Stands::Works => Some(Tone::Success),
            Stands::Broken => Some(Tone::Danger),
        };
        let head = h_flex().w_full().h(rems(1.8)).px_3().gap_2().items_center();
        let head = match tone {
            Some(tone) => head.bg(tone.faint(cx)).child(StatusDot::new(tone)),
            None => head,
        };
        let head = head
            .child(div().id("tunnel-title").test_support().role(Role::Label).aria_label(stands.title()).text_sm().font_weight(FontWeight::MEDIUM).child(stands.title()))
            .child(div().flex_1());
        let head = match text {
            Some(text) => head
                .child(Button::new("copy-tunnel").ghost().xsmall().label("Copy details").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }))
                .child(IconButton::in_bar("hide-tunnel", AppIcon::Expanded, "Hide steps").on_click(cx.listener(|this, _, _, cx| this.put_test_away(cx)))),
            None => head.child(Button::new("stop-tunnel").ghost().xsmall().label("Stop").on_click(cx.listener(|this, _, _, cx| this.put_test_away(cx)))),
        };
        Some(
            v_flex()
                .id("tunnel-answer")
                .test_support()
                .role(if stands == Stands::Broken { Role::Alert } else { Role::Status })
                .aria_label(SharedString::from(stands.title()))
                .w_full()
                .flex_none()
                .border_1()
                .border_color(border)
                .rounded(radius)
                .overflow_hidden()
                .child(head)
                .child(div().w_full().px_3().py_1().child(log).children(refused))
                .into_any_element(),
        )
    }
}
