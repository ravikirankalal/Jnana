//! The few AppKit calls the driver needs, through the Objective-C runtime
//! (no extra crates): the window's number (for `screencapture -l`), turning
//! the window's accessibility tree on (GPUI builds it only while an
//! accessibility client is attached; asking the window's view for its
//! children is what attaches one), and pressing an element of that tree.
//!
//! Every call runs on the main thread (the tools run there).

use std::ffi::{CStr, CString, c_char, c_void};

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
}

fn sel(name: &str) -> Sel {
    let name = CString::new(name).unwrap_or_default();
    // SAFETY: a NUL-terminated selector name.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// `[obj sel]` returning an object (or nil).
unsafe fn send_id(obj: Id, name: &str) -> Id {
    if obj.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: objc_msgSend called with the exact prototype of the method.
    let f: unsafe extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, sel(name)) }
}

/// `[obj sel]` returning an NSInteger / NSUInteger.
unsafe fn send_isize(obj: Id, name: &str) -> isize {
    if obj.is_null() {
        return 0;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> isize = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, sel(name)) }
}

/// `[obj sel]` returning a BOOL.
unsafe fn send_bool(obj: Id, name: &str) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> u8 = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, sel(name)) != 0 }
}

/// `[array objectAtIndex:ix]`.
unsafe fn object_at(array: Id, ix: isize) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, isize) -> Id = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(array, sel("objectAtIndex:"), ix) }
}

/// `[obj respondsToSelector:sel]`.
unsafe fn responds(obj: Id, name: &str) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel, Sel) -> u8 = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, sel("respondsToSelector:"), sel(name)) != 0 }
}

/// An NSString's text (`None` for nil or another class).
unsafe fn string(obj: Id) -> Option<String> {
    if obj.is_null() || !unsafe { responds(obj, "UTF8String") } {
        return None;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> *const c_char = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    let ptr = unsafe { f(obj, sel("UTF8String")) };
    (!ptr.is_null()).then(|| unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
}

/// The app's window the driver works on: the main window, else the key
/// window, else the first visible one.
fn window() -> Option<Id> {
    // SAFETY: AppKit is loaded (GPUI runs on it); these are plain getters.
    unsafe {
        let app = send_id(objc_getClass(c"NSApplication".as_ptr()), "sharedApplication");
        for getter in ["mainWindow", "keyWindow"] {
            let w = send_id(app, getter);
            if !w.is_null() {
                return Some(w);
            }
        }
        let windows = send_id(app, "windows");
        let n = send_isize(windows, "count");
        (0..n).map(|ix| object_at(windows, ix)).find(|w| send_bool(*w, "isVisible"))
    }
}

/// The window's number, as `screencapture -l` takes it.
pub fn window_number() -> Option<isize> {
    let w = window()?;
    // SAFETY: a live NSWindow.
    let n = unsafe { send_isize(w, "windowNumber") };
    (n > 0).then_some(n)
}

/// Attaches the driver as an accessibility client, so GPUI builds the
/// window's accessibility tree from the next frame on. Cheap once done.
pub fn activate_accessibility() -> bool {
    let Some(w) = window() else { return false };
    // SAFETY: a live NSWindow; accessibilityChildren is the call AccessKit's
    // adapter answers by asking GPUI for the tree.
    unsafe {
        let view = send_id(w, "contentView");
        if view.is_null() {
            return false;
        }
        let _ = send_id(view, "accessibilityChildren");
    }
    true
}

/// One element of the accessibility tree as AppKit sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct AxElement {
    /// "AXButton", "AXMenuItem", ...
    pub role: String,
    pub title: Option<String>,
}

/// Presses the `nth` (0-based) element whose AppKit role is `role` (any
/// role when `None`) and whose title is `title`, in tree order. `None`
/// means untitled, not any title: the caller counted `nth` among the
/// untitled elements of its own tree, and counting the titled ones here
/// too aimed the press at another element (QA: an untitled row menu
/// button pressed the Connections pool button). Returns what it pressed,
/// or what it saw when nothing matched or the element doesn't take a press.
pub fn press(role: Option<&str>, title: Option<&str>, nth: usize) -> Result<AxElement, String> {
    let w = window().ok_or("no window")?;
    let mut seen = 0usize;
    let mut found: Option<(Id, AxElement)> = None;
    // SAFETY: walks AccessKit's platform nodes with their getters only.
    unsafe {
        let view = send_id(w, "contentView");
        let mut stack: Vec<Id> = children(view).into_iter().rev().collect();
        let mut visited = 0usize;
        while let Some(node) = stack.pop() {
            visited += 1;
            if visited > 20_000 {
                break;
            }
            let element = AxElement { role: string(send_id(node, "accessibilityRole")).unwrap_or_default(), title: string(send_id(node, "accessibilityTitle")) };
            let role_ok = role.is_none_or(|r| r == element.role);
            let title_ok = match title {
                Some(t) => element.title.as_deref() == Some(t),
                None => element.title.as_deref().is_none_or(str::is_empty),
            };
            if role_ok && title_ok {
                if seen == nth {
                    found = Some((node, element));
                    break;
                }
                seen += 1;
            }
            stack.extend(children(node).into_iter().rev());
        }
        let Some((node, element)) = found else {
            return Err(format!(
                "no element {}{} (#{nth}); {seen} matched",
                role.unwrap_or("of any role"),
                title.map(|t| format!(" titled \"{t}\"")).unwrap_or_else(|| " without a title".into())
            ));
        };
        if !send_bool(node, "accessibilityPerformPress") {
            return Err(format!("{} \"{}\" doesn't take a press", element.role, element.title.clone().unwrap_or_default()));
        }
        Ok(element)
    }
}

/// `[node accessibilityChildren]` as a vector.
unsafe fn children(node: Id) -> Vec<Id> {
    if !unsafe { responds(node, "accessibilityChildren") } {
        return Vec::new();
    }
    let array = unsafe { send_id(node, "accessibilityChildren") };
    if array.is_null() {
        return Vec::new();
    }
    let n = unsafe { send_isize(array, "count") };
    (0..n).map(|ix| unsafe { object_at(array, ix) }).collect()
}

/// The AppKit role AccessKit gives an AccessKit role (the ones a click by
/// element id meets; others are left to match by title alone).
pub fn ax_role(accesskit_role: &str) -> Option<&'static str> {
    Some(match accesskit_role {
        "Button" | "DefaultButton" => "AXButton",
        "MenuItem" | "MenuItemCheckBox" | "MenuItemRadio" => "AXMenuItem",
        "Tab" => "AXRadioButton",
        "CheckBox" | "Switch" => "AXCheckBox",
        "RadioButton" => "AXRadioButton",
        "Link" => "AXLink",
        "TreeItem" | "Row" => "AXRow",
        "ListItem" => "AXGroup",
        "TextInput" | "SearchInput" => "AXTextField",
        "MultilineTextInput" => "AXTextArea",
        "ComboBox" => "AXPopUpButton",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_map_to_appkit() {
        assert_eq!(ax_role("Button"), Some("AXButton"));
        assert_eq!(ax_role("MenuItem"), Some("AXMenuItem"));
        assert_eq!(ax_role("GenericContainer"), None);
    }
}
