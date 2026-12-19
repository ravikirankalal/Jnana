//! AnswerFacts: what an agent was told, as plain facts (canvas component
//! AnswerFacts, phase 17). One row per field of the answer, in the order
//! the agent got them, nothing dropped or invented: labels in sentence case,
//! codes in words, `by` as who, steps and the transaction as phrases,
//! numbers grouped. The JSON itself is never drawn: "Copy exact answer"
//! puts it on the clipboard (and the Activity export keeps it).
//!
//! The words come from [`AnswerText`], the pure part: it knows nothing of
//! drawing, so the Activity export's readable column and tests use it too.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{App, ClipboardItem, FontWeight, InteractiveElement as _, IntoElement, StatefulInteractiveElement as _, ParentElement as _, RenderOnce, Role, SharedString, Styled as _, Window};
use serde_json::{Map, Value};

use crate::system::{FactList, IconButton, Tone, words};
use crate::AppIcon;

/// How a fact's value reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactLook {
    Plain,
    /// In its tone's colour ("Completed" in Success, an error in Danger).
    Toned(Tone),
    /// Monospace: SQL, a SQLSTATE, a database message, a tool name.
    Mono,
}

/// One row of an answer in plain words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub label: String,
    pub value: String,
    pub look: FactLook,
}

impl Fact {
    fn new(label: impl Into<String>, value: impl Into<String>, look: FactLook) -> Self {
        Self { label: label.into(), value: value.into(), look }
    }
}

/// Turns an answer into ordered plain-word facts. No drawing.
pub struct AnswerText;

impl AnswerText {
    /// The answer's fields as facts, in the order the agent got them.
    pub fn facts(answer: &Value) -> Vec<Fact> {
        let mut rows = Vec::new();
        match answer {
            Value::Object(fields) => {
                for (key, value) in fields {
                    top_level(key, value, fields, &mut rows);
                }
            }
            other => rows.push(Fact::new("Answer", word("", other, None), FactLook::Plain)),
        }
        rows
    }

    /// The facts on one line ("Status: Stopped · Run: c4 · By: You"), for
    /// the Activity export's readable column.
    pub fn line(answer: &Value) -> String {
        Self::facts(answer).into_iter().map(|f| format!("{}: {}", f.label, f.value)).collect::<Vec<_>>().join(" · ")
    }
}

/// One top-level field: most are one row; an error object and the steps
/// read as their own rows.
fn top_level(key: &str, value: &Value, siblings: &Map<String, Value>, rows: &mut Vec<Fact>) {
    match (key, value) {
        ("error", Value::Object(error)) => {
            let code = error.get("code").map(|c| code_words(&text_of(c))).unwrap_or_else(|| "Error".into());
            let at = error.get("step").map(|s| format!(", at step {}", word("step", s, None))).unwrap_or_default();
            rows.push(Fact::new("Error", format!("{code}{at}"), FactLook::Toned(Tone::Danger)));
            for (k, v) in error.iter().filter(|(k, _)| *k != "code" && *k != "step") {
                rows.push(row(k, v, error));
            }
        }
        ("steps", Value::Object(steps)) => {
            rows.push(Fact::new("Steps", step_counts(steps), FactLook::Plain));
            for (k, v) in steps.iter().filter(|(k, _)| !COUNTS.contains(&k.as_str())) {
                rows.push(row(k, v, steps));
            }
        }
        _ => rows.push(row(key, value, siblings)),
    }
}

fn row(key: &str, value: &Value, siblings: &Map<String, Value>) -> Fact {
    let look = if is_mono(key, value, siblings) { FactLook::Mono } else { tone_of(key, value).map_or(FactLook::Plain, FactLook::Toned) };
    Fact::new(label(key), word(key, value, Some(siblings)), look)
}

/// The step counts, in this order.
const COUNTS: [&str; 4] = ["done", "refused", "declined", "failed"];

/// Fields whose values are identifiers or code: monospace.
const MONO: [&str; 8] = ["sqlstate", "sql", "tool", "next", "session", "logs", "db_message", "server_message"];

