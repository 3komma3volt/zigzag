//! Keyboard shortcuts: every menu command, tool and shape tool, with the
//! keys each one has, and Edit › Keyboard Shortcuts to change them (its
//! model is VectorCraft's: Tools | Menu Commands, a table to record keys
//! in, a conflict bar to take a key from another command, Undo, and Cancel
//! puts back what the dialog changed). Contextual keys (point editing,
//! panning, tab navigation, 1–3 zoom) stay with their tools.
//!
//! Started from PR 86 by Wesley Daniel (wesleydanieell).

use crate::app::{Studio, Tool};
use crate::commands::{Action, Sc};
use crate::shapes::{KINDS, ShapeKind};
use eframe::egui::{self, Event, Key};
use std::collections::{BTreeMap, BTreeSet};
use zigzag::{
    i18n::{tr, trc},
    tr,
};

/// Changed shortcuts by command id, as "Command+Alt+Shift+Key"; "" takes
/// a command's key away.
pub type Overrides = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Action(Action),
    Shape(ShapeKind),
    /// The key held to drag a point without snapping (see `FreeKey`).
    IgnoreSnapping,
}

impl Target {
    // The command IDs are the same names used by the native menu, never
    // display labels (which change with the UI language).
    pub fn id(self) -> String {
        match self {
            Self::Action(a) => format!("{a:?}"),
            Self::Shape(k) => format!("Shape({k:?})"),
            Self::IgnoreSnapping => FreeKey::ID.into(),
        }
    }

    pub fn action(self) -> Option<Action> {
        match self {
            Self::Action(a) => Some(a),
            Self::Shape(_) | Self::IgnoreSnapping => None,
        }
    }
}

/// The key held while dragging a point to place it without snapping
/// (Ignore Snapping, last of the Tools in Keyboard Shortcuts): a modifier,
/// or any key a command could have, on its own. Kept in the shortcuts'
/// overrides under `FreeKey::ID`, so the dialog's Undo, Cancel and Restore
/// Defaults cover it. Shift (the drag's 45°) and Ctrl outside a Mac (⌘,
/// which lends Direct Selection) can't be given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FreeKey {
    #[default]
    Alt,
    Control,
    Key(Key),
    None,
}

impl FreeKey {
    pub const ID: &'static str = "Modifier(IgnoreSnapping)";

    fn encode(self) -> String {
        match self {
            FreeKey::Alt => "Alt".into(),
            FreeKey::Control => "Control".into(),
            FreeKey::Key(k) => k.name().into(),
            FreeKey::None => String::new(),
        }
    }

    fn decode(s: &str) -> Option<FreeKey> {
        match s {
            "Alt" => Some(FreeKey::Alt),
            "Control" => cfg!(target_os = "macos").then_some(FreeKey::Control),
            "" => Some(FreeKey::None),
            _ => Key::from_name(s).map(FreeKey::Key).filter(|k| k.sc().is_some_and(assignable)),
        }
    }

    /// A key's own shortcut, to find who else has it; none for a modifier.
    fn sc(self) -> Option<Sc> {
        match self {
            FreeKey::Key(key) => Some(Sc { key, cmd: false, shift: false, alt: false }),
            _ => None,
        }
    }

    /// As the key caps show keys: ⌥ or Alt, ⌃ or Ctrl, F5; none for None.
    pub fn text(self, ctx: &egui::Context) -> String {
        match self {
            FreeKey::Alt => ctx.format_modifiers(egui::Modifiers::ALT),
            FreeKey::Control => ctx.format_modifiers(egui::Modifiers::CTRL),
            FreeKey::Key(_) => self.sc().map(|sc| key_text(ctx, sc)).unwrap_or_default(),
            FreeKey::None => String::new(),
        }
    }

    pub fn held(self, i: &egui::InputState) -> bool {
        match self {
            FreeKey::Alt => i.modifiers.alt,
            FreeKey::Control => cfg!(target_os = "macos") && i.modifiers.ctrl,
            FreeKey::Key(k) => i.key_down(k),
            FreeKey::None => false,
        }
    }

    /// What a press while recording gives: a key pressed on its own, or a
    /// modifier held alone; else the keys that can't be held (as they're
    /// shown, to say so). Nothing yet while no key is down.
    fn pressed(
        ctx: &egui::Context, key: Option<Key>, m: egui::Modifiers,
    ) -> Option<Result<FreeKey, String>> {
        // (On a Mac, ⌘ is `mac_cmd` and Control is `ctrl`; elsewhere Ctrl is
        // both `ctrl` and `command`.)
        let reserved = if cfg!(target_os = "macos") {
            m.shift || m.mac_cmd
        } else {
            m.shift || m.ctrl || m.command
        };
        if let Some(key) = key {
            let sc = Sc { key, cmd: m.command, shift: m.shift, alt: m.alt };
            let alone = FreeKey::Key(key);
            return Some(if m.is_none() && alone.sc().is_some_and(assignable) {
                Ok(alone)
            } else {
                let mut text = key_text(ctx, sc);
                if m.ctrl && cfg!(target_os = "macos") {
                    text = format!("{}{text}", ctx.format_modifiers(egui::Modifiers::CTRL));
                }
                Err(text)
            });
        }
        if reserved {
            return Some(Err(ctx.format_modifiers(m)));
        }
        match (m.alt, m.ctrl) {
            (true, false) => Some(Ok(FreeKey::Alt)),
            (false, true) => Some(Ok(FreeKey::Control)),
            _ => None,
        }
    }
}

pub fn free_key(overrides: &Overrides) -> FreeKey {
    overrides
        .get(FreeKey::ID)
        .and_then(|s| FreeKey::decode(s))
        .unwrap_or_default()
}

fn free_label() -> &'static str {
    tr("Ignore Snapping (hold while dragging)")
}

fn encode(sc: Sc) -> String {
    format!(
        "{}{}{}{}",
        if sc.cmd { "Command+" } else { "" },
        if sc.alt { "Alt+" } else { "" },
        if sc.shift { "Shift+" } else { "" },
        sc.key.name()
    )
}

fn decode(mut s: &str) -> Option<Sc> {
    let cmd = s.starts_with("Command+");
    if cmd {
        s = s.strip_prefix("Command+")?;
    }
    let alt = s.starts_with("Alt+");
    if alt {
        s = s.strip_prefix("Alt+")?;
    }
    let shift = s.starts_with("Shift+");
    if shift {
        s = s.strip_prefix("Shift+")?;
    }
    Some(Sc {
        key: Key::from_name(s)?,
        cmd,
        shift,
        alt,
    })
}

