//! What each update state says (board "app-update"): the Preferences row's
//! title, hint, tone and control, and the reasons a check or download gives.
//! It claims only what was observed: a time is the last successful check's,
//! "up to date" only after a check in this run, and a download is "deleted"
//! only when it is gone.
//!
//! Not here: the state itself (`update.rs`) or how a row is drawn
//! (`preferences/updates.rs`).

use chrono::{DateTime, Datelike as _, Local, Utc};
use jnana_ui::system::Tone;
use jnana_update::{CheckError, StageError, Version};

use super::{Failure, Phase, Unavailable, Updater};

/// The install command (README), for a copy that can't update itself.
pub const INSTALL_COMMAND: &str = "curl -fsSL https://raw.githubusercontent.com/ravikirankalal/Jnana/main/script/install-macos.sh | bash";
/// What that command does, said above it.
pub const INSTALL_SAYS: &str = "This command quits Jnana and installs the newest release into /Applications, or ~/Applications if you can't write there:";

/// The release's page on GitHub, from what was published.
pub fn release_page(page: &str, version: &Version) -> String {
    if page.starts_with("https://") {
        page.to_string()
    } else {
        format!("https://github.com/ravikirankalal/Jnana/releases/tag/v{version}")
    }
}

/// The row's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Check { label: &'static str, loading: bool },
    Restart,
}

/// The Updates group's status row.
#[derive(Clone, Debug)]
pub struct Row {
    pub title: String,
    pub hint: String,
    pub tone: Tone,
    pub control: Option<Control>,
    /// What's new: the label and the page.
    pub notes: Option<(String, String)>,
    /// The install command belongs under the row.
    pub command: bool,
    /// A bar under the row: the share done, or sliding when unknown.
    pub progress: Option<Option<f32>>,
}

/// A download or its check, as the status bar, its popover and the row say it.
#[derive(Clone, Debug)]
pub struct UnderWay {
    /// The status bar's words.
    pub item: String,
    /// The popover's title; the row's adds an ellipsis.
    pub title: String,
    /// The share of the download done, when its size is known.
    pub share: Option<f32>,
    /// "18.4 of 42.7 MB" or "18.4 MB so far"; `None` while checking.
    pub amount: Option<String>,
    /// What's new, offered beside a download of known size (board).
    pub notes: Option<String>,
}

/// What a download says until it is installed.
pub const LATER: &str = "Nothing installs until you restart to update.";

impl Row {
    fn new(title: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { title: title.into(), hint: hint.into(), tone: Tone::Normal, control: None, notes: None, command: false, progress: None }
    }

    fn bar(mut self, share: Option<f32>) -> Self {
        self.progress = Some(share);
        self
    }

    fn toned(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    fn control(mut self, control: Control) -> Self {
        self.control = Some(control);
        self
    }

    fn check(self, label: &'static str) -> Self {
        self.control(Control::Check { label, loading: false })
    }
}

/// Megabytes as macOS counts them.
fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e6)
}

impl Updater {
    /// The download or check under way, if one is.
    pub fn under_way(&self) -> Option<UnderWay> {
        match self.phase() {
            Phase::Downloading(version) => {
                let download = self.download.as_ref()?;
                let share = download.size.map(|size| (download.bytes as f32 / size as f32).min(1.));
                let amount = match download.size {
                    Some(size) => format!("{} of {} MB", mb(download.bytes.min(size)), mb(size)),
                    None => format!("{} MB so far", mb(download.bytes)),
                };
                Some(UnderWay {
                    item: share.map_or_else(|| "Downloading".into(), |s| format!("Downloading {}%", (s * 100.) as u32)),
                    title: format!("Downloading Jnana {version}"),
                    share,
                    amount: Some(amount),
                    notes: share.map(|_| release_page(&download.page, version)),
                })
            }
            Phase::Verifying(version) => Some(UnderWay {
                item: "Checking update".into(),
                title: format!("Checking Jnana {version}"),
                share: None,
                amount: None,
                notes: None,
            }),
            _ => None,
        }
    }

    /// A download that didn't arrive (not one that failed its check): the
    /// title and why.
    pub fn download_failed(&self) -> Option<(String, String)> {
        match self.failure() {
            Some(Failure::Stage { version, why, verification: false }) if *self.phase() == Phase::Idle => {
                Some((format!("{version} didn't download"), why.clone()))
            }
            _ => None,
        }
    }