/// A key's label in sentence case ("not_run" → "Not run").
pub(crate) fn label(key: &str) -> String {
    match key {
        "ok" => "OK".into(),
        "sqlstate" => "SQLSTATE".into(),
        "sql" => "SQL".into(),
        "not_run" => "Not run".into(),
        "not_done" => "Not done".into(),
        "waits_for_user" => "Waits for you".into(),
        "db_message" | "server_message" => "Database message".into(),
        _ => sentence(&key.replace('_', " ")),
    }
}

/// The label inside a phrase: lower case, unless it is an acronym.
fn phrase_label(key: &str) -> String {
    let l = label(key);
    let mut chars = l.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if second.is_lowercase() || second == ' ' => first.to_lowercase().chain(l.chars().skip(1)).collect(),
        _ => l,
    }
}

/// The first letter in upper case, the rest as it is.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A code in words ("connection_busy" → "Connection busy").
fn code_words(code: &str) -> String {
    match code {
        "declined" => "Declined by you".into(),
        "db_error" => "Database error".into(),
        "needs_name" => "Needs a name".into(),
        "bad_args" => "Bad arguments".into(),
        other => sentence(&other.replace('_', " ")),
    }
}

/// `by` as who.
fn who(by: &str) -> String {
    match by {
        "user" => "You".into(),
        "limit" => "A limit".into(),
        "jnana" => "Jnana".into(),
        "agent" => "The agent".into(),
        "always_allow" => "Always allow".into(),
        other => other.into(),
    }
}

/// What a paused step waits for.
fn waits_words(what: &str) -> String {
    match what {
        "approval" => "your OK".into(),
        "ask_to_run" => "you to run it".into(),
        "commit" => "your Commit".into(),
        other => other.replace('_', " "),
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Whether a message is the database's own words (kept mono): a message
/// beside a SQLSTATE, or one that reads like a server's.
fn db_message(text: &str, siblings: Option<&Map<String, Value>>) -> bool {
    if siblings.is_some_and(|s| s.contains_key("sqlstate")) {
        return true;
    }
    let first = text.split_whitespace().next().unwrap_or_default();
    (first.ends_with("Error:") && first.starts_with(|c: char| c.is_ascii_uppercase()))
        || text.starts_with("ORA-")
        || text.starts_with("ERROR:")
        || text.starts_with("column ")
        || text.starts_with("relation ")
}

fn is_mono(key: &str, value: &Value, siblings: &Map<String, Value>) -> bool {
    MONO.contains(&key) || (key == "message" && matches!(value, Value::String(s) if db_message(s, Some(siblings))))
}

fn tone_of(key: &str, value: &Value) -> Option<Tone> {
    match (key, value) {
        ("status", Value::String(s)) => match s.as_str() {
            "completed" | "done" | "ok" | "registered" | "resumed" | "saved" | "committed" => Some(Tone::Success),
            "error" | "refused" | "failed" | "dry_run_failed" | "completed_with_errors" => Some(Tone::Danger),
            _ => None,
        },
        ("ok", Value::Bool(false)) => Some(Tone::Warning),
        ("code" | "error", _) => Some(Tone::Danger),
        _ => None,
    }
}

/// A number with its thousands grouped ("1284" → "1,284").
pub(crate) fn grouped(n: &serde_json::Number) -> String {
    let text = n.to_string();
    let (sign, rest) = text.strip_prefix('-').map_or(("", text.as_str()), |r| ("-", r));
    let (whole, fraction) = rest.split_once('.').map_or((rest, None), |(w, f)| (w, Some(f)));
    if whole.len() <= 3 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return text;
    }
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}{}", fraction.map(|f| format!(".{f}")).unwrap_or_default())
}

fn count(value: &Value) -> String {
    match value {
        Value::Number(n) => grouped(n),
        other => text_of(other),
    }
}

