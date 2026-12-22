//! Native application menu (macOS menu bar).
//!
//! The front end owns the menu: it builds a spec from the command registry
//! (`src/shell/menu.js`, labels already translated) and sends it with
//! `menu_set` at startup and whenever the language or the library list
//! changes; cheap per-item updates (enabled / checked / label, e.g. the
//! "Undo <what>" text) go through `menu_state`. Clicking a custom item emits
//! the `menu` event with the item id; the front end runs the command.
//! (Event names may not contain '.', so it is one `menu` event with the id as
//! payload rather than `menu://<id>`.)
//!
//! Cut / Copy / Paste / Select All, Hide, Services, Minimize, Zoom, Full
//! screen, Close Window and Quit are predefined (native) items so text editing
//! and window handling behave like any Mac app. Undo / Redo are custom items:
//! the front end decides between the text field's own undo and library undo.
//!
//! macOS only: on Windows and Linux Tauri would attach the menu to the window
//! as an in-window menu bar above the app's own toolbar, so `menu_set` is a
//! no-op there (returns `false`) and the web keydown handlers keep every
//! shortcut. Tauri's default menu exists only on macOS, so nothing else to undo.

use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::menu::{AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Wry};

/// Custom items of the installed menu, by id (for `menu_state` and click routing).
#[derive(Default)]
pub struct MenuState(Mutex<HashMap<String, MenuItemKind<Wry>>>);

/// One node of the menu spec sent by the front end. Exactly one of:
/// `{sep: true}` · `{native, label?}` · `{label, items, role?}` (submenu) · `{id, label, accel?, enabled?, checked?}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Node {
    pub id: Option<String>,
    pub label: Option<String>,
    pub accel: Option<String>,
    pub enabled: Option<bool>,
    /// Present (true/false) → a check item.
    pub checked: Option<bool>,
    /// Predefined item: see [`Native`].
    pub native: Option<String>,
    /// Submenu role on macOS: `window` (window list) or `help` (search field).
    pub role: Option<String>,
    pub sep: bool,
    pub items: Option<Vec<Node>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Native { About, Services, Hide, HideOthers, ShowAll, Quit, Cut, Copy, Paste, SelectAll, Minimize, Zoom, Fullscreen, CloseWindow, BringAllToFront }

impl Native {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "about" => Self::About,
            "services" => Self::Services,
            "hide" => Self::Hide,
            "hide_others" => Self::HideOthers,
            "show_all" => Self::ShowAll,
            "quit" => Self::Quit,
            "cut" => Self::Cut,
            "copy" => Self::Copy,
            "paste" => Self::Paste,
            "select_all" => Self::SelectAll,
            "minimize" => Self::Minimize,
            "zoom" => Self::Zoom,
            "fullscreen" => Self::Fullscreen,
            "close_window" => Self::CloseWindow,
            "bring_all_to_front" => Self::BringAllToFront,
            _ => return None,
        })
    }
}

enum Kind<'a> { Sep, Native(Native), Sub(&'a [Node]), Item, Check(bool) }

fn kind(n: &Node) -> Result<Kind<'_>, String> {
    if n.sep {
        return Ok(Kind::Sep);
    }
    if let Some(s) = &n.native {
        return Native::parse(s).map(Kind::Native).ok_or_else(|| format!("unknown native menu item {s:?}"));
    }
    if let Some(items) = &n.items {
        if n.label.as_deref().unwrap_or("").is_empty() {
            return Err("submenu without label".into());
        }
        if let Some(r) = n.role.as_deref().filter(|r| !matches!(*r, "window" | "help" | "app")) {
            return Err(format!("unknown submenu role {r:?}"));
        }
        return Ok(Kind::Sub(items));
    }
    if n.id.as_deref().unwrap_or("").is_empty() || n.label.as_deref().unwrap_or("").is_empty() {
        return Err("menu item needs an id and a label".into());
    }
    Ok(n.checked.map(Kind::Check).unwrap_or(Kind::Item))
}