    /// The status row as things stand.
    pub fn row(&self) -> Row {
        let current = self.current();
        if let Some(why) = self.unavailable() {
            return unavailable(why);
        }
        if let Some(version) = self.installed() {
            return Row::new(format!("Jnana {version} is installed"), format!("Quit and open Jnana to use it. You are running {current}."));
        }
        if let Some(ready) = self.ready() {
            let version = &ready.staged.version;
            if *self.phase() == Phase::Installing {
                return Row::new(format!("Installing Jnana {version}…"), "Jnana restarts when it is done.");
            }
            let mut row = match self.failure() {
                Some(Failure::Install(why)) => Row::new(format!("{version} wasn't installed"), format!("{why}. You are still on {current}.")).toned(Tone::Danger),
                _ => Row::new(format!("Jnana {version} is ready"), format!("Downloaded and checked. You have {current}.")),
            };
            row.notes = Some((format!("What's new in {version}"), release_page(&ready.page, version)));
            return row.control(Control::Restart);
        }
        match self.phase() {
            Phase::Checking => return Row::new("Checking for updates…", format!("You have {current}")).control(Control::Check { label: "Check now", loading: true }),
            Phase::Downloading(_) | Phase::Verifying(_) => {
                if let Some(now) = self.under_way() {
                    let hint = match &now.amount {
                        Some(amount) => format!("{amount}. {LATER}"),
                        None => "Downloaded. Checking it before it can be installed.".to_string(),
                    };
                    return Row::new(format!("{}…", now.title), hint).bar(now.share);
                }
            }
            Phase::Idle | Phase::Installing => {}
        }
        let now = Local::now();
        match self.failure() {
            Some(Failure::Check(why)) => {
                let last = match self.last_checked {
                    Some(at) => format!("Last successful check: {}.", when(at, now)),
                    None => "No check has succeeded yet.".to_string(),
                };
                return Row::new("Couldn't check for updates", format!("{why} {last}")).toned(Tone::Warning).check("Try again");
            }
            Some(Failure::Stage { version, why, verification }) => {
                let (title, tone) = if *verification {
                    (format!("{version} failed its check and wasn't installed"), Tone::Danger)
                } else {
                    (format!("{version} didn't download"), Tone::Warning)
                };
                return Row::new(title, why.clone()).toned(tone).check("Try again");
            }
            Some(Failure::Install(_)) | None => {}
        }
        let Some(at) = self.last_checked else {
            let off = if self.automatic() { "" } else { " Automatic checks are off." };
            return Row::new("Not checked yet", format!("You have {current}.{off}")).check("Check now");
        };
        let checked = format!("Last checked {}", when(at, now));
        match (&self.found, self.checked_now) {
            (Some(found), _) => Row::new(format!("{found} was available when last checked"), checked),
            (None, true) => Row::new(format!("Jnana {current} is up to date"), checked),
            (None, false) => Row::new("No newer version when last checked", checked),
        }
        .check("Check now")
    }
}

fn unavailable(why: &Unavailable) -> Row {
    let off = |hint: &str| Row::new("Updating is off", hint);
    let here = |hint: String| {
        let mut row = Row::new("Jnana can't update itself here", hint).toned(Tone::Warning);
        row.command = true;
        row
    };
    match why {
        Unavailable::NotBundled => off("This is a development build, not running from Jnana.app."),
        Unavailable::Automation => off("The automation driver is on."),
        Unavailable::NotMac => off("Updating in place is for the macOS app."),
        Unavailable::OtherArch => off("Releases are published for Apple Silicon only."),
        Unavailable::NoFolder => off("Jnana's settings folder is unavailable, so there is nowhere to download to."),
        Unavailable::NoKey => {
            let mut row = off("This build has no release key, so it couldn't check that an update is genuine.");
            row.command = true;
            row
        }
        Unavailable::Translocated => here("It is running from a temporary copy: it was opened from Downloads without being moved.".into()),
        Unavailable::NotWritable(folder) => here(format!("You can't write to the folder it is in, {}.", folder.display())),
    }
}

/// "today at 09:12", "19 Dec at 18:40".
pub(crate) fn when(at: DateTime<Utc>, now: DateTime<Local>) -> String {
    let at = at.with_timezone(&Local);
    let day = if at.date_naive() == now.date_naive() {
        "today".to_string()
    } else if at.year() == now.year() {
        at.format("%-d %b").to_string()
    } else {
        at.format("%-d %b %Y").to_string()
    };
    format!("{day} at {}", at.format("%H:%M"))
}

pub(super) fn check_failed(error: &CheckError) -> String {
    match error {
        // curl -f: "The requested URL returned error: 403".
        CheckError::Unreachable(why) => match why.rsplit_once("returned error: ") {
            Some((_, code)) => format!("api.github.com answered with an error: {}.", code.trim()),
            None => "api.github.com couldn't be reached.".into(),
        },
        CheckError::Unreadable(_) => "GitHub's answer couldn't be read.".into(),
        CheckError::Local(why) => format!("Jnana's update folder couldn't be used: {why}."),
    }
}

/// Why a fetch failed, as a sentence: curl's exit code where it gave one,
/// else its own words.
fn download_reason(why: &str) -> String {
    let code = why.split_once("curl: (").and_then(|(_, rest)| rest.split_once(')')).and_then(|(n, _)| n.parse::<u32>().ok());
    match code {
        Some(6 | 7) => "GitHub couldn't be reached.".into(),
        Some(28) => "The download timed out.".into(),
        Some(18 | 52 | 55 | 56 | 92) => "The connection was lost.".into(),
        Some(22) => match why.rsplit_once("returned error: ") {
            Some((_, code)) => format!("GitHub answered with an error: {}.", code.trim()),
            None => "GitHub answered with an error.".into(),
        },
        Some(23) => "It couldn't be written to disk.".into(),
        _ => format!("The download failed: {}.", why.trim_end_matches('.')),
    }
}

/// The reason, and whether it was the verification that failed. `kept`: the
/// download could not be removed.
pub(super) fn stage_failed(error: &StageError, kept: bool, current: &Version) -> (String, bool) {
    let (why, verification) = match error {
        StageError::Signature => ("Its signature doesn't match Jnana's key".to_string(), true),
        StageError::Checksum => ("The download's SHA-256 doesn't match the signed one".to_string(), true),
        StageError::Download(why) => {
            let said = download_reason(why);
            let left = if kept { " What arrived is still in Jnana's updates folder." } else { "" };
            return (format!("{said}{left} You still have {current}."), false);
        }
        StageError::Manifest | StageError::Unpack(_) | StageError::Bundle(_) => (error.to_string(), true),
    };
    let download = if kept { "The download is still in Jnana's updates folder" } else { "The download was deleted" };
    (format!("{why}. {download}; you still have {current}."), verification)
}