/// "7 done, 0 refused, 0 declined, 0 failed": the counts the answer has.
fn step_counts(steps: &Map<String, Value>) -> String {
    let parts: Vec<String> = COUNTS.iter().filter_map(|k| steps.get(*k).map(|v| format!("{} {k}", count(v)))).collect();
    if parts.is_empty() { "None counted".into() } else { parts.join(", ") }
}

/// "Open, 1 write, 1,284 rows changed, waiting for your Commit".
fn transaction(t: &Map<String, Value>) -> String {
    let mut parts = Vec::new();
    for (k, v) in t {
        let part = match (k.as_str(), v) {
            ("open", Value::Bool(open)) => if *open { "Open" } else { "Closed" }.to_string(),
            ("writes", Value::Number(n)) => format!("{} {}", grouped(n), if n.as_u64() == Some(1) { "write" } else { "writes" }),
            ("rows_changed", Value::Number(n)) => format!("{} {} changed", grouped(n), if n.as_u64() == Some(1) { "row" } else { "rows" }),
            ("waits_for_user", Value::Bool(waits)) => if *waits { "waiting for your Commit" } else { "not waiting for you" }.to_string(),
            _ => format!("{} {}", phrase_label(k), word(k, v, Some(t))),
        };
        parts.push(part);
    }
    sentence(&parts.join(", "))
}

/// Nested steps: the counts, then what else they hold ("7 done, 1 refused,
/// not done: step 4, tool run").
fn steps_phrase(s: &Map<String, Value>) -> String {
    let extra = s.iter().filter(|(k, _)| !COUNTS.contains(&k.as_str())).map(|(k, v)| format!("{}: {}", phrase_label(k), word(k, v, Some(s))));
    std::iter::once(step_counts(s)).chain(extra).collect::<Vec<_>>().join(", ")
}

/// A nested object as one phrase: "run c4, status Stopped, by Jnana".
fn phrase(o: &Map<String, Value>) -> String {
    o.iter()
        .map(|(k, v)| match (k.as_str(), v) {
            ("steps", Value::Object(s)) => steps_phrase(s),
            ("not_run" | "not_done", _) => format!("{}: {}", phrase_label(k), word(k, v, Some(o))),
            _ => format!("{} {}", phrase_label(k), word(k, v, Some(o))),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A list: sentences joined as sentences, names and numbers by commas.
fn list(key: &str, items: &[Value]) -> String {
    if items.is_empty() {
        return "None".into();
    }
    // The code's own output, exactly as it was logged.
    if key == "logs" {
        return items.iter().map(text_of).collect::<Vec<_>>().join(" · ");
    }
    let sentences = items.iter().any(|v| matches!(v, Value::Object(_)) || matches!(v, Value::String(s) if s.contains(' ')));
    if sentences {
        items
            .iter()
            .map(|v| {
                let text = match v {
                    Value::Object(o) => phrase(o),
                    other => word(key, other, None),
                };
                sentence(text.trim_end_matches('.'))
            })
            .collect::<Vec<_>>()
            .join(". ")
    } else {
        items.iter().map(|v| word(key, v, None)).collect::<Vec<_>>().join(", ")
    }
}

/// A value in words, for its key.
fn word(key: &str, value: &Value, siblings: Option<&Map<String, Value>>) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::Number(n) => grouped(n),
        Value::String(s) => match key {
            "status" => sentence(&s.replace('_', " ")),
            "by" => who(s),
            "code" | "error" => code_words(s),
            "waits_for" => waits_words(s),
            "message" if db_message(s, siblings) => s.clone(),
            "message" | "hint" => sentence(s),
            _ => s.clone(),
        },
        Value::Array(items) => list(key, items),
        Value::Object(o) => match key {
            "steps" => steps_phrase(o),
            "transaction" => transaction(o),
            _ => phrase(o),
        },
    }
}

type OnCopy = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct AnswerFacts {
    id: SharedString,
    agent: SharedString,
    answer: Value,
    caption: Option<SharedString>,
    on_copy: Option<OnCopy>,
}

impl AnswerFacts {
    /// `agent` is who was told ("RaviBot"; "" before it has a name).
    pub fn new(id: impl Into<SharedString>, agent: &str, answer: &Value) -> Self {
        Self { id: id.into(), agent: SharedString::from(agent.to_string()), answer: answer.clone(), caption: None, on_copy: None }
    }

    /// A caption other than "What RaviBot was told".
    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.caption = Some(caption.into()).filter(|c: &SharedString| !c.is_empty());
        self
    }

    /// Called after Copy exact answer put the verbatim answer on the
    /// clipboard (to show "Copied").
    pub fn on_copy(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(handler));
        self
    }

    /// "What RaviBot was told" ("What the agent was told" before a name).
    pub fn caption_for(agent: &str) -> String {
        if agent.is_empty() { "What the agent was told".into() } else { format!("What {agent} was told") }
    }

    /// The Copy exact answer button's id ("{id}-copy").
    pub fn copy_id(id: &str) -> SharedString {
        format!("{id}-copy").into()
    }
}