// Keys portable to both egui and native menu accelerators. Keep contextual
// navigation, editing, and the Space gesture reserved.
fn assignable(sc: Sc) -> bool {
    matches!(
        sc.key,
        Key::A
            | Key::B
            | Key::C
            | Key::D
            | Key::E
            | Key::F
            | Key::G
            | Key::H
            | Key::I
            | Key::J
            | Key::K
            | Key::L
            | Key::M
            | Key::N
            | Key::O
            | Key::P
            | Key::Q
            | Key::R
            | Key::S
            | Key::T
            | Key::U
            | Key::V
            | Key::W
            | Key::X
            | Key::Y
            | Key::Z
            | Key::Num0
            | Key::Num1
            | Key::Num2
            | Key::Num3
            | Key::Num4
            | Key::Num5
            | Key::Num6
            | Key::Num7
            | Key::Num8
            | Key::Num9
            | Key::Minus
            | Key::Equals
            | Key::Comma
            | Key::Period
            | Key::Quote
            | Key::Backtick
            | Key::Backslash
            | Key::OpenBracket
            | Key::CloseBracket
            | Key::Semicolon
            | Key::Slash
            | Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    ) && (sc.cmd || !matches!(sc.key, Key::OpenBracket | Key::CloseBracket))
        // The three zoom presets have their own settings.
        && !(!sc.cmd && !sc.alt && matches!(sc.key, Key::Num1 | Key::Num2 | Key::Num3))
        && !(sc.cmd && sc.key == Key::X)
        // N pins review notes; Ctrl+Alt+S/R are the developer capture keys.
        && !(!sc.cmd && !sc.alt && sc.key == Key::N)
        && !(sc.cmd && sc.alt && matches!(sc.key, Key::S | Key::R))
}

/// One command a shortcut can be given.
#[derive(Clone, Copy)]
pub struct Binding {
    pub target: Target,
    pub label: &'static str,
    pub default: Option<Sc>,
    /// In the menus (the native menu shows its key).
    pub menu: bool,
    /// The menu it's in, for Menu Commands; tools and shapes have none.
    pub group: Option<&'static str>,
}

impl Binding {
    /// Copy and Paste: the system sends them as clipboard events too.
    pub fn fixed(self) -> bool {
        matches!(self.target, Target::Action(Action::Copy | Action::Paste))
    }

    pub fn tool(self) -> bool {
        self.group.is_none()
    }

    pub fn effective(self, overrides: &Overrides) -> Option<Sc> {
        match overrides.get(&self.target.id()) {
            Some(s) => decode(s),
            None => self.default,
        }
    }

    fn keys(self, sc: Sc) -> Vec<Sc> {
        let mut keys = vec![sc];
        if Some(sc) == self.default {
            match self.target {
                // The original aliases for these two commands.
                Target::Action(Action::Tool(Tool::AddAnchor)) => {
                    keys.extend([
                        Sc {
                            key: Key::Plus,
                            shift: true,
                            ..sc
                        },
                        Sc {
                            key: Key::Equals,
                            ..sc
                        },
                        Sc {
                            key: Key::Equals,
                            shift: true,
                            ..sc
                        },
                    ]);
                }
                Target::Action(Action::Delete) => keys.push(Sc {
                    key: Key::Delete,
                    ..sc
                }),
                _ => {}
            }
        }
        keys
    }

    fn held_keys(self, overrides: &Overrides) -> Vec<Sc> {
        self.effective(overrides)
            .map(|sc| self.keys(sc))
            .unwrap_or_default()
    }

    pub fn matches(self, event: &Event, sc: Sc) -> bool {
        if let Event::Key {
            key,
            modifiers,
            pressed: true,
            repeat,
            ..
        } = event
        {
            // Direct Selection consumed the first press on a point. A repeat
            // must never fall through to deleting its parent object.
            if *repeat && self.target == Target::Action(Action::Delete) {
                return false;
            }
            if *key == sc.key && modifiers.matches_exact(sc.egui().modifiers) {
                return true;
            }
            // Only the defaults have aliases; changing a shortcut replaces them.
            if Some(sc) == self.default {
                return match self.target {
                    Target::Action(Action::Tool(Tool::AddAnchor)) => {
                        matches!(key, Key::Plus | Key::Equals)
                            && !modifiers.command
                            && !modifiers.ctrl
                            && !modifiers.alt
                    }
                    Target::Action(Action::Delete) => *key == Key::Delete && modifiers.is_none(),
                    _ => false,
                };
            }
        }
        false
    }
}

/// Every command a shortcut can be given: the menus' commands (each once,
/// in its first menu), then the tools and shape tools.
pub fn bindings() -> Vec<Binding> {
    let mut out: Vec<Binding> = Vec::new();
    for (menu, actions) in crate::commands::action_groups() {
        for (a, label, sc) in actions {
            if out.iter().any(|b| b.target == Target::Action(a)) {
                continue;
            }
            out.push(Binding {
                target: Target::Action(a),
                label: tr(label),
                default: sc,
                menu: true,
                group: Some(menu),
            });
        }
        // (Not `menu`: with no row in the Mac's menu bar to take their
        // shortcut, it's the window's to.)
        for (a, label, _) in crate::commands::PANEL_ACTIONS.into_iter().filter(|p| p.2 == menu) {
            out.push(Binding {
                target: Target::Action(a),
                label: tr(label),
                default: None,
                menu: false,
                group: Some(menu),
            });
        }
    }
    for t in crate::glossary::TOOLS {
        if t == Tool::Shape {
            continue;
        }
        let tool = crate::glossary::tool(t);
        let target = Target::Action(Action::Tool(t));
        // A tool in a menu too (Rotate) is listed with the tools.
        if let Some(b) = out.iter_mut().find(|b| b.target == target) {
            b.group = None;
            b.label = trc("tool", tool.name);
            continue;
        }
        out.push(Binding {
            target,
            label: trc("tool", tool.name),
            default: decode(tool.key),
            menu: false,
            group: None,
        });
    }
    for k in KINDS {
        out.push(Binding {
            target: Target::Shape(k),
            label: tr(k.name()),
            default: decode(k.key()),
            menu: false,
            group: None,
        });
    }
    out
}

/// Every command besides `target` that currently holds any key (or alias) of `sc`.
fn conflicts(all: &[Binding], target: Binding, sc: Sc, overrides: &Overrides) -> Vec<Binding> {
    let keys = target.keys(sc);
    all.iter()
        .copied()
        .filter(|b| {
            b.target != target.target
                && b.held_keys(overrides)
                    .iter()
                    .any(|key| keys.contains(key))
        })
        .collect()
}

