//! Generic tools over what the window draws: its accessibility tree
//! (ui_read, menu_read), clicks by element id, label or point (click,
//! menu_pick), typing into the focused element (type_text) and a picture
//! of the window (screenshot).
//!
//! GPUI builds the accessibility tree only while an accessibility client is
//! attached; the first tool that needs it attaches the driver as one
//! ([`super::macos::activate_accessibility`]) and waits for a frame. Each
//! node carries its element id in debug builds (`element_id`, the leaf of
//! its GPUI id) and the view that drew it.

use std::time::{Duration, Instant};

use gpui_kit::{
    AsyncApp, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window,
    point, px,
};
use serde_json::{Value, json};

use super::Target;
#[cfg(target_os = "macos")]
use super::macos;
use super::tools::{Res, in_window, keystroke, sleep, str_arg};

/// How long the first read waits for GPUI to build the tree.
const TREE_WAIT: Duration = Duration::from_millis(1500);

/// One node of the accessibility tree, in tree order.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct UiNode {
    pub depth: usize,
    /// Position of the parent in the flattened list.
    pub parent: Option<usize>,
    pub element_id: Option<String>,
    pub view: Option<String>,
    /// The file and line that built the element (debug builds only), to
    /// trace an element id back to the helper that made it.
    pub source: Option<String>,
    pub role: String,
    pub label: Option<String>,
    pub value: Option<String>,
    pub description: Option<String>,
    pub placeholder: Option<String>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub toggled: Option<String>,
    pub actions: Vec<String>,
    pub focused: bool,
}

impl UiNode {
    pub fn json(&self, ix: usize) -> Value {
        let mut v = json!({ "ix": ix, "depth": self.depth, "role": self.role });
        let map = v.as_object_mut().expect("an object");
        let mut put = |k: &str, value: Value| {
            if !value.is_null() {
                map.insert(k.into(), value);
            }
        };
        put("id", json!(self.element_id));
        put("view", json!(self.view));
        put("source", json!(self.source));
        put("label", json!(self.label));
        put("value", json!(self.value));
        put("description", json!(self.description));
        put("placeholder", json!(self.placeholder));
        put("selected", json!(self.selected));
        put("expanded", json!(self.expanded));
        put("toggled", json!(self.toggled));
        if !self.actions.is_empty() {
            put("actions", json!(self.actions));
        }
        if self.focused {
            put("focused", json!(true));
        }
        v
    }

    /// The text that names it: its label, else its value.
    pub fn name(&self) -> Option<&str> {
        self.label.as_deref().or(self.value.as_deref())
    }
}

/// Flattens GPUI's tree dump (`Window::debug_a11y_tree_json`) in tree order.
pub(super) fn flatten(dump: &Value) -> Vec<UiNode> {
    let mut out = Vec::new();
    let Some(nodes) = dump.get("nodes").and_then(Value::as_object) else { return out };
    let Some(root) = dump.get("root").and_then(Value::as_str) else { return out };
    let focus = dump.get("gpui_focus").and_then(Value::as_str);
    let s = |n: &Value, k: &str| n.get(k).and_then(Value::as_str).map(str::to_string);
    let mut stack: Vec<(String, usize, Option<usize>)> = vec![(root.to_string(), 0, None)];
    while let Some((key, depth, parent)) = stack.pop() {
        if out.len() > 50_000 {
            break;
        }
        let Some(node) = nodes.get(&key) else { continue };
        let aria = node.get("aria").cloned().unwrap_or(json!({}));
        let ix = out.len();
        out.push(UiNode {
            depth,
            parent,
            element_id: s(node, "element_id"),
            view: s(node, "view"),
            source: s(node, "source_location"),
            role: s(&aria, "role").unwrap_or_default(),
            label: s(&aria, "label"),
            value: s(&aria, "value"),
            description: s(&aria, "description"),
            placeholder: s(&aria, "placeholder"),
            selected: aria.get("selected").and_then(Value::as_bool),
            expanded: aria.get("expanded").and_then(Value::as_bool),
            toggled: s(&aria, "toggled"),
            actions: aria
                .get("on_action")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
            focused: focus == Some(key.as_str()),
        });
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children.iter().rev().filter_map(Value::as_str) {
                stack.push((child.to_string(), depth + 1, Some(ix)));
            }
        }
    }
    out
}