/// Checks the whole spec before touching the live menu: top level is submenus only,
/// node shapes are valid, ids are unique, nesting is bounded.
fn validate(spec: &[Node]) -> Result<(), String> {
    fn walk<'a>(nodes: &'a [Node], depth: usize, ids: &mut std::collections::HashSet<&'a str>) -> Result<(), String> {
        if depth > 4 {
            return Err("menu nested too deep".into());
        }
        for n in nodes {
            match kind(n)? {
                Kind::Sub(items) => walk(items, depth + 1, ids)?,
                Kind::Item | Kind::Check(_) => {
                    let id = n.id.as_deref().unwrap_or_default();
                    if !ids.insert(id) {
                        return Err(format!("duplicate menu id {id:?}"));
                    }
                }
                Kind::Sep | Kind::Native(_) => {}
            }
        }
        Ok(())
    }
    if spec.is_empty() {
        return Err("empty menu".into());
    }
    if let Some(n) = spec.iter().find(|n| !matches!(kind(n), Ok(Kind::Sub(_)))) {
        return Err(format!("top-level menu entries must be submenus ({:?})", n.label.as_deref().or(n.id.as_deref()).unwrap_or("?")));
    }
    walk(spec, 0, &mut Default::default())
}

fn build(app: &AppHandle, n: &Node, reg: &mut HashMap<String, MenuItemKind<Wry>>) -> tauri::Result<MenuItemKind<Wry>> {
    let label = n.label.as_deref();
    let enabled = n.enabled.unwrap_or(true);
    let accel = n.accel.as_deref().filter(|a| !a.is_empty());
    Ok(match kind(n).map_err(|e| tauri::Error::Anyhow(anyhow::anyhow!(e)))? {
        Kind::Sep => MenuItemKind::Predefined(PredefinedMenuItem::separator(app)?),
        Kind::Native(p) => MenuItemKind::Predefined(match p {
            Native::About => {
                let info = app.package_info();
                let meta = AboutMetadata { name: Some("Bookshelf".into()), version: Some(info.version.to_string()), ..Default::default() };
                PredefinedMenuItem::about(app, label, Some(meta))?
            }
            Native::Services => PredefinedMenuItem::services(app, label)?,
            Native::Hide => PredefinedMenuItem::hide(app, label)?,
            Native::HideOthers => PredefinedMenuItem::hide_others(app, label)?,
            Native::ShowAll => PredefinedMenuItem::show_all(app, label)?,
            Native::Quit => PredefinedMenuItem::quit(app, label)?,
            Native::Cut => PredefinedMenuItem::cut(app, label)?,
            Native::Copy => PredefinedMenuItem::copy(app, label)?,
            Native::Paste => PredefinedMenuItem::paste(app, label)?,
            Native::SelectAll => PredefinedMenuItem::select_all(app, label)?,
            Native::Minimize => PredefinedMenuItem::minimize(app, label)?,
            Native::Zoom => PredefinedMenuItem::maximize(app, label)?,
            Native::Fullscreen => PredefinedMenuItem::fullscreen(app, label)?,
            Native::CloseWindow => PredefinedMenuItem::close_window(app, label)?,
            Native::BringAllToFront => PredefinedMenuItem::bring_all_to_front(app, label)?,
        }),
        Kind::Sub(items) => {
            let sub = Submenu::new(app, label.unwrap_or_default(), enabled)?;
            for c in items {
                sub.append(&build(app, c, reg)?)?;
            }
            #[cfg(target_os = "macos")]
            match n.role.as_deref() {
                Some("window") => sub.set_as_windows_menu_for_nsapp()?,
                Some("help") => sub.set_as_help_menu_for_nsapp()?,
                _ => {}
            }
            MenuItemKind::Submenu(sub)
        }
        Kind::Item => {
            let id = n.id.clone().unwrap_or_default();
            let it = MenuItemKind::MenuItem(MenuItem::with_id(app, id.clone(), label.unwrap_or_default(), enabled, accel)?);
            reg.insert(id, it.clone());
            it
        }
        Kind::Check(on) => {
            let id = n.id.clone().unwrap_or_default();
            let it = MenuItemKind::Check(CheckMenuItem::with_id(app, id.clone(), label.unwrap_or_default(), enabled, on, accel)?);
            reg.insert(id, it.clone());
            it
        }
    })
}

