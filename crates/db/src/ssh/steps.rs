//! "Test tunnel" as it goes: each step's state, told as it changes (running,
//! asking, the program's words, done, failed).
//! Not here: the tunnel itself ([`super`]), how the steps are drawn (the
//! app).

use std::time::{Duration, Instant};

use uuid::Uuid;

use super::{Env, Signed, ask, climb, host_port, open_in, program, program_of, reason, step_labels_with};
use crate::{ConnectionProfile, SshTunnel};

/// Where one step stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshStepState {
    Waiting,
    Running { said: Option<String> },
    /// Waiting its turn behind other sign-ins; `said` is Jnana's own words for
    /// it, not the server's.
    Queued { said: String },
    /// The person is being asked ([`super::ssh_waiting`] has what).
    Asking,
    Passed { detail: String, ms: u64 },
    Failed { detail: String, help: String, said: Option<String>, ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshStep {
    pub label: String,
    pub state: SshStepState,
}

/// How often a running step's words and questions are looked for.
const LOOK: Duration = Duration::from_millis(200);

enum Told {
    Passed(usize, String, u64),
    Failed(usize, String, u64),
}

/// The steps of `profile`'s tunnel, tried in turn, `on_change` told each time
/// they change. `true`: it works. Dropping the future stops it, its program
/// included.
pub async fn test_tunnel_live(profile: &ConnectionProfile, on_change: impl FnMut(&[SshStep]) + Send) -> bool {
    let Some(ssh) = profile.ssh.clone() else { return false };
    let target = (profile.host.clone(), profile.port);
    let id = profile.id;
    let env = Env::of_this_computer();
    let run = run(&ssh, &env, Some((&target.0, target.1)), id, on_change);
    ask::for_profile(id, profile.display_name(), run).await
}

/// [`test_tunnel_live`] with what of the computer it reads.
pub(super) async fn run(
    ssh: &SshTunnel,
    env: &Env,
    target: Option<(&str, u16)>,
    profile: Uuid,
    mut on_change: impl FnMut(&[SshStep]) + Send,
) -> bool {
    // The program is a step of its own, before the hop it leads to.
    let program = program_of(ssh, env);
    let extra = usize::from(program.is_some());
    let mut labels: Vec<String> = program.iter().map(|name| format!("Run {name}")).collect();
    labels.extend(step_labels_with(ssh, env).into_iter().map(|hop| format!("SSH {hop}")));
    labels.extend(target.map(|(host, port)| format!("Tunnel to {}", host_port(host, port))));
    let mut steps: Vec<SshStep> =
        labels.into_iter().map(|label| SshStep { label, state: SshStepState::Waiting }).collect();
    let mut at = 0;
    if let Some(step) = steps.first_mut() {
        step.state = SshStepState::Running { said: None };
    }
    on_change(&steps);

    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let env = env.clone();
    let attempt = async {
        let mut started = Instant::now();
        let mut on_hop = |i: usize, result: Result<Signed, &str>| {
            let ms = started.elapsed().as_millis() as u64;
            started = Instant::now();
            let _ = tell.send(match result {
                Ok(signed) => Told::Passed(i, signed.detail(), ms),
                Err(why) => Told::Failed(i, why.to_string(), ms),
            });
        };
        match target {
            Some(target) => open_in(ssh, &env, target, &mut on_hop).await.map(drop).is_ok(),
            None => climb(ssh, &env, &mut on_hop).await.map(drop).is_ok(),
        }
    };
    tokio::pin!(attempt);
    let heard = env.heard.clone();
    let mut look = tokio::time::interval(LOOK);
    let mut done: Option<bool> = None;
    loop {
        tokio::select! {
            biased;
            event = told.recv(), if done.is_none() || !told.is_empty() => match event {
                Some(Told::Passed(i, detail, ms)) => {
                    // The program's step passes with the hop it led to.
                    if extra == 1 && i == 0 {
                        steps[0].state = SshStepState::Passed { detail: String::new(), ms };
                    }
                    at = i + extra + 1;
                    if let Some(step) = steps.get_mut(i + extra) {
                        step.state = SshStepState::Passed { detail, ms };
                    }
                    if let Some(next) = steps.get_mut(at) {
                        next.state = SshStepState::Running { said: None };
                    }
                    on_change(&steps);
                }
                Some(Told::Failed(i, why, ms)) => {
                    let short = reason::ssh_reason(&why);
                    // A program's failure is its own step's.
                    let failed = if short == "Program failed" && extra == 1 { 0 } else { i + extra };
                    let said = heard.lock().as_ref().and_then(program::Heard::said);
                    if let Some(step) = steps.get_mut(failed) {
                        step.state = SshStepState::Failed { detail: short.to_string(), help: why, said, ms };
                    }
                    for step in steps.iter_mut().skip(failed + 1) {
                        step.state = SshStepState::Waiting;
                    }
                    on_change(&steps);
                }
                None => break,
            },
            works = &mut attempt, if done.is_none() => done = Some(works),
            _ = look.tick(), if done.is_none() => {
                let asking = super::ssh_waiting().iter().any(|w| w.profile == profile && w.live);
                let queued = env.reached.queued.borrow().clone();
                let state = if asking {
                    SshStepState::Asking
                } else if let Some(said) = queued {
                    SshStepState::Queued { said }
                } else {
                    SshStepState::Running { said: heard.lock().as_ref().and_then(program::Heard::said) }
                };
                if let Some(step) = steps.get_mut(at)
                    && step.state != state
                    && matches!(step.state, SshStepState::Running { .. } | SshStepState::Queued { .. } | SshStepState::Asking)
                {
                    step.state = state;
                    on_change(&steps);
                }
            }
        }
        if done.is_some() && told.is_empty() {
            break;
        }
    }
    done.unwrap_or(false)
}