/// Whether node `ix` is `ancestor` or under it.
pub(super) fn is_within(nodes: &[UiNode], mut ix: usize, ancestor: usize) -> bool {
    loop {
        if ix == ancestor {
            return true;
        }
        match nodes[ix].parent {
            Some(p) => ix = p,
            None => return false,
        }
    }
}

/// The window's accessibility tree now, attaching the driver as an
/// accessibility client first if needed.
pub(super) async fn tree(t: &Target, cx: &mut AsyncApp) -> Result<Vec<UiNode>, String> {
    let active = in_window(t, cx, |window, _| window.is_a11y_active())?;
    if !active {
        #[cfg(target_os = "macos")]
        {
            if !macos::activate_accessibility() {
                return Err("couldn't reach the window to turn its accessibility tree on".into());
            }
        }
        #[cfg(not(target_os = "macos"))]
        return Err("the accessibility tree is off: start an accessibility client (Orca) first".into());
    }
    let started = Instant::now();
    loop {
        let dump = in_window(t, cx, |window, _| {
            if !window.is_a11y_active() {
                window.refresh();
            }
            window.debug_a11y_tree_json()
        })?;
        let nodes = dump.as_deref().and_then(|d| serde_json::from_str::<Value>(d).ok()).map(|v| flatten(&v)).unwrap_or_default();
        // The first frame after attaching holds the window alone.
        if nodes.len() > 1 {
            return Ok(nodes);
        }
        if started.elapsed() > TREE_WAIT {
            return Err("the window's accessibility tree is empty (it is built on the next frame; try again)".into());
        }
        in_window(t, cx, |window, _| window.refresh())?;
        sleep(cx, Duration::from_millis(50)).await;
    }
}

/// Nodes matching the filters: `role` (exact), `id` (exact element id),
/// `label` (part of the label or value, any case), `view` (part of the
/// view's type name), `within` (under the first node with that id).
pub(super) fn select<'a>(nodes: &'a [UiNode], args: &Value) -> Result<Vec<(usize, &'a UiNode)>, String> {
    let within = match str_arg(args, "within") {
        Some(id) => Some(nodes.iter().position(|n| n.element_id.as_deref() == Some(id)).ok_or(format!("no element {id}"))?),
        None => None,
    };
    let role = str_arg(args, "role");
    let id = str_arg(args, "id");
    let label = str_arg(args, "label").map(str::to_lowercase);
    let view = str_arg(args, "view").map(str::to_lowercase);
    Ok(nodes
        .iter()
        .enumerate()
        .filter(|(ix, n)| {
            within.is_none_or(|w| is_within(nodes, *ix, w))
                && role.is_none_or(|r| n.role.eq_ignore_ascii_case(r))
                && id.is_none_or(|i| n.element_id.as_deref() == Some(i))
                && label.as_ref().is_none_or(|l| n.name().is_some_and(|name| name.to_lowercase().contains(l.as_str())))
                && view.as_ref().is_none_or(|v| n.view.as_ref().is_some_and(|nv| nv.to_lowercase().contains(v.as_str())))
        })
        .collect())
}

pub(super) async fn ui_read(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let nodes = tree(t, cx).await?;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(400) as usize;
    let all = select(&nodes, args)?;
    let shown: Vec<Value> = all.iter().take(limit).map(|(ix, n)| n.json(*ix)).collect();
    Ok(json!({ "count": all.len(), "total": nodes.len(), "nodes": shown }))
}