pub fn load(value: &serde_json::Value) -> Overrides {
    let mut out: Overrides = serde_json::from_value(value.clone()).unwrap_or_default();
    let all = bindings();
    out.retain(|id, value| {
        if id == FreeKey::ID {
            return FreeKey::decode(value).is_some_and(|k| k != FreeKey::default());
        }
        all.iter().any(|b| {
            b.target.id() == *id
                && !b.fixed()
                && if value.is_empty() {
                    b.default.is_some()
                } else {
                    decode(value).is_some_and(|sc| assignable(sc) && Some(sc) != b.default)
                }
        })
    });
    // Unknown or invalid saved values never replace defaults. Nor does one
    // that takes a key another saved value has. A key someone gave a
    // command stays theirs, though, when a later version gives it to a new
    // command by default: that one goes without, as if the key had been
    // taken from it in the dialog.
    loop {
        let invalid = all.iter().find_map(|b| {
            let sc = b.effective(&out).filter(|_| out.contains_key(&b.target.id()))?;
            let others = conflicts(&all, *b, sc, &out);
            (!others.is_empty()).then(|| (b.target.id(), others))
        });
        let Some((id, others)) = invalid else { break };
        if others.iter().all(|o| !o.fixed() && !out.contains_key(&o.target.id())) {
            for o in others {
                out.insert(o.target.id(), String::new());
            }
        } else {
            out.remove(&id);
        }
    }
    // (Nor does a held key a command has: that runs the command.)
    if let Some(sc) = free_key(&out).sc()
        && all.iter().any(|b| b.held_keys(&out).contains(&sc))
    {
        out.remove(FreeKey::ID);
    }
    out
}