/// Install the app menu from the front end's spec. Returns whether a native
/// menu is in use (macOS); the front end then lets the menu own its accelerators.
#[tauri::command]
pub async fn menu_set(app: AppHandle, spec: Vec<Node>) -> Result<bool, String> {
    if !cfg!(target_os = "macos") {
        return Ok(false);
    }
    validate(&spec)?;
    let mut reg = HashMap::new();
    let menu = Menu::new(&app).map_err(|e| e.to_string())?;
    for n in &spec {
        menu.append(&build(&app, n, &mut reg).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    app.set_menu(menu).map_err(|e| e.to_string())?;
    *app.state::<MenuState>().0.lock().unwrap_or_else(|e| e.into_inner()) = reg;
    Ok(true)
}

/// Per-item update for the installed menu; unknown ids are ignored (the menu may have been rebuilt meanwhile).
#[derive(Debug, Deserialize)]
pub struct Patch {
    id: String,
    enabled: Option<bool>,
    checked: Option<bool>,
    label: Option<String>,
}

#[tauri::command]
pub async fn menu_state(app: AppHandle, patch: Vec<Patch>) -> Result<(), String> {
    // Clone the handles out first: the setters run on the main thread, which also takes this lock in `on_event`.
    let items: Vec<(Patch, MenuItemKind<Wry>)> = {
        let reg = app.state::<MenuState>().0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        patch.into_iter().filter_map(|p| reg.get(&p.id).cloned().map(|it| (p, it))).collect()
    };
    for (p, it) in items {
        let r = match &it {
            MenuItemKind::MenuItem(i) => p.enabled.map_or(Ok(()), |v| i.set_enabled(v)).and_then(|_| p.label.as_ref().map_or(Ok(()), |v| i.set_text(v))),
            MenuItemKind::Check(i) => p
                .enabled
                .map_or(Ok(()), |v| i.set_enabled(v))
                .and_then(|_| p.checked.map_or(Ok(()), |v| i.set_checked(v)))
                .and_then(|_| p.label.as_ref().map_or(Ok(()), |v| i.set_text(v))),
            _ => Ok(()),
        };
        r.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Click on a custom item → `menu` event with its id (predefined items are handled natively).
pub fn on_event(app: &AppHandle, ev: MenuEvent) {
    let id = ev.id().0.as_str();
    let ours = app.state::<MenuState>().0.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id);
    if ours {
        let _ = app.emit("menu", id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(j: &str) -> Vec<Node> {
        serde_json::from_str(j).unwrap()
    }

    #[test]
    fn accepts_a_full_spec() {
        let s = parse(r#"[
            {"label":"Bookshelf","role":"app","items":[{"native":"about","label":"关于 Bookshelf"},{"sep":true},{"id":"go.settings","label":"设置…","accel":"CmdOrCtrl+,"},{"native":"services"},{"native":"hide"},{"native":"hide_others"},{"native":"show_all"},{"native":"quit"}]},
            {"label":"编辑","items":[{"id":"edit.undo","label":"撤销","accel":"CmdOrCtrl+Z"},{"id":"edit.redo","label":"重做","accel":"CmdOrCtrl+Shift+Z"},{"sep":true},{"native":"cut"},{"native":"copy"},{"native":"paste"},{"native":"select_all"}]},
            {"label":"显示","items":[{"id":"view.dark","label":"深色模式","checked":true},{"label":"切换书库","items":[{"id":"lib.switch.a","label":"A","checked":false}]},{"native":"fullscreen"}]},
            {"label":"窗口","role":"window","items":[{"native":"minimize"},{"native":"zoom"},{"native":"close_window"},{"native":"bring_all_to_front"}]},
            {"label":"帮助","role":"help","items":[{"id":"help.website","label":"网站","enabled":false}]}
        ]"#);
        validate(&s).unwrap();
        assert!(matches!(kind(&s[2].items.as_ref().unwrap()[0]), Ok(Kind::Check(true))));
        assert!(matches!(kind(&s[1].items.as_ref().unwrap()[0]), Ok(Kind::Item)));
    }

    #[test]
    fn rejects_bad_specs() {
        for (j, why) in [
            (r#"[]"#, "empty"),
            (r#"[{"id":"x","label":"X"}]"#, "top-level item"),
            (r#"[{"sep":true}]"#, "top-level separator"),
            (r#"[{"label":"A","items":[{"native":"format_disk"}]}]"#, "unknown native"),
            (r#"[{"label":"A","items":[{"label":"no id"}]}]"#, "item without id"),
            (r#"[{"label":"A","items":[{"id":"x"}]}]"#, "item without label"),
            (r#"[{"items":[]}]"#, "submenu without label"),
            (r#"[{"label":"A","role":"dock","items":[]}]"#, "unknown role"),
            (r#"[{"label":"A","items":[{"id":"x","label":"1"}]},{"label":"B","items":[{"id":"x","label":"2"}]}]"#, "duplicate id"),
            (r#"[{"label":"1","items":[{"label":"2","items":[{"label":"3","items":[{"label":"4","items":[{"label":"5","items":[{"label":"6","items":[]}]}]}]}]}]}]"#, "too deep"),
        ] {
            assert!(validate(&parse(j)).is_err(), "{why}");
        }
    }
}