/// The open menus, topmost last: each with its items (label, selected,
/// checked, disabled when the item takes no click).
fn menus(nodes: &[UiNode]) -> Vec<(usize, Vec<usize>)> {
    let menus: Vec<usize> = nodes.iter().enumerate().filter(|(_, n)| n.role == "Menu").map(|(ix, _)| ix).collect();
    menus
        .iter()
        .map(|&m| {
            // Items of this menu, not of a submenu inside it.
            let items = (m + 1..nodes.len())
                .take_while(|ix| is_within(nodes, *ix, m))
                .filter(|ix| nodes[*ix].role.starts_with("MenuItem"))
                .filter(|ix| !menus.iter().any(|&other| other != m && other > m && is_within(nodes, *ix, other)))
                .collect();
            (m, items)
        })
        .collect()
}

pub(super) async fn menu_read(t: &Target, cx: &mut AsyncApp) -> Res {
    let nodes = tree(t, cx).await?;
    let menus: Vec<Value> = menus(&nodes)
        .into_iter()
        .map(|(m, items)| {
            json!({
                "ix": m,
                "id": nodes[m].element_id,
                "label": nodes[m].label,
                "view": nodes[m].view,
                "items": items.iter().enumerate().map(|(i, &ix)| {
                    let n = &nodes[ix];
                    json!({
                        "index": i,
                        "label": n.name(),
                        "id": n.element_id,
                        "selected": n.selected,
                        "checked": n.toggled.as_deref().map(|t| t == "True"),
                        "disabled": !n.actions.iter().any(|a| a == "Click"),
                    })
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({ "open": !menus.is_empty(), "menus": menus }))
}

pub(super) async fn menu_pick(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let nodes = tree(t, cx).await?;
    let menus = menus(&nodes);
    let Some((_, items)) = (match args.get("menu").and_then(Value::as_u64) {
        Some(m) => menus.get(m as usize),
        None => menus.last(),
    }) else {
        return Err("no menu is open".into());
    };
    let target = match (args.get("index").and_then(Value::as_u64), str_arg(args, "label")) {
        (Some(i), _) => *items.get(i as usize).ok_or(format!("the menu has {} items", items.len()))?,
        (None, Some(label)) => *items
            .iter()
            .find(|ix| nodes[**ix].name().is_some_and(|n| n.eq_ignore_ascii_case(label)))
            .or_else(|| items.iter().find(|ix| nodes[**ix].name().is_some_and(|n| n.to_lowercase().contains(&label.to_lowercase()))))
            .ok_or(format!("no item \"{label}\" in the menu"))?,
        (None, None) => return Err("pass \"index\" or \"label\"".into()),
    };
    let pressed = press_node(&nodes, target)?;
    sleep(cx, Duration::from_millis(100)).await;
    Ok(json!({ "pressed": pressed }))
}

/// Presses node `ix` through AppKit: the element with the same role and
/// label (and the same place among those), else the same place among the
/// elements of its role.
fn press_node(nodes: &[UiNode], ix: usize) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let node = &nodes[ix];
        // A Button with a toggled state is a checkbox to AppKit, on both
        // sides of the count: counting it as a button here (it isn't one
        // there) moved the press onto a later button.
        let ax = |n: &UiNode| if n.toggled.is_some() && n.role == "Button" { Some("AXCheckBox") } else { macos::ax_role(&n.role) };
        let role = ax(node);
        let same = |n: &UiNode| ax(n) == role;
        fn titled(n: &UiNode) -> Option<&str> {
            n.label.as_deref().filter(|l| !l.is_empty())
        }
        // An untitled element is counted among the untitled ones only, as
        // `macos::press` counts them: AppKit's titled elements no longer
        // shift the count.
        let (title, nth) = match titled(node) {
            Some(label) => (Some(label), nodes[..ix].iter().filter(|n| same(n) && titled(n) == Some(label)).count()),
            None => (None, nodes[..ix].iter().filter(|n| same(n) && titled(n).is_none()).count()),
        };
        if role.is_none() && title.is_none() {
            return Err(format!("{} has no label and no role a press reaches; click its point instead", node.role));
        }
        let pressed = macos::press(role, title, nth)?;
        Ok(json!({ "role": node.role, "id": node.element_id, "label": node.label, "appkit": { "role": pressed.role, "title": pressed.title } }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (nodes, ix);
        Err("clicks by element need macOS; pass x and y".into())
    }
}

fn mouse_button(args: &Value) -> Result<MouseButton, String> {
    match str_arg(args, "button").unwrap_or("left") {
        "left" => Ok(MouseButton::Left),
        "right" => Ok(MouseButton::Right),
        "middle" => Ok(MouseButton::Middle),
        other => Err(format!("button {other}: use left, right or middle")),
    }
}

fn modifiers(args: &Value) -> Modifiers {
    let has = |m: &str| str_arg(args, "modifiers").is_some_and(|s| s.split(['-', '+', ' ', ',']).any(|p| p.eq_ignore_ascii_case(m)));
    Modifiers {
        control: has("ctrl") || has("control"),
        alt: has("alt") || has("option"),
        shift: has("shift"),
        platform: has("cmd") || has("platform") || (has("secondary") && cfg!(target_os = "macos")),
        function: false,
    }
}

/// A click at a point of the window (logical pixels from its top left): a
/// move there, then down and up, `count` times.
fn click_at(x: f32, y: f32, button: MouseButton, modifiers: Modifiers, count: usize, window: &mut Window, cx: &mut gpui_kit::App) {
    let position = point(px(x), px(y));
    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
    for n in 1..=count.max(1) {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count: n, first_mouse: false }),
            cx,
        );
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: n }), cx);
    }
}