/// The key's own sign where it has one (+, not "Plus").
pub fn key_text(ctx: &egui::Context, sc: Sc) -> String {
    let s = ctx.format_shortcut(&sc.egui());
    let sign = match sc.key {
        Key::Plus => "+",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Backtick => "`",
        Key::Backslash => "\\",
        Key::Slash => "/",
        Key::Semicolon => ";",
        Key::Quote => "'",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        _ => return s,
    };
    match s.strip_suffix(sc.key.name()) {
        Some(mods) => format!("{mods}{sign}"),
        None => s,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Area {
    #[default]
    Tools,
    Menus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    WithShortcut,
    Changed,
}

impl Filter {
    const ALL: [Filter; 3] = [Filter::All, Filter::WithShortcut, Filter::Changed];

    fn label(self) -> &'static str {
        match self {
            Filter::All => tr("All Commands"),
            Filter::WithShortcut => tr("With a Shortcut"),
            Filter::Changed => tr("Changed"),
        }
    }
}

/// A key wanted for a command that one or more others already have.
#[derive(Clone)]
struct Clash {
    target: Target,
    sc: Sc,
    holders: Vec<Target>,
    holder_label: String,
}

/// Edit › Keyboard Shortcuts while it's open.
#[derive(Default)]
pub struct KeysDialog {
    pub area: Area,
    pub filter: Filter,
    pub search: String,
    /// Menus folded shut in Menu Commands.
    folded: BTreeSet<&'static str>,
    /// The command whose keys are being recorded.
    pub recording: Option<Target>,
    /// What was pressed for it (with Control held alone, on a Mac).
    pressed: Option<(Sc, bool)>,
    /// Ignore Snapping's key is being recorded: a modifier held down.
    pub recording_free: bool,
    /// What was held for it, or the keys that can't be (as they're shown).
    free_pressed: Option<Result<FreeKey, String>>,
    clash: Option<Clash>,
    message: Option<String>,
    /// The shortcuts as they were when the dialog opened: Cancel's.
    at_open: Overrides,
    undo: Vec<Overrides>,
}

const DIALOG_W: f32 = 560.0;
const TABLE_H: f32 = 380.0;
const ROW_H: f32 = 28.0;
const CAP_W: f32 = 112.0;

pub(crate) fn shortcut_for_action(overrides: &Overrides, action: Action, default: Option<Sc>) -> Option<Sc> {
    match overrides.get(&Target::Action(action).id()) {
        Some(s) => decode(s),
        None => default,
    }
}

impl Studio {
    pub fn shortcut_for_action(&self, action: Action, default: Option<Sc>) -> Option<Sc> {
        shortcut_for_action(&self.prefs.shortcuts, action, default)
    }

    /// The tool's or shape's key as the tool strip shows it ("" for none).
    pub fn shortcut_label(&self, target: Target) -> String {
        let default = match target {
            Target::Action(Action::Tool(t)) => crate::glossary::tool(t).key,
            Target::Shape(k) => k.key(),
            _ => "",
        };
        match self.prefs.shortcuts.get(&target.id()) {
            None => default.to_owned(),
            Some(s) => match (decode(s), &self.egui_ctx) {
                (Some(sc), Some(ctx)) => key_text(ctx, sc),
                (Some(sc), None) => encode(sc),
                (None, _) => String::new(),
            },
        }
    }

    /// Gives `binding` the key `sc` (or none) without saving or rebuilding menus.
    fn put_shortcut_unsaved(&mut self, binding: Binding, sc: Option<Sc>) {
        let id = binding.target.id();
        if sc == binding.default {
            self.prefs.shortcuts.remove(&id);
        } else {
            self.prefs
                .shortcuts
                .insert(id, sc.map(encode).unwrap_or_default());
        }
    }

    /// Gives `binding` the key `sc` (or none), saved at once.
    fn put_shortcut(&mut self, binding: Binding, sc: Option<Sc>) {
        self.put_shortcut_unsaved(binding, sc);
        self.shortcuts_changed();
    }

    fn shortcuts_changed(&mut self) {
        self.prefs.save();
        self.remake_native_menu();
    }

    /// Gives `binding` the key `sc`, unless it's reserved or another command
    /// has it (for tests: the dialog says why).
    #[cfg(test)]
    fn set_shortcut(&mut self, binding: Binding, sc: Sc) -> Result<(), String> {
        if binding.fixed() || (Some(sc) != binding.default && !assignable(sc)) {
            return Err("reserved".into());
        }
        let all = bindings();
        if let Some(other) = conflicts(&all, binding, sc, &self.prefs.shortcuts).into_iter().next() {
            return Err(format!("used by {}", other.label));
        }
        self.put_shortcut(binding, Some(sc));
        Ok(())
    }

    pub fn open_keys_dialog(&mut self) {
        self.keys_dialog = Some(KeysDialog {
            at_open: self.prefs.shortcuts.clone(),
            ..Default::default()
        });
    }

    /// While Keyboard Shortcuts is open, the keys are its own: a key pressed
    /// while one is recorded is taken (before the canvas or a text field
    /// sees it), and no command runs. True while it's open.
    pub(crate) fn keys_dialog_takes_keys(&mut self, ctx: &egui::Context) -> bool {
        let Some(d) = &mut self.keys_dialog else {
            return false;
        };
        if d.recording.is_some() || d.recording_free {
            let got = ctx.input_mut(|i| {
                let mut got = None;
                i.events.retain(|e| match e {
                    Event::Key {
                        key,
                        modifiers,
                        pressed,
                        repeat,
                        ..
                    } => {
                        if *pressed && !*repeat && got.is_none() {
                            got = Some((*key, *modifiers));
                        }
                        false
                    }
                    Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) => false,
                    _ => true,
                });
                got
            });
            if d.recording_free {
                // (A modifier alone sends no key: it's read as held.)
                match got {
                    Some((Key::Escape, m)) if m.is_none() => d.recording_free = false,
                    Some((key, m)) => d.free_pressed = FreeKey::pressed(ctx, Some(key), m),
                    None => {
                        let held = ctx.input(|i| i.modifiers);
                        d.free_pressed = FreeKey::pressed(ctx, None, held);
                    }
                }
            } else if let Some((key, m)) = got {
                if key == Key::Escape && m.is_none() {
                    d.recording = None;
                } else {
                    let sc = Sc {
                        key,
                        cmd: m.command,
                        shift: m.shift,
                        alt: m.alt,
                    };
                    // On macOS, physical Control is distinct from Command even when both are held.
                    let has_ctrl = if cfg!(target_os = "macos") {
                        m.ctrl
                    } else {
                        m.ctrl && !m.command
                    };
                    d.pressed = Some((sc, has_ctrl));
                }
            }
        }
        true
    }

    /// Edit › Keyboard Shortcuts.
    pub(crate) fn keys_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.keys_dialog.take() else {
            return;
        };
        let all = bindings();
        let find = |t: Target| all.iter().copied().find(|b| b.target == t);

        // A key held for Ignore Snapping.
        if let Some(got) = d.free_pressed.take() {
            d.recording_free = false;
            d.message = None;
            d.clash = None;
            match got {
                Ok(k) if k == free_key(&self.prefs.shortcuts) => {}
                Ok(k) => {
                    // (A key a command has would run it too: it's taken, or left.)
                    let holders: Vec<Binding> = k
                        .sc()
                        .map(|sc| {
                            all.iter()
                                .copied()
                                .filter(|b| b.held_keys(&self.prefs.shortcuts).contains(&sc))
                                .collect()
                        })
                        .unwrap_or_default();
                    if let (Some(sc), false) = (k.sc(), holders.is_empty()) {
                        d.clash = Some(Clash {
                            target: Target::IgnoreSnapping,
                            sc,
                            holder_label: holders.iter().map(|o| o.label).collect::<Vec<_>>().join(", "),
                            holders: holders.into_iter().map(|o| o.target).collect(),
                        });
                    } else {
                        d.undo.push(self.prefs.shortcuts.clone());
                        self.put_free_key(k);
                    }
                }
                Err(keys) => {
                    d.message = Some(tr!("{key} can't be held to ignore snapping.", key = keys));
                }
            }
        }

        // A key pressed for the command being recorded.
        if let Some((sc, ctrl)) = d.pressed.take()
            && let Some(b) = d.recording.take().and_then(find)
        {
            d.message = None;
            d.clash = None;
            if ctrl || (Some(sc) != b.default && !assignable(sc)) {
                let key = if ctrl {
                    let mut mods = sc.egui().modifiers;
                    mods.ctrl = true;
                    ctx.format_shortcut(&egui::KeyboardShortcut::new(mods, sc.key))
                } else {
                    key_text(ctx, sc)
                };
                d.message = Some(tr!("{key} is reserved.", key = key));
            } else if Some(sc) != b.effective(&self.prefs.shortcuts) {
                let mut others: Vec<(Target, &str)> = conflicts(&all, b, sc, &self.prefs.shortcuts)
                    .into_iter()
                    .map(|o| (o.target, o.label))
                    .collect();
                if free_key(&self.prefs.shortcuts).sc().is_some_and(|f| b.keys(sc).contains(&f)) {
                    others.push((Target::IgnoreSnapping, free_label()));
                }
                if !others.is_empty() {
                    let holder_label = others.iter().map(|o| o.1).collect::<Vec<_>>().join(", ");
                    d.clash = Some(Clash {
                        target: b.target,
                        sc,
                        holders: others.into_iter().map(|o| o.0).collect(),
                        holder_label,
                    });
                } else {
                    d.undo.push(self.prefs.shortcuts.clone());
                    self.put_shortcut(b, Some(sc));
                }
            }
        }

        let (mut ok, mut cancel) = (false, false);
        let modal = crate::dialog::show_with(
            ctx,
            egui::Id::unique("keyboard-shortcuts"),
            crate::dialog::Place::Center,
            22,
            |ui| {
                ui.set_width(DIALOG_W);
                crate::dialog::heading(ui, tr("Keyboard Shortcuts"));
                self.keys_header(ui, &mut d);
                ui.add_space(10.0);
                self.keys_table(ui, &mut d, &all);
                ui.add_space(8.0);
                self.keys_bar(ui, &mut d, &all);
                crate::dialog::buttons(ui, |ui| {
                    ok = crate::dialog::primary(ui, tr("OK"), true).clicked();
                    cancel = crate::dialog::secondary(ui, tr("Cancel")).clicked();
                    crate::dialog::apart(ui, |ui| {
                        let undo = ui.add_enabled_ui(!d.undo.is_empty(), |ui| {
                            crate::dialog::secondary(ui, tr("Undo"))
                        });
                        if undo.inner.clicked()
                            && let Some(was) = d.undo.pop()
                        {
                            self.prefs.shortcuts = was;
                            self.shortcuts_changed();
                            d.clash = None;
                            d.message = None;
                        }
                        let defaults = ui.add_enabled_ui(!self.prefs.shortcuts.is_empty(), |ui| {
                            crate::dialog::secondary(ui, tr("Restore Defaults"))
                        });
                        if defaults.inner.clicked() {
                            d.undo.push(std::mem::take(&mut self.prefs.shortcuts));
                            self.shortcuts_changed();
                            d.clash = None;
                            d.message = None;
                        }
                    });
                });
            },
        );
        // (Escape while recording is the recorder's: it never gets here.)
        if modal.should_close() && d.recording.is_none() && !d.recording_free {
            cancel = true;
        }
        if cancel {
            if self.prefs.shortcuts != d.at_open {
                self.prefs.shortcuts = std::mem::take(&mut d.at_open);
                self.shortcuts_changed();
            }
            return;
        }
        if ok {
            return;
        }
        self.keys_dialog = Some(d);
    }

    /// Tools | Menu Commands, the filter and the search.
    fn keys_header(&mut self, ui: &mut egui::Ui, d: &mut KeysDialog) {
        ui.horizontal(|ui| {
            let was = d.area;
            crate::theme::segmented(
                ui,
                "keys-area",
                &mut d.area,
                &[(Area::Tools, tr("Tools")), (Area::Menus, tr("Menu Commands"))],
            );
            if d.area != was {
                d.recording = None;
                d.recording_free = false;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let search = ui
                    .add(
                        egui::TextEdit::singleline(&mut d.search)
                            .hint_text(tr("Search"))
                            .desired_width(150.0),
                    )
                    .on_hover_text(tr("A command's name, or its keys"));
                if search.gained_focus() {
                    d.recording = None;
                    d.recording_free = false;
                }
                egui::ComboBox::from_id_salt("keys-filter")
                    .selected_text(d.filter.label())
                    .width(140.0)
                    .show_ui(ui, |ui| {
                        for f in Filter::ALL {
                            ui.selectable_value(&mut d.filter, f, f.label());
                        }
                    });
            });
        });
    }

    /// The commands, each with its key.
    fn keys_table(&mut self, ui: &mut egui::Ui, d: &mut KeysDialog, all: &[Binding]) {
        let p = crate::theme::pal_ui(ui);
        let ctx = ui.ctx().clone();
        let query = d.search.trim().to_lowercase();
        let shown = |b: &Binding, o: &Overrides| {
            let sc = b.effective(o);
            let filter = match d.filter {
                Filter::All => true,
                Filter::WithShortcut => sc.is_some(),
                Filter::Changed => o.contains_key(&b.target.id()),
            };
            let label = b.label.trim_end_matches('…').to_lowercase();
            filter
                && (query.is_empty()
                    || label.contains(&query)
                    || sc.is_some_and(|sc| key_text(&ctx, sc).to_lowercase().contains(&query)))
        };
        let rows: Vec<Binding> = all
            .iter()
            .copied()
            .filter(|b| (d.area == Area::Tools) == b.tool())
            .filter(|b| shown(b, &self.prefs.shortcuts))
            .collect();
        let free = free_key(&self.prefs.shortcuts);
        let free_shown = d.area == Area::Tools
            && match d.filter {
                Filter::All => true,
                Filter::WithShortcut => free != FreeKey::None,
                Filter::Changed => self.prefs.shortcuts.contains_key(FreeKey::ID),
            }
            && (query.is_empty()
                || free_label().to_lowercase().contains(&query)
                || free.text(&ctx).to_lowercase().contains(&query));
        let frame = egui::Frame::NONE
            .fill(p.dock)
            .stroke(egui::Stroke::new(1.0, p.separator))
            .corner_radius(8);
        frame.show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("keys-table", d.area))
                .max_height(TABLE_H)
                .min_scrolled_height(TABLE_H)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(ui.available_width());
                    if rows.is_empty() && !free_shown {
                        ui.add_space(12.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new(tr("No commands match.")).color(p.secondary),
                            );
                        });
                        return;
                    }
                    let mut group = None;
                    let mut stripe = false;
                    for b in rows {
                        if b.group != group {
                            group = b.group;
                            if let Some(g) = group {
                                // (Open while searching: what's found shows.)
                                let open = !query.is_empty() || !d.folded.contains(g);
                                if keys_group_row(ui, tr(g), open).clicked() && query.is_empty() {
                                    if open {
                                        d.folded.insert(g);
                                    } else {
                                        d.folded.remove(g);
                                    }
                                }
                            }
                        }
                        if let Some(g) = group
                            && query.is_empty()
                            && d.folded.contains(g)
                        {
                            continue;
                        }
                        stripe = !stripe;
                        self.keys_row(ui, d, b, stripe, all);
                    }
                    if free_shown {
                        self.free_key_row(ui, d, !stripe);
                    }
                });
        });
    }

    fn keys_row(
        &mut self,
        ui: &mut egui::Ui,
        d: &mut KeysDialog,
        b: Binding,
        stripe: bool,
        all: &[Binding],
    ) {
        let p = crate::theme::pal_ui(ui);
        let ctx = ui.ctx().clone();
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), egui::Sense::hover());
        if stripe {
            ui.painter().rect_filled(rect, 0, p.hover);
        }
        let current = b.effective(&self.prefs.shortcuts);
        let changed = self.prefs.shortcuts.contains_key(&b.target.id());
        let recording = d.recording == Some(b.target);
        let indent = if b.tool() { 12.0 } else { 28.0 };
        // Right to left: restore, take away, the key.
        let mut x = rect.right() - 8.0;
        let icon = 22.0;
        let restore = egui::Rect::from_center_size(
            egui::pos2(x - icon / 2.0, rect.center().y),
            egui::Vec2::splat(icon),
        );
        x -= icon + 2.0;
        let remove = egui::Rect::from_center_size(
            egui::pos2(x - icon / 2.0, rect.center().y),
            egui::Vec2::splat(icon),
        );
        x -= icon + 6.0;
        let cap = egui::Rect::from_min_size(
            egui::pos2(x - CAP_W, rect.center().y - 11.0),
            egui::vec2(CAP_W, 22.0),
        );
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + indent, rect.top()),
            egui::pos2(cap.left() - 8.0, rect.bottom()),
        );
        let fixed = b.fixed();
        let name = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(label_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(b.label).color(if fixed {
                            p.secondary
                        } else {
                            p.text
                        }))
                        .truncate()
                        .selectable(false),
                    )
                },
            )
            .inner;
        let text = if recording {
            tr("Type keys…").to_owned()
        } else {
            current.map(|sc| key_text(&ctx, sc)).unwrap_or_default()
        };
        let cap_resp = ui.put(cap, KeyCap { text: &text, recording, enabled: !fixed });
        let cap_resp = cap_resp.labelled_by(name.id);
        if fixed {
            cap_resp.on_hover_text(tr("Copy and Paste keys are the system's."));
        } else if cap_resp.clicked() {
            d.recording = if recording { None } else { Some(b.target) };
            d.recording_free = false;
            d.clash = None;
            d.message = None;
            ui.ctx().memory_mut(|m| m.stop_text_input());
        }
        // (Taking the key away is offered on the row under the pointer.)
        if !fixed && current.is_some() && !recording && ui.rect_contains_pointer(rect) {
            let r = ui.put(remove, |ui: &mut egui::Ui| {
                crate::theme::icon_button(ui, crate::icons::Icon::Close, tr("No Shortcut"), false, icon)
            });
            if r.on_hover_text(tr("No Shortcut")).clicked() {
                d.undo.push(self.prefs.shortcuts.clone());
                self.put_shortcut(b, None);
                d.clash = None;
                d.message = None;
            }
        }
        if changed && !recording {
            let default = b
                .default
                .map(|sc| key_text(&ctx, sc))
                .unwrap_or_else(|| tr("none").to_owned());
            let tip = tr!("Restore Default ({key})", key = default);
            let r = ui.put(restore, |ui: &mut egui::Ui| {
                crate::theme::icon_button(ui, crate::icons::Icon::Refresh, &tip, false, icon)
            });
            if r.on_hover_text(&tip).clicked() {
                // (Its default — or its aliases — may belong to others now: they give them up.)
                d.undo.push(self.prefs.shortcuts.clone());
                if let Some(sc) = b.default {
                    for other in conflicts(all, b, sc, &self.prefs.shortcuts) {
                        self.put_shortcut_unsaved(other, None);
                    }
                    if free_key(&self.prefs.shortcuts).sc().is_some_and(|f| b.keys(sc).contains(&f)) {
                        self.put_free_key_unsaved(FreeKey::None);
                    }
                }
                self.put_shortcut_unsaved(b, b.default);
                self.shortcuts_changed();
                d.clash = None;
                d.message = None;
            }
        }
    }

    /// Ignore Snapping, after the tools: the key held while dragging a
    /// point to place it freely. Its keys are recorded as a command's are,
    /// but only a modifier can be held through a drag.
    fn free_key_row(&mut self, ui: &mut egui::Ui, d: &mut KeysDialog, stripe: bool) {
        let p = crate::theme::pal_ui(ui);
        let ctx = ui.ctx().clone();
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), egui::Sense::hover());
        if stripe {
            ui.painter().rect_filled(rect, 0, p.hover);
        }
        let current = free_key(&self.prefs.shortcuts);
        let changed = self.prefs.shortcuts.contains_key(FreeKey::ID);
        let recording = d.recording_free;
        // Right to left: restore, take away, the key (as `keys_row`).
        let icon = 22.0;
        let mut x = rect.right() - 8.0;
        let restore = egui::Rect::from_center_size(
            egui::pos2(x - icon / 2.0, rect.center().y),
            egui::Vec2::splat(icon),
        );
        x -= icon + 2.0;
        let remove = egui::Rect::from_center_size(
            egui::pos2(x - icon / 2.0, rect.center().y),
            egui::Vec2::splat(icon),
        );
        x -= icon + 6.0;
        let cap = egui::Rect::from_min_size(
            egui::pos2(x - CAP_W, rect.center().y - 11.0),
            egui::vec2(CAP_W, 22.0),
        );
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 12.0, rect.top()),
            egui::pos2(cap.left() - 8.0, rect.bottom()),
        );
        let name = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(label_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(free_label()).color(p.text))
                            .truncate()
                            .selectable(false),
                    )
                },
            )
            .inner;
        let text = if recording {
            tr("Type keys…").to_owned()
        } else {
            current.text(&ctx)
        };
        let cap_resp = ui
            .put(cap, KeyCap { text: &text, recording, enabled: true })
            .labelled_by(name.id);
        if cap_resp.clicked() {
            d.recording_free = !recording;
            d.recording = None;
            d.clash = None;
            d.message = None;
            ui.ctx().memory_mut(|m| m.stop_text_input());
        }
        let mut put = None;
        if current != FreeKey::None && !recording && ui.rect_contains_pointer(rect) {
            let r = ui.put(remove, |ui: &mut egui::Ui| {
                crate::theme::icon_button(ui, crate::icons::Icon::Close, tr("No Shortcut"), false, icon)
            });
            if r.on_hover_text(tr("No Shortcut")).clicked() {
                put = Some(FreeKey::None);
            }
        }
        if changed && !recording {
            let tip = tr!("Restore Default ({key})", key = FreeKey::default().text(&ctx));
            let r = ui.put(restore, |ui: &mut egui::Ui| {
                crate::theme::icon_button(ui, crate::icons::Icon::Refresh, &tip, false, icon)
            });
            if r.on_hover_text(&tip).clicked() {
                put = Some(FreeKey::default());
            }
        }
        if let Some(k) = put {
            d.undo.push(self.prefs.shortcuts.clone());
            self.put_free_key(k);
            d.clash = None;
            d.message = None;
        }
    }

    /// Gives Ignore Snapping the key `k`, saved at once.
    fn put_free_key(&mut self, k: FreeKey) {
        self.put_free_key_unsaved(k);
        self.shortcuts_changed();
    }

    fn put_free_key_unsaved(&mut self, k: FreeKey) {
        if k == FreeKey::default() {
            self.prefs.shortcuts.remove(FreeKey::ID);
        } else {
            self.prefs.shortcuts.insert(FreeKey::ID.into(), k.encode());
        }
    }

    /// Under the table: a key another command has, what went wrong, or how.
    fn keys_bar(&mut self, ui: &mut egui::Ui, d: &mut KeysDialog, all: &[Binding]) {
        let p = crate::theme::pal_ui(ui);
        ui.allocate_ui_with_layout(
            egui::vec2(DIALOG_W, 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                if let Some(c) = d.clash.clone() {
                    let ctx = ui.ctx().clone();
                    ui.label(
                        egui::RichText::new(tr!(
                            "{key} is already used by {command}.",
                            key = key_text(&ctx, c.sc),
                            command = &c.holder_label
                        ))
                        .color(p.warning),
                    );
                    if ui.button(tr("Take It")).clicked() {
                        let find = |t| all.iter().copied().find(|b| b.target == t);
                        d.undo.push(self.prefs.shortcuts.clone());
                        for h in &c.holders {
                            if *h == Target::IgnoreSnapping {
                                self.put_free_key_unsaved(FreeKey::None);
                            } else if let Some(holder) = find(*h) {
                                self.put_shortcut_unsaved(holder, None);
                            }
                        }
                        if c.target == Target::IgnoreSnapping {
                            self.put_free_key_unsaved(FreeKey::Key(c.sc.key));
                        } else if let Some(b) = find(c.target) {
                            self.put_shortcut_unsaved(b, Some(c.sc));
                        }
                        self.shortcuts_changed();
                        d.clash = None;
                    }
                    if ui.button(tr("Leave It")).clicked() {
                        d.clash = None;
                    }
                } else if let Some(m) = &d.message {
                    ui.label(egui::RichText::new(m).color(p.warning));
                } else if d.recording.is_some() || d.recording_free {
                    ui.label(
                        egui::RichText::new(tr("Type the new keys. Escape stops."))
                            .color(p.secondary),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(tr("Click a command's keys to change them."))
                            .color(p.secondary),
                    );
                }
            },
        );
    }
}