impl RenderOnce for AnswerFacts {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let caption = self.caption.unwrap_or_else(|| AnswerFacts::caption_for(&self.agent).into());
        // Verbatim: the answer as the agent got it, never drawn.
        let exact = self.answer.to_string();
        let on_copy = self.on_copy;
        // B2 (Run 7): "by: agent" names the agent by its registered name.
        let agent = self.agent.clone();
        let named = move |mut f: Fact| {
            if f.label == "By" && f.value == "The agent" && !agent.is_empty() {
                f.value = agent.to_string();
            }
            f
        };
        let facts = AnswerText::facts(&self.answer).into_iter().map(named).fold(FactList::new(format!("{}-facts", self.id)), |list, f| match f.look {
            FactLook::Plain => list.fact(f.label, f.value),
            FactLook::Toned(tone) => list.fact_tone(f.label, f.value, tone),
            FactLook::Mono => list.fact_mono(f.label, f.value),
        });
        v_flex()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(caption.clone())
            .test_support()
            .w_full()
            .min_w_0()
            .gap_0p5()
            .px_2()
            .pt_0p5()
            .pb_1p5()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                h_flex()
                    .w_full()
                    .min_h_6()
                    .items_center()
                    .gap_2()
                    .child(words(caption).id(SharedString::from(format!("{}-caption", self.id))).flex_1().min_w_0().truncate().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground))
                    .child(IconButton::new(AnswerFacts::copy_id(&self.id), AppIcon::Copy, "Copy exact answer").tone(Tone::Muted).on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(exact.clone()));
                        if let Some(copied) = &on_copy {
                            copied(window, cx);
                        }
                    })),
            )
            .child(facts)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;
    use serde_json::json;

    use super::*;
    use crate::system::harness;

    fn rows(answer: Value) -> Vec<(String, String, FactLook)> {
        AnswerText::facts(&answer).into_iter().map(|f| (f.label, f.value, f.look)).collect()
    }

    fn plain(label: &str, value: &str) -> (String, String, FactLook) {
        (label.into(), value.into(), FactLook::Plain)
    }

    fn mono(label: &str, value: &str) -> (String, String, FactLook) {
        (label.into(), value.into(), FactLook::Mono)
    }

    fn toned(label: &str, value: &str, tone: Tone) -> (String, String, FactLook) {
        (label.into(), value.into(), FactLook::Toned(tone))
    }

    /// The canvas's own example (board AnswerFacts).
    #[test]
    fn a_stopped_run_reads_as_plain_facts_in_order() {
        let answer = json!({
            "status": "stopped", "run": "c4", "by": "user",
            "steps": {"done": 7, "refused": 0, "declined": 0, "failed": 0},
            "not_run": ["The code after step 7 did not run"],
            "transaction": {"open": true, "writes": 1, "rows_changed": 1284, "waits_for_user": true}
        });
        assert_eq!(
            rows(answer.clone()),
            [
                plain("Status", "Stopped"),
                plain("Run", "c4"),
                plain("By", "You"),
                plain("Steps", "7 done, 0 refused, 0 declined, 0 failed"),
                plain("Not run", "The code after step 7 did not run"),
                plain("Transaction", "Open, 1 write, 1,284 rows changed, waiting for your Commit"),
            ]
        );
        assert_eq!(
            AnswerText::line(&answer),
            "Status: Stopped · Run: c4 · By: You · Steps: 7 done, 0 refused, 0 declined, 0 failed · Not run: The code after step 7 did not run · \
             Transaction: Open, 1 write, 1,284 rows changed, waiting for your Commit"
        );
    }

    #[test]
    fn status_takes_its_tone_and_codes_read_in_words() {
        assert_eq!(rows(json!({"status": "completed"})), [toned("Status", "Completed", Tone::Success)]);
        assert_eq!(rows(json!({"status": "dry_run_failed"})), [toned("Status", "Dry run failed", Tone::Danger)]);
        assert_eq!(rows(json!({"status": "paused"})), [plain("Status", "Paused")]);
        assert_eq!(
            rows(json!({"code": "connection_busy", "message": "shop is held by OrdersBot", "hint": "wait for it, or ask the user to release it"})),
            [
                toned("Code", "Connection busy", Tone::Danger),
                plain("Message", "Shop is held by OrdersBot"),
                plain("Hint", "Wait for it, or ask the user to release it"),
            ]
        );
        assert_eq!(rows(json!({"code": "needs_name"})), [toned("Code", "Needs a name", Tone::Danger)]);
        assert_eq!(rows(json!({"code": "declined"})), [toned("Code", "Declined by you", Tone::Danger)]);
        assert_eq!(rows(json!({"code": "name_taken"})), [toned("Code", "Name taken", Tone::Danger)]);
        assert_eq!(rows(json!({"ok": false})), [toned("OK", "No", Tone::Warning)]);
    }

    #[test]
    fn database_words_stay_mono_and_verbatim() {
        assert_eq!(
            rows(json!({"step": 6, "status": "error", "sqlstate": "42703", "message": "column \"refund_at\" does not exist"})),
            [
                plain("Step", "6"),
                toned("Status", "Error", Tone::Danger),
                mono("SQLSTATE", "42703"),
                mono("Message", "column \"refund_at\" does not exist"),
            ]
        );
        assert_eq!(rows(json!({"message": "ORA-00942: table or view does not exist"})), [mono("Message", "ORA-00942: table or view does not exist")]);
        assert_eq!(rows(json!({"sql": "select 1", "tool": "run", "next": "wait_transaction"})), [mono("SQL", "select 1"), mono("Tool", "run"), mono("Next", "wait_transaction")]);
    }

    #[test]
    fn an_error_object_reads_as_its_own_rows() {
        assert_eq!(
            rows(json!({"status": "error", "run": "c3", "error": {"code": "syntax_error", "step": 3, "message": "SyntaxError: unexpected token"}, "steps": {"done": 2, "refused": 0, "declined": 0, "failed": 1}})),
            [
                toned("Status", "Error", Tone::Danger),
                plain("Run", "c3"),
                toned("Error", "Syntax error, at step 3", Tone::Danger),
                mono("Message", "SyntaxError: unexpected token"),
                plain("Steps", "2 done, 0 refused, 0 declined, 1 failed"),
            ]
        );
        assert_eq!(rows(json!({"error": "connection_busy"})), [toned("Error", "Connection busy", Tone::Danger)]);
    }

    #[test]
    fn steps_that_did_not_end_done_get_a_not_done_row() {
        let answer = json!({"steps": {"done": 5, "refused": 1, "declined": 0, "failed": 0, "not_done": [{"step": 4, "tool": "run", "error": "refused"}]}});
        assert_eq!(rows(answer), [plain("Steps", "5 done, 1 refused, 0 declined, 0 failed"), plain("Not done", "Step 4, tool run, error Refused")]);
        // Only the counts the answer has: none invented.
        assert_eq!(rows(json!({"steps": {"done": 3}})), [plain("Steps", "3 done")]);
    }

    #[test]
    fn by_is_who() {
        for (by, who) in [("user", "You"), ("limit", "A limit"), ("jnana", "Jnana"), ("agent", "The agent")] {
            assert_eq!(rows(json!({ "by": by })), [plain("By", who)], "{by}");
        }
    }

    #[test]
    fn numbers_are_grouped_and_lists_joined() {
        assert_eq!(rows(json!({"rows": 1234567, "cost": -1234.5, "limit": 999})), [plain("Rows", "1,234,567"), plain("Cost", "-1,234.5"), plain("Limit", "999")]);
        assert_eq!(rows(json!({"tables": ["orders", "order_items"], "found": []})), [plain("Tables", "orders, order_items"), plain("Found", "None")]);
        assert_eq!(rows(json!({"logs": ["found 3 late", "done"]})), [mono("Logs", "found 3 late · done")]);
        assert_eq!(rows(json!({"done": true, "frees_at": null})), [plain("Done", "Yes"), plain("Frees at", "None")]);
    }

    #[test]
    fn nested_objects_read_as_one_phrase() {
        assert_eq!(
            rows(json!({"renamed": {"from": "RaviBot", "to": "ShopBot", "by": "user", "at": "15:20:04"}})),
            [plain("Renamed", "from RaviBot, to ShopBot, by You, at 15:20:04")]
        );
        assert_eq!(
            rows(json!({"pending": [{"step": 7, "tool": "run", "waits_for": "approval", "request": "r12"}]})),
            [plain("Pending", "Step 7, tool run, waits for your OK, request r12")]
        );
        assert_eq!(
            rows(json!({"transaction": {"open": true, "writes": 2, "rows_changed": 1, "waits_for_user": false, "next": "wait_transaction"}})),
            [plain("Transaction", "Open, 2 writes, 1 row changed, not waiting for you, next wait_transaction")]
        );
    }

    /// Nothing dropped: one row per field (an error object and the steps
    /// add rows, never take any away), and every value's words appear.
    #[test]
    fn nothing_is_dropped() {
        let answer = json!({"status": "completed", "run": "c9", "result": {"late": 3, "ids": [12, 40, 41]}, "logs": ["checked 1,200 orders"], "steps": {"done": 4, "refused": 0, "declined": 0, "failed": 0}});
        let facts = AnswerText::facts(&answer);
        assert_eq!(facts.len(), 5);
        assert_eq!(facts[2], Fact::new("Result", "late 3, ids 12, 40, 41", FactLook::Plain));
        assert_eq!(rows(json!("just words")), [plain("Answer", "just words")]);
        for f in AnswerText::facts(&answer) {
            assert!(!f.value.contains('{') && !f.value.contains('"'), "no JSON in {f:?}");
            assert!(!f.label.contains('_'), "no snake_case in {f:?}");
        }
    }

    #[gpui_kit::test]
    fn it_draws_facts_never_json_and_copies_the_exact_answer(cx: &mut TestAppContext) {
        let copied = Rc::new(Cell::new(0));
        let seen = copied.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            AnswerFacts::new("told-4", "RaviBot", &json!({"status": "stopped", "run": "c4", "by": "user"})).on_copy(move |_, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["What RaviBot was told", "Status", "Stopped", "Run", "c4", "By", "You"]);
            assert_eq!(window.find("told-4").label(), Some("What RaviBot was told"));
            assert_eq!(window.find("told-4-copy").label(), Some("Copy exact answer"));
        });
        harness::act(cx, window, |window, cx| window.click("told-4-copy", cx));
        assert_eq!(copied.get(), 1);
        let text = cx.read_from_clipboard().and_then(|c| c.text());
        assert_eq!(text.as_deref(), Some(r#"{"status":"stopped","run":"c4","by":"user"}"#), "verbatim, in the agent's order");
        assert_eq!(AnswerFacts::caption_for(""), "What the agent was told");
    }
}