pub(super) async fn click(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let x = args.get("x").and_then(Value::as_f64);
    let y = args.get("y").and_then(Value::as_f64);
    let count = args.get("count").and_then(Value::as_u64).unwrap_or(1) as usize;
    if let (Some(x), Some(y)) = (x, y) {
        let button = mouse_button(args)?;
        let modifiers = modifiers(args);
        in_window(t, cx, |window, cx| click_at(x as f32, y as f32, button, modifiers, count, window, cx))?;
        sleep(cx, Duration::from_millis(50)).await;
        return Ok(json!({ "clicked": { "x": x, "y": y } }));
    }
    if str_arg(args, "id").is_none() && str_arg(args, "label").is_none() {
        return Err("pass \"id\" (an element id from ui_read), \"label\", or \"x\" and \"y\"".into());
    }
    let nodes = tree(t, cx).await?;
    let found = select(&nodes, args)?;
    let nth = args.get("nth").and_then(Value::as_u64).unwrap_or(0) as usize;
    let &(ix, _) = found.get(nth).ok_or_else(|| format!("{} elements match; none at nth {nth}", found.len()))?;
    let pressed = press_node(&nodes, ix)?;
    sleep(cx, Duration::from_millis(50)).await;
    Ok(json!({ "pressed": pressed, "matched": found.len() }))
}

/// One keystroke that types `c`.
fn char_keystroke(c: char) -> Keystroke {
    let key = match c {
        ' ' => "space".to_string(),
        '\n' => "enter".to_string(),
        '\t' => "tab".to_string(),
        c => c.to_lowercase().to_string(),
    };
    let modifiers = Modifiers { shift: c.is_uppercase(), ..Modifiers::default() };
    let key_char = (!matches!(c, '\n' | '\t')).then(|| c.to_string());
    Keystroke { modifiers, key, key_char }
}

pub(super) fn type_text(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let text = args.get("text").and_then(Value::as_str).ok_or("\"text\" is required")?.to_string();
    // Each key an event of its own, as a keyboard sends them: what a key sets
    // off is done before the next arrives.
    let mut typed = 0;
    for c in text.chars() {
        typed += usize::from(in_window(t, cx, |window, cx| keystroke(window, char_keystroke(c), cx))?);
    }
    Ok(json!({ "typed": typed, "chars": text.chars().count() }))
}