/// A menu's heading in Menu Commands, which folds it.
fn keys_group_row(ui: &mut egui::Ui, title: &str, open: bool) -> egui::Response {
    let p = crate::theme::pal_ui(ui);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), egui::Sense::click());
    let chevron = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        egui::Vec2::splat(12.0),
    );
    crate::icons::paint(
        ui.painter(),
        chevron,
        if open {
            crate::icons::Icon::ChevronDown
        } else {
            crate::icons::Icon::ChevronRight
        },
        p.secondary,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 28.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        crate::theme::semibold(13.0),
        p.text,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, open, title)
    });
    resp
}

/// The keys of a command, a button that records new ones.
struct KeyCap<'a> {
    text: &'a str,
    recording: bool,
    enabled: bool,
}

impl egui::Widget for KeyCap<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let p = crate::theme::pal_ui(ui);
        let sense = if self.enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), sense);
        let r = egui::CornerRadius::same(5);
        let (fill, fg) = if self.recording {
            (p.accent, egui::Color32::WHITE)
        } else if !self.enabled {
            (egui::Color32::TRANSPARENT, p.secondary)
        } else {
            (p.control, p.text)
        };
        ui.painter().rect_filled(rect, r, fill);
        if self.enabled && !self.recording {
            ui.painter().rect_stroke(
                rect,
                r,
                egui::Stroke::new(1.0, p.control_border),
                egui::StrokeKind::Inside,
            );
            if resp.hovered() {
                ui.painter().rect_filled(rect, r, p.hover);
            }
        }
        let text = if self.text.is_empty() && !self.recording {
            "—"
        } else {
            self.text
        };
        let color = if self.text.is_empty() && !self.recording {
            p.tertiary
        } else {
            fg
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(12.5),
            color,
        );
        let label = self.text.to_owned();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, self.enabled, &label));
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn binding(a: Action) -> Binding {
        bindings()
            .into_iter()
            .find(|b| b.target == Target::Action(a))
            .unwrap()
    }

    fn harness() -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(None, None),
            );
        h.run_steps(2);
        h
    }

    fn pen_key() -> Sc {
        binding(Action::Tool(Tool::Pen)).default.unwrap()
    }

    #[test]
    fn defaults_are_unique_and_round_trip() {
        let all = bindings();
        let empty = Overrides::new();
        for &b in &all {
            let Some(sc) = b.default else { continue };
            assert_eq!(decode(&encode(sc)), Some(sc));
            assert!(conflicts(&all, b, sc, &empty).is_empty(), "{:?}", b.target);
        }
    }

    #[test]
    fn every_command_is_listed_once_with_or_without_a_key() {
        let all = bindings();
        for (i, b) in all.iter().enumerate() {
            assert!(
                all[..i].iter().all(|o| o.target != b.target),
                "{:?} twice",
                b.target
            );
        }
        // (Duplicate has no key of its own: it can be given one.)
        assert!(binding(Action::Duplicate).default.is_none());
        // The Rotate tool isn't in a menu, and keeps its key.
        let rotate = binding(Action::Tool(Tool::Rotate));
        assert!(rotate.tool());
        assert_eq!(rotate.default.map(encode).as_deref(), Some("Shift+R"));
        // A quarter turn has buttons, no menu row, and can still be given a
        // key, which the window takes (no menu row has it).
        let quarter = binding(Action::RotateLeft);
        assert!(!quarter.tool() && !quarter.menu && quarter.default.is_none());
    }

    #[test]
    fn separate_zoom_preset_keys_cannot_be_reassigned() {
        for key in [Key::Num1, Key::Num2, Key::Num3] {
            for shift in [false, true] {
                assert!(!assignable(Sc {
                    key,
                    cmd: false,
                    shift,
                    alt: false
                }));
            }
        }
    }

    #[test]
    fn remapping_replaces_old_key_and_rejects_conflicts() {
        let mut s = Studio::with_file(None, None);
        let b = binding(Action::Tool(Tool::Pen));
        let old = pen_key();
        let new = Sc { key: Key::J, ..old };
        assert!(
            s.set_shortcut(b, binding(Action::Tool(Tool::Select)).default.unwrap())
                .is_err()
        );
        s.set_shortcut(b, new).unwrap();
        assert_eq!(b.effective(&s.prefs.shortcuts), Some(new));
        assert_eq!(
            load(&serde_json::json!(s.prefs.shortcuts)),
            s.prefs.shortcuts
        );
        let invalid = serde_json::json!({ b.target.id(): "Escape", "Unknown": "J" });
        assert!(load(&invalid).is_empty());
        s.set_shortcut(b, old).unwrap();
        assert!(s.prefs.shortcuts.is_empty());
    }

    #[test]
    fn the_key_that_frees_a_dragged_point_is_kept_when_valid() {
        let id = FreeKey::ID;
        assert_eq!(free_key(&Overrides::new()), FreeKey::Alt, "Alt by default");
        let none = load(&serde_json::json!({ id: "" }));
        assert_eq!(free_key(&none), FreeKey::None);
        let f5 = load(&serde_json::json!({ id: "F5" }));
        assert_eq!(free_key(&f5), FreeKey::Key(Key::F5));
        assert!(load(&serde_json::json!({ id: "Shift" })).is_empty(), "not offered");
        assert!(load(&serde_json::json!({ id: "Escape" })).is_empty(), "not a command's key");
        assert!(load(&serde_json::json!({ id: "Alt" })).is_empty(), "the default isn't stored");
        let control = load(&serde_json::json!({ id: "Control" }));
        assert_eq!(control.is_empty(), !cfg!(target_os = "macos"), "Control on a Mac only");
        // A key a command has stays the command's.
        let pen = pen_key().key.name();
        assert!(load(&serde_json::json!({ id: pen })).is_empty());
    }

    #[test]
    fn a_saved_key_is_kept_when_a_new_default_takes_it() {
        // Shift+K was free in 0.1.25: 0.1.26 gives it to the Paint Bucket.
        let bucket = binding(Action::Tool(Tool::PaintBucket));
        let key = bucket.default.expect("the Paint Bucket has a key");
        let dup = binding(Action::Duplicate);
        let saved = serde_json::json!({ dup.target.id(): encode(key) });
        let o = load(&saved);
        assert_eq!(dup.effective(&o), Some(key), "{o:?}");
        assert_eq!(bucket.effective(&o), None, "the new command goes without");
        assert_eq!(load(&serde_json::json!(o)), o, "and it stays so");
        // Two saved values with one key: only one of them has it.
        let pen = binding(Action::Tool(Tool::Pen));
        let both = serde_json::json!({ dup.target.id(): "F7", pen.target.id(): "F7" });
        let o = load(&both);
        assert_eq!(o.len(), 1, "{o:?}");
        assert_ne!(pen.effective(&o), dup.effective(&o), "{o:?}");
    }

    #[test]
    fn a_key_taken_away_is_kept_and_frees_it() {
        let pen = binding(Action::Tool(Tool::Pen));
        let mut o = Overrides::new();
        o.insert(pen.target.id(), String::new());
        assert_eq!(load(&serde_json::json!(o)), o);
        assert_eq!(pen.effective(&o), None);
        let dup = binding(Action::Duplicate);
        let all = bindings();
        assert!(conflicts(&all, dup, pen_key(), &o).is_empty());
    }

    #[test]
    fn remapping_survives_reopening_preferences() {
        let path =
            std::env::temp_dir().join(format!("zigzag-shortcuts-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut s = Studio::with_file(None, None);
        s.prefs = crate::settings::Prefs::load_from(Some(path.clone()));
        let b = binding(Action::Tool(Tool::Pen));
        let new = Sc {
            key: Key::J,
            ..pen_key()
        };
        s.set_shortcut(b, new).unwrap();
        let loaded = crate::settings::Prefs::load_from(Some(path.clone()));
        assert_eq!(b.effective(&loaded.shortcuts), Some(new));
        s.set_shortcut(b, pen_key()).unwrap();
        assert!(
            crate::settings::Prefs::load_from(Some(path.clone()))
                .shortcuts
                .is_empty()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn edit_menu_opens_the_dialog_and_a_key_is_recorded_without_running() {
        let mut h = harness();
        h.state_mut().run_action(Action::KeyboardShortcuts);
        h.run_steps(3);
        let pen = binding(Action::Tool(Tool::Pen));
        h.state_mut().keys_dialog.as_mut().unwrap().recording = Some(pen.target);
        h.run_steps(1);
        h.key_press(Key::J);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Select, "J ran nothing");
        assert_eq!(pen.effective(&h.state().prefs.shortcuts).unwrap().key, Key::J);
        assert!(h.state().keys_dialog.as_ref().unwrap().recording.is_none());
        h.get_by_label("OK").click();
        h.run_steps(2);
        assert!(h.state().keys_dialog.is_none());
        h.key_press(Key::J);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Pen);
    }

    #[test]
    fn ignore_snapping_is_a_tool_row_and_records_a_held_key() {
        let mut h = harness();
        h.state_mut().prefs.shortcuts.insert(FreeKey::ID.into(), String::new());
        h.state_mut().open_keys_dialog();
        h.run_steps(3);
        h.get_by_label(free_label());
        let record = |h: &mut Harness<'static, Studio>| {
            h.state_mut().keys_dialog.as_mut().unwrap().recording_free = true;
            h.run_steps(1);
        };
        let held = |h: &mut Harness<'static, Studio>, m: egui::Modifiers| {
            record(h);
            h.event(egui::Event::ModifiersChanged(m));
            h.run_steps(2);
            h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            h.run_steps(1);
        };
        let now = |h: &Harness<'static, Studio>| free_key(&h.state().prefs.shortcuts);
        // Shift is the drag's 45°: said, and nothing changes.
        held(&mut h, egui::Modifiers::SHIFT);
        assert_eq!(now(&h), FreeKey::None);
        let d = h.state().keys_dialog.as_ref().unwrap();
        assert!(!d.recording_free && d.message.is_some());
        // Alt is taken, back to the default.
        held(&mut h, egui::Modifiers::ALT);
        assert_eq!(now(&h), FreeKey::Alt);
        assert!(!h.state().prefs.shortcuts.contains_key(FreeKey::ID));
        // A key no command has, pressed on its own, runs nothing.
        record(&mut h);
        h.key_press(Key::F5);
        h.run_steps(2);
        assert_eq!(now(&h), FreeKey::Key(Key::F5));
        assert_eq!(h.state().ws.tool, Tool::Select);
        // The Pen's key: asked, and taken from it.
        record(&mut h);
        h.key_press(pen_key().key);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Select, "the Pen didn't run");
        assert_eq!(now(&h), FreeKey::Key(Key::F5), "not yet");
        h.get_by_label("Take It").click();
        h.run_steps(2);
        assert_eq!(now(&h), FreeKey::Key(pen_key().key));
        let pen = binding(Action::Tool(Tool::Pen));
        assert_eq!(pen.effective(&h.state().prefs.shortcuts), None);
        // Giving the Pen its key back asks too, and takes it from here.
        h.state_mut().keys_dialog.as_mut().unwrap().recording = Some(pen.target);
        h.run_steps(1);
        h.key_press(pen_key().key);
        h.run_steps(2);
        h.get_by_label("Take It").click();
        h.run_steps(2);
        assert_eq!(pen.effective(&h.state().prefs.shortcuts), Some(pen_key()));
        assert_eq!(now(&h), FreeKey::None);
        // Escape stops recording and leaves the dialog open.
        record(&mut h);
        h.key_press(Key::Escape);
        h.run_steps(2);
        let d = h.state().keys_dialog.as_ref().expect("still open");
        assert!(!d.recording_free);
        // Undo goes back a step at a time.
        h.get_by_label("Undo").click();
        h.run_steps(2);
        assert_eq!(now(&h), FreeKey::Key(pen_key().key));
    }

    #[test]
    fn a_taken_key_asks_and_take_it_moves_it() {
        let mut h = harness();
        h.state_mut().open_keys_dialog();
        h.run_steps(2);
        let dup = binding(Action::Duplicate);
        let pen = binding(Action::Tool(Tool::Pen));
        h.state_mut().keys_dialog.as_mut().unwrap().recording = Some(dup.target);
        h.run_steps(1);
        h.key_press(Key::P);
        h.run_steps(2);
        assert_eq!(dup.effective(&h.state().prefs.shortcuts), None, "asked first");
        h.get_by_label("Take It").click();
        h.run_steps(2);
        let o = &h.state().prefs.shortcuts;
        assert_eq!(dup.effective(o), Some(pen_key()));
        assert_eq!(pen.effective(o), None);
        h.get_by_label("Undo").click();
        h.run_steps(2);
        assert!(h.state().prefs.shortcuts.is_empty());
    }

    #[test]
    fn cancel_puts_back_what_the_dialog_changed() {
        let mut h = harness();
        let pen = binding(Action::Tool(Tool::Pen));
        h.state_mut().open_keys_dialog();
        h.run_steps(2);
        h.state_mut().keys_dialog.as_mut().unwrap().recording = Some(pen.target);
        h.run_steps(1);
        h.key_press(Key::J);
        h.run_steps(2);
        assert!(!h.state().prefs.shortcuts.is_empty());
        h.get_by_label("Cancel").click();
        h.run_steps(2);
        assert!(h.state().keys_dialog.is_none());
        assert!(h.state().prefs.shortcuts.is_empty());
        h.key_press(Key::P);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Pen);
    }

    #[test]
    fn remapped_tool_is_dispatched_and_old_key_is_free() {
        let mut h = harness();
        let b = binding(Action::Tool(Tool::Pen));
        h.state_mut()
            .set_shortcut(
                b,
                Sc {
                    key: Key::J,
                    ..pen_key()
                },
            )
            .unwrap();
        h.key_press(Key::P);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Select);
        h.key_press(Key::J);
        h.run_steps(2);
        assert_eq!(h.state().ws.tool, Tool::Pen);
    }
}
