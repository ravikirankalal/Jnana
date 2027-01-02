//! The design system's rule, checked over the whole workspace: a
//! component's look is its own (canvas "Jnana: shared components"). A call
//! site passes meaning and content through the component's builders and
//! nothing else; it never chains a style onto it, and no component
//! implements `Styled`. Change the component, and every screen follows.
//!
//! Run with the crate's tests (QA runs them all). A failure names the file,
//! the line and the method that was chained.

use std::path::{Path, PathBuf};

/// Each component, with the builders a call site may chain (its API). A
/// method outside its list is a style override (or an API the canvas
/// doesn't have): add it to the component first, then here.
const COMPONENTS: &[(&str, &[&str])] = &[
    ("StatusDot::new", &["ring", "label", "id"]),
    ("StatusDot::accent", &["ring", "label", "id"]),
    ("StatusDot::environment", &["ring", "label", "id"]),
    ("Tag::new", &["tone", "outlined", "dashed", "mono"]),
    ("Keycap::chord", &["plain"]),
    ("Keycap::text", &["plain"]),
    ("SectionHeader::new", &["meta", "foldable", "band", "large"]),
    ("LoadingRow::new", &["id", "detail", "elapsed"]),
    ("Spinner::new", &["icon", "tone", "accent", "primary", "xsmall", "small", "with_size"]),
    ("LinkButton::new", &["detail", "on_click"]),
    ("CommitBar::new", &["prompt", "narrow", "busy", "waiting", "left", "keeps", "on_roll_back", "on_commit"]),
    ("RollbackClock::new", &["if_left_open", "margin", "keeps"]),
    (
        "IconButton::new",
        &[
            "tone", "pressed", "expanded", "on_click", "selected", "disabled_because", "tooltip", "shortcut", "reveal_on_hover", "dropdown_menu", "dropdown_menu_with_anchor",
            "on_menu_open_change", "loading", "named", "tooltip_lines", "keep_focus_in_place", "badge",
        ],
    ),
    ("IconButton::row_end", &["on_click", "reached_by"]),
    ("IconButton::in_header", &["tone", "pressed", "expanded", "on_click", "selected", "disabled_because", "tooltip"]),
    ("FactList::new", &["fact", "fact_tone", "fact_mono"]),
    ("Disclosure::new", &["open", "lines", "external_trigger", "on_toggle", "told"]),
    ("EmptyState::new", &["tone", "description", "rich_description", "action", "other_action", "inline"]),
    ("BarStart::new", &["window_buttons", "panel_line", "control", "for_tabs"]),
    ("Stamp::new", &["text"]),
    ("PointerRow::new", &["icon", "tone", "on_click"]),
    // `muted`: no agent is live here (board AG, AGL3, AGL8): meaning.
    ("AgentMark::new", &["xsmall", "small", "muted"]),
    ("YouMark::new", &["xsmall", "small"]),
    ("StepRail::new", &["label", "hot", "picked", "on_pick", "run"]),
    ("ConfirmPopover::new", &["line", "strong_line", "confirm", "cancel", "over", "open", "on_open_change", "on_confirm"]),
    ("HoldLine::new", &["release"]),
    ("AllowChip::new", &["item", "on_preferences", "on_revoke"]),
    ("Legend::new", &[]),
    (
        "EventRow::new",
        &[
            "actor_tone", "time", "place", "sentence", "why", "quote", "stamp", "facts", "pointer", "answer", "answer_open", "on_answer", "mark", "compact", "quiet", "rail",
            "rail_end", "selected", "step", "on_click", "in_run", "diff", "told",
            // Phase 23: the server's own words on a failed step (meaning,
            // like ActivityRunRow's `server`).
            "server",
        ],
    ),
    ("RailHead::new", &["meta", "why"]),
    ("StatusHeader::new", &["status", "ring", "working", "sub", "sub_toned", "sub_link", "action", "rail", "hold", "allow", "finished", "run", "rail_run", "agent"]),
    // Phase 17.
    ("RunMark::new", &["ended"]),
    ("RunHead::new", &["ended", "meta", "outcome", "pointer", "time", "told", "answer_open", "on_answer", "selected", "on_click"]),
    ("AnswerFacts::new", &["caption", "on_copy"]),
    ("LineDiff::new", &["more", "on_open"]),
    ("NumberSetting::new", &["note", "range", "default_value", "on_change", "error"]),
    // Board AC: the settings row system.
    ("SettingRow::new", &["hint", "hint_tone", "info", "control", "below"]),
    ("SettingGroup::new", &["title", "lead", "head", "row", "foot"]),
    ("InfoMark::new", &[]),
    (
        "AgentDetails::new",
        &["trigger", "program", "folder", "purpose", "started", "session", "holds", "renaming", "rename_error", "on_renaming", "on_rename"],
    ),
    // Phase 18/20: a state's one mark.
    ("AgentRun::new", &["strip", "end", "steps", "hairline", "collapsed", "on_toggle"]),
    ("AgentLine::new", &["rail", "deletes", "counts", "failed", "diff", "step", "writes", "hairline", "quiet", "run_time", "state", "also", "reason", "selected", "trailing"]),
    ("StateMark::new",&["tight", "quiet", "with_word"]),
    // Phase 22 (DS22): the table tab's bars, headers and docked panel.
    (
        "IconButton::in_bar",
        &["primary", "primary_on", "dot", "dot_says", "shortcut", "disabled_because", "count", "tooltip", "pressed", "expanded", "on_click", "selected", "dropdown_menu", "dropdown_menu_with_anchor", "tone", "named", "loading", "on_menu_open_change", "track_focus"],
    ),
    (
        "IconButton::in_title_bar",
        &["shortcut", "disabled_because", "tooltip", "pressed", "expanded", "on_click", "selected", "dropdown_menu", "dropdown_menu_with_anchor", "named", "on_menu_open_change"],
    ),
    ("IconButton::menu_part", &["disabled_because", "tooltip"]),
    // Phase 24 (toolbar buttons): the labelled and rail roles, and what any
    // role may mean.
    (
        "IconButton::labelled",
        &[
            "primary", "tone", "pressed", "selected", "expanded", "disabled_because", "tooltip", "shortcut", "on_click", "dropdown_menu", "dropdown_menu_with_anchor",
            "on_menu_open_change", "loading", "named", "tooltip_lines", "keep_focus_in_place", "outline", "badge", "under_way", "count", "track_focus",
        ],
    ),
    ("IconButton::in_rail", &["tone", "pressed", "selected", "disabled_because", "tooltip", "shortcut", "on_click", "named"]),
    ("IconButton::brand_in_rail", &["pressed", "selected", "disabled_because", "tooltip", "shortcut", "on_click", "named"]),
    ("CountBadge::new", &[]),
    ("ColumnHeader::new", &["points_to", "pin", "sort", "filter", "menu", "grouped", "revealed", "menu_open", "plain", "focus"]),
    ("DockedPanel::new", &["context", "action", "hint", "focus", "on_close", "child"]),
    ("WholeValue::new", &["code", "typing", "changed", "agent", "wrong", "note", "offer"]),
    ("docked_split", &["panel"]),
    ("ViewRow::new", &["time", "current", "selected", "on_click"]),
    ("ViewsHeading::new", &["only_current"]),
    ("ViewsFooter::new", &["previous", "next"]),
    ("ValueRow::new", &["state", "selected", "on_activate"]),
    ("ValueFooter::new", &["at"]),
    // Phase 23: the query tab's lines, shared with the table tab and the
    // Scripts panel.
    ("BottomLine::new", &["count", "hint", "short_hint", "paging", "end", "text"]),
    ("ActivityRunRow::new", &["server", "note", "ended", "selected", "on_select", "on_menu", "details", "shown_server", "not_sent_word", "is_loud"]),
    ("ActivityRunRow::not_sent", &["statement", "sentence", "action", "not_run", "selected", "on_select", "on_menu", "details", "not_sent_word", "is_loud"]),
    ("ActivityRunRow::transaction", &["sentence", "action", "time", "selected", "on_select", "on_menu", "details", "not_sent_word", "is_loud"]),
    ("AgentStrip::new", &["chip", "allowed", "step", "more", "run", "stop"]),
    ("AgentStrip::released", &[]),
    ("FolderPicker::new", &["picked", "on_pick", "on_new_folder"]),
    // The kit's Separator, as Jnana draws it: nothing to chain.
    ("divider", &[]),
    // The UI refactor (19 Dec 2026): the dialog's labelled field and the
    // tabs' Running bar.
    ("FormField::new", &["suffix", "hint", "message", "error", "fix", "quiet_action", "child", "was", "menu", "quiet"]),
    ("ErrorNote::new", &["body", "fix", "quiet_action", "clamped", "tone", "announced"]),
    // Board "connection-form".
    // With board "start-view": a connect's steps and a scan's places.
    ("StepLog::chain", &["step", "heading"]),
    ("StepLog::apart", &["step", "heading"]),
    ("LogStep::passed", &["detail", "end", "time"]),
    ("LogStep::nothing", &["detail", "end", "time"]),
    ("LogStep::left_out", &["detail", "end"]),
    ("LogStep::running", &["detail", "end", "time", "help", "said"]),
    ("LogStep::asking", &["detail", "help", "said", "fix"]),
    ("LogStep::waiting", &["detail", "end"]),
    ("LogStep::not_tried", &["detail", "end"]),
    ("LogStep::failed", &["detail", "end", "time", "help", "said", "fix"]),
    ("AddressLine::new", &["part", "changed", "placeholder", "on_copy", "field"]),
    ("ProgressBar::new", &["value"]),
    ("MarkConstruction::new", &[]),
    // Board "bands-notes-segments": the hairline bands, the muted note and
    // the segmented choice.
    ("Band::header", &["filled", "tone", "words", "child"]),
    ("Band::sub_header", &["filled", "tone", "words", "child", "as_bar"]),
    ("Band::footer", &["filled", "tone", "words", "child"]),
    ("Caption::new", &[]),
    ("ListRow::new", &["selected", "quiet_selection", "leading", "meta", "trailing", "depth", "on_click", "tone", "mono", "after_title", "editing", "tooltip", "summary", "heading", "aside", "summary_action"]),
    // Board "connections-rows": the 1 rem column of a mark, and a group's or folder's line.
    ("MarkColumn::new", &[]),
    // Board "panel-marks": a left panel's line marked as its tab is.
    ("ObjectMark::table", &["front"]),
    ("ObjectMark::missing", &[]),
    ("ObjectMark::file", &["front"]),
    ("ObjectMark::folder", &[]),
    ("ObjectMark::failed", &[]),
    ("ObjectMark::engine", &[]),
    ("GroupRow::new", &["count", "meta", "folded", "depth", "selected", "quiet_selection", "editing", "tooltip", "trailing"]),
    ("MetaLine::new", &["item", "items", "truncate"]),
    // Board "menu-rows-scan-strip": the menu item the kit cannot draw, and
    // the scan's progress strip.
    ("MenuRow::new", &["danger", "icon", "checked", "disabled", "hint", "keys", "note", "highlighted", "data_type", "quiet", "on_click", "into_item"]),
    ("ScanStrip::new", &["detail", "count", "progress", "compact", "on_stop"]),
    // Board "chips-facts-headings": the removable condition pill.
    ("Chip::new", &["lead", "detail", "value", "icon", "mono", "tone", "selected", "tooltip", "on_click", "removable", "remove_label", "spoken"]),
    ("HiddenTabsChip::new", &["over_tabs", "on_click"]),
    ("TabDropMark::line", &[]),
    ("TabDropMark::between_rows", &[]),
    ("TabDropMark::target", &[]),
    ("TabDropMark::gap", &[]),
    ("TabDropMark::edge_scroll", &[]),
    ("SegmentedChoice::new", &["option", "icon_option", "marked_option", "fill", "in_row"]),
    // Board "app-update": the card that offers an action, and the command to
    // copy.
    ("ActionCard::popover", &["app_mark", "hero", "line", "shows", "field", "tiles", "ends", "link", "more", "on_more", "quiet", "on_quiet", "other", "on_other", "primary", "on_primary", "ready", "working", "progress"]),
    ("ActionCard::dialog", &["app_mark", "hero", "line", "shows", "field", "tiles", "ends", "link", "more", "on_more", "quiet", "on_quiet", "other", "on_other", "primary", "on_primary", "ready", "working", "progress"]),
    // A dialog's words, for a screen reader.
    ("DialogWords::new", &[]),
    ("Answers::new", &[]),
    ("YesOrNo::new", &["dangerous", "no", "on_yes", "on_no"]),
    // Board "crash-reports".
    ("IconTiles::new", &["caption", "tile", "never"]),
    ("ExactText::new", &[]),
    ("CopyLine::new", &["what"]),
    // Board "ssh-server-asks": a server's questions in its own words.
    ("ServerAsk::new", &["says", "again", "question", "note"]),
    // Board "edge-sides".
    ("SideJumps::new", &["left", "right", "narrow", "on_go"]),
    // Phase 29, board "result-activity": a log block and the output's tabs.
    (
        "LogBlock::new",
        &[
            "by", "in_sight", "who", "styles", "name", "reason", "finished", "took", "outcome", "note", "running", "line", "error_line", "scroll", "rows", "grid", "raw_line", "row_limit",
            "row_cap", "show_all", "show_less", "show_less_from_bar", "show_all_focus", "capped", "unsent", "first", "selected", "on_select", "offer", "action", "opens",
        ],
    ),
    // The parts a log block is drawn from, shared with the Terminal.
    ("BlockFrame::new", &["first", "selected", "on_select", "menu", "beside", "head", "content", "faded", "after"]),
    ("BlockHead::new", &["who", "name", "reason", "editing", "command", "time", "outcome", "second"]),
    ("BlockTime::finished", &["said", "tip"]),
    ("BlockTime::taken", &["said", "tip"]),
    ("BlockOutcome::new", &[]),
    ("BlockOutcome::none", &[]),
    ("WhoMark::new", &[]),
    ("StatusWord::new", &[]),
    ("BlockLine::new", &["indented", "labelled"]),
    ("StatementLines::new", &["labelled", "folded", "opened"]),
    ("ResultBar::new", &["count_id", "left", "quiet"]),
    ("GridBox::new", &[]),
    ("WhenSeen::new", &["keep"]),
    ("NoRows::new", &[]),
    ("ShowAllLine::new", &["focus"]),
    ("ShowAllLine::less", &["focus"]),
    ("CappedLine::new", &[]),
    ("OutputSurface::new", &["lines", "more", "copy", "said_as", "cancelled", "wide", "prose", "on_scroll"]),
    // Board "result-tabs".
    ("ResultStrip::named", &["statements", "running", "failed", "unseen", "item", "hidden", "scroll", "on_page", "trailing", "on_close"]),
    ("ResultItem::new", &["whole", "rows", "more", "agent", "edits", "as_of", "closable"]),
    ("ResultItem::view", &["rows"]),
    // Board "table-query-bar".
    ("QueryBar::new", &["expand", "views", "filter", "limit", "run", "last_run", "elsewhere"]),
    ("SetLine::new", &["chip"]),
    // Board "saved-rows".
    ("SavedMark::bar", &[]),
    ("SavedMark::cell", &["numeric"]),
    ("SavedMark::added", &[]),
    ("SavedMark::deleted", &[]),
    // Board "edit-flow".
    ("ChangeCounts::new", &["brief"]),
    ("EdgeJumps::new", &["above", "below", "track", "track_of", "on_go"]),
    ("SideJumps::new", &["left", "right", "narrow", "on_go"]),
    ("EdgeTrack::new", &[]),
    ("WriteCard::new", &["commits", "rolls_back", "changes", "reason", "blocked", "on_answer"]),
    // Board "shared-transaction".
    ("TxnParts::new", &["yours", "agents", "unknown", "losing"]),
    ("TxnChange::new", &[]),
    // PHASE32: the edit strip and the line under it.
    ("EditStrip::new", &["selected", "changes", "note", "hidden_changes", "not_run", "may_have_committed", "reconnects", "committing", "narrow", "guard", "views", "on_guard", "on_commit", "on_rollback", "on_done", "on_delete", "on_clear", "on_again", "on_forget", "on_hidden"]),
    ("OpenLine::new", &["keeps"]),
    ("DiffTable::new", &["row", "on_undo", "on_cell"]),
    ("DiffRow::new", &["by", "also", "failed", "undo_label"]),
    // Board "cell-editing".
    ("OpenCell::new", &["numeric", "changed", "agent", "wrong", "offer", "tall", "leftward", "upward"]),
    // Board "foreign-keys".
    ("Trail::new", &["stop"]),
    ("TrailStop::new", &["rows"]),
    // Board "schema-map".
    ("SchemaMap::new", &["starts_at", "choosing", "finding", "kept_in", "on_open", "on_more"]),
    ("MapTable::new", &["columns", "points_to", "pointed_to_by", "points_to_itself", "columns_read", "relations_read"]),
    ("MapColumn::new", &["primary", "foreign"]),
    ("MapRelation::new", &["id", "columns", "key"]),
    // Board "edit-schema".
    ("DraftSheet::new", &["numbered", "roomy", "gives_way", "nothing", "keeps", "selected","open", "beneath", "add", "menu", "on_cell", "on_undo", "on_drop_line", "on_add", "on_move"]),
    ("DraftSplit::new", &[]),
    ("SheetTabs::new", &["tab", "in_panel", "add", "filter"]),
    ("SheetTab::new", &["hue", "changed", "refused", "count", "short"]),
    ("SheetTab::place", &["count", "short", "changed", "refused"]),
    ("EditorTools::new", &["reached", "tool", "note"]),
    ("TypeMark::new", &[]),
    ("DraftCell::name", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::data_type", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::keys", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftTitle::new", &["selected", "open", "on_cell"]),
    ("DraftStatus::new", &["refusal", "review", "on_discard", "on_stop"]),
    ("DraftRow::new", &["added", "changed", "dropped", "refused"]),
    ("DraftCell::text", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::code", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::quiet", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::tick", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::key", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::target", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("DraftCell::empty", &["was", "refused", "wrong", "will_be_refused", "if_empty"]),
    ("ChangePlan::new", &["within", "folded", "nothing", "on_go"]),
    ("PlanStep::new", &["does", "warns", "state", "said", "waits", "unknown", "refused", "fix", "lit"]),
    ("PickList::new", &["heading", "item", "data_type", "unfit", "lit", "note", "on_pick"]),
    // Phase 38: Table details' columns, its head and the list that opens.
    ("ColumnRow::new", &["key", "leads_to", "action", "pinned", "selected", "on_click"]),
    ("ColumnsHeading::new", &["meta", "foldable"]),
    ("LeadsTo::new", &[]),
    ("ObjectHead::new", &["within", "choosing", "shortcut", "command"]),
    ("FindList::new", &["empty", "said", "scroll"]),
    ("ApplyBar::new", &["says", "ready", "nothing_yet", "loses_data", "running", "foot", "guard", "on_guard", "on_apply", "on_discard", "on_copy", "on_stop"]),
];

/// Chaining these is always fine on any component: they turn it into an
/// element (`into_*`), apply a builder only under a condition (`when`,
/// `when_some`: the closure may call only the component's own builders), or
/// attach a keyboard action (`action`). None of them is a style. The closure
/// of `when`/`when_some` is not scanned (20 Dec, the user's go-ahead).
const CONVERSIONS: &[&str] = &["into_any_element", "into_element", "into_any", "when", "when_some", "action"];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target" || n == "vendor") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The index just past the bracket group that opens at `open` (`(`, `[`
/// or `{`), skipping string and char literals.
fn close_of(src: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < src.len() {
        match src[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            b'"' => {
                i += 1;
                while i < src.len() && src[i] != b'"' {
                    if src[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'\'' if i + 2 < src.len() && (src[i + 2] == b'\'' || src[i + 1] == b'\\') => {
                // A char literal ('x' or '\n'); a lifetime has no closing quote.
                i += 1;
                while i < src.len() && src[i] != b'\'' {
                    if src[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn skip_space(src: &[u8], mut i: usize) -> usize {
    loop {
        while i < src.len() && src[i].is_ascii_whitespace() {
            i += 1;
        }
        // A line comment between links of the chain.
        if src[i..].starts_with(b"//") {
            while i < src.len() && src[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        return i;
    }
}

/// The methods chained onto the call whose arguments open at `open`.
fn chain(src: &[u8], open: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let Some(mut i) = close_of(src, open) else { return out };
    loop {
        i = skip_space(src, i);
        // `?` or `.await` end what we can follow.
        if i >= src.len() || src[i] != b'.' {
            return out;
        }
        let start = i + 1;
        let mut end = start;
        while end < src.len() && (src[end].is_ascii_alphanumeric() || src[end] == b'_') {
            end += 1;
        }
        let name = String::from_utf8_lossy(&src[start..end]).into_owned();
        // Turbofish or plain call.
        let mut j = end;
        if src[j..].starts_with(b"::<") {
            j = close_of(src, j + 2).unwrap_or(j);
        }
        if j >= src.len() || src[j] != b'(' {
            return out; // a field, not a call
        }
        out.push((start, name));
        match close_of(src, j) {
            Some(next) => i = next,
            None => return out,
        }
    }
}

fn line_of(src: &[u8], at: usize) -> usize {
    src[..at].iter().filter(|b| **b == b'\n').count() + 1
}

/// Whether the match at `at` is a whole path, not the end of a longer name
/// (`MyStamp::new`) or a definition (`fn divider`).
fn starts_a_call(src: &[u8], at: usize, name: &str) -> bool {
    let before = at.checked_sub(1).map(|i| src[i]);
    if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return false;
    }
    let head = &src[at.saturating_sub(3)..at];
    !(name == "divider" && head.ends_with(b"fn "))
}

#[test]
fn no_call_site_restyles_a_design_system_component() {
    let mut files = Vec::new();
    rust_files(&workspace().join("crates"), &mut files);
    assert!(files.len() > 50, "found the workspace's sources ({} files)", files.len());
    let mut found = Vec::new();
    for file in &files {
        // This file's own samples are strings, not call sites; the
        // components' own files read their internals in their tests.
        if file.ends_with("tests/no_style_overrides.rs") || file.to_string_lossy().contains("crates/ui/src/system/") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let src = text.as_bytes();
        for (name, allowed) in COMPONENTS {
            let call = format!("{name}(");
            let mut from = 0;
            while let Some(pos) = text[from..].find(&call) {
                let at = from + pos;
                from = at + call.len();
                if !starts_a_call(src, at, name) {
                    continue;
                }
                let open = at + call.len() - 1;
                for (where_, method) in chain(src, open) {
                    if !allowed.contains(&method.as_str()) && !CONVERSIONS.contains(&method.as_str()) {
                        found.push(format!("{}:{}: .{method}() chained on {name}", file.display(), line_of(src, where_)));
                    }
                }
            }
        }
    }
    assert!(found.is_empty(), "style chained on a design-system component (the component owns its look):\n{}", found.join("\n"));
}

#[test]
fn no_component_exposes_a_style_api() {
    let mut files = Vec::new();
    rust_files(&workspace().join("crates/ui/src/system"), &mut files);
    assert!(!files.is_empty());
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for forbidden in ["impl Styled for", "impl gpui_kit::Styled for", "impl ParentElement for", "refine_style("] {
            assert!(!text.contains(forbidden), "{}: `{forbidden}` would let a call site restyle the component", file.display());
        }
    }
}

/// The checker itself: it sees a chained style, follows a chain over
/// lines and comments, and leaves the component's own builders alone.
#[test]
fn the_check_finds_chained_styles() {
    let src = b"Stamp::new(\"a (b)\")\n    // why\n    .text_xs()\n    .into_any_element()";
    let names: Vec<String> = chain(src, 10).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["text_xs", "into_any_element"]);
    let src = b"PointerRow::new(id, t).tone(Tone::Warning).on_click(move |_, w, cx| f(w, cx))?";
    let names: Vec<String> = chain(src, 15).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["tone", "on_click"]);
    assert!(!starts_a_call(b"MyStamp::new(", 2, "Stamp::new"));
    assert!(!starts_a_call(b"pub fn divider(", 7, "divider"));
}