/// The window as a PNG at its backing scale (2x on a Retina screen), by
/// `screencapture -l <window number>` (GPUI can render a frame to an image
/// only in test builds). Needs Screen Recording permission for whoever
/// started Jnana; without it the picture holds the desktop only.
pub(super) async fn screenshot(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    #[cfg(target_os = "macos")]
    {
        let path = match str_arg(args, "path") {
            Some(p) => std::path::PathBuf::from(p),
            None => std::env::temp_dir().join(format!("jnana-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f"))),
        };
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("png")) {
            return Err("the path must end in .png".into());
        }
        let (number, scale, size) = in_window(t, cx, |window, _| {
            let size = window.viewport_size();
            (macos::window_number(), window.scale_factor(), (f32::from(size.width), f32::from(size.height)))
        })?;
        let number = number.ok_or("no window number")?;
        let out = cx
            .background_executor()
            .spawn({
                let path = path.clone();
                async move {
                    std::process::Command::new("/usr/sbin/screencapture")
                        .args(["-x", "-o", "-t", "png", &format!("-l{number}")])
                        .arg(&path)
                        .output()
                }
            })
            .await
            .map_err(|e| format!("screencapture: {e}"))?;
        if !out.status.success() || !path.exists() {
            return Err(format!("screencapture failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(json!({
            "path": path.display().to_string(),
            "scale": scale,
            "width": size.0,
            "height": size.1,
            "how": "screencapture -l (the window as macOS composites it)",
        }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (args, t, cx);
        Err("screenshot needs macOS; on Linux use script/ui-shot.sh".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump() -> Value {
        json!({
            "root": "a",
            "gpui_focus": "d",
            "nodes": {
                "a": { "children": ["b", "e"], "aria": { "role": "Window" } },
                "b": { "element_id": "menu", "view": "QueryTab", "children": ["c", "d"], "aria": { "role": "Menu", "label": "Cell" } },
                "c": { "element_id": "copy", "aria": { "role": "MenuItem", "label": "Copy value", "on_action": ["Click"] } },
                "d": { "element_id": "pin", "aria": { "role": "MenuItem", "label": "Pin column", "toggled": "True" } },
                "e": { "element_id": "run", "aria": { "role": "Button", "label": "Run", "on_action": ["Click", "Focus"] } },
            },
        })
    }

    #[test]
    fn the_tree_reads_in_order_with_its_ids() {
        let nodes = flatten(&dump());
        let roles: Vec<&str> = nodes.iter().map(|n| n.role.as_str()).collect();
        assert_eq!(roles, ["Window", "Menu", "MenuItem", "MenuItem", "Button"]);
        assert_eq!((nodes[2].element_id.as_deref(), nodes[2].depth, nodes[2].parent), (Some("copy"), 2, Some(1)));
        assert!(nodes[3].focused);
        assert_eq!(nodes[1].view.as_deref(), Some("QueryTab"));
        assert!(is_within(&nodes, 3, 1) && !is_within(&nodes, 4, 1));
    }

    #[test]
    fn filters_select_nodes() {
        let nodes = flatten(&dump());
        let ids = |args: Value| select(&nodes, &args).unwrap().iter().map(|(ix, _)| *ix).collect::<Vec<_>>();
        assert_eq!(ids(json!({ "role": "menuitem" })), [2, 3]);
        assert_eq!(ids(json!({ "label": "PIN" })), [3]);
        assert_eq!(ids(json!({ "within": "menu" })), [1, 2, 3]);
        assert_eq!(ids(json!({ "id": "run" })), [4]);
        assert_eq!(ids(json!({ "view": "querytab" })), [1]);
        assert!(select(&nodes, &json!({ "within": "nope" })).is_err());
    }

    #[test]
    fn menus_list_their_items() {
        let nodes = flatten(&dump());
        assert_eq!(menus(&nodes), vec![(1, vec![2, 3])]);
    }

    #[test]
    fn typed_characters_are_keystrokes() {
        let k = char_keystroke('A');
        assert_eq!((k.key.as_str(), k.modifiers.shift, k.key_char.as_deref()), ("a", true, Some("A")));
        assert_eq!(char_keystroke(' ').key, "space");
        assert_eq!(char_keystroke('\n').key_char, None);
    }

    #[test]
    fn click_modifiers_parse() {
        let m = modifiers(&json!({ "modifiers": "cmd-shift" }));
        assert!(m.platform && m.shift && !m.control);
    }
}
