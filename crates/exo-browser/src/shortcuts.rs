//! Keyboard settings. Keep the proposed key inside the dialog until Save.
//! Capturing a browser action must never also run it.

use exo_kit::{
    Btn, FG, Ground, ListRow, Material, SPACE_8, SPACE_12, SPACE_16, fg_secondary, type_body,
    type_dialog_title, type_title,
};
use rune::{El, Key, KeyEvent, Tx, col, el, row, text};

use crate::keys::{Bindings, COMMANDS, Chord, Shortcut};
use crate::model::{MenuKind, Panel, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Record(Shortcut, Attempt),
    ResetAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt { Waiting, Unsupported, Pressed(Chord), Default }

fn shortcut_name(key: &str) -> &str {
    if key.is_empty() { "Unassigned" } else { key }
}

impl Edit {
    fn proposed(self, current: &Bindings) -> Result<Bindings, String> {
        let mut next = current.clone();
        match self {
            Edit::Record(action, Attempt::Pressed(key)) => next.set(action, Some(key))?,
            Edit::Record(action, Attempt::Default) => next.set(action, None)?,
            Edit::Record(_, _) => return Err("Use Ctrl with a letter, Ctrl+Shift with a letter, or a function key.".into()),
            Edit::ResetAll => next = Bindings::default(),
        }
        Ok(next)
    }
}

impl State {
    fn edit_shortcut(&mut self, edit: Edit, tx: &mut Tx) {
        if self.panel != Some(Panel::Shortcuts) { return }
        tx.blur();
        self.open_menu(MenuKind::Shortcut(edit), None);
    }

    fn close_shortcut(&mut self) {
        if matches!(self.menu.as_ref().map(|m| m.kind), Some(MenuKind::Shortcut(_))) {
            self.close_menu();
            if self.panel == Some(Panel::Shortcuts) { self.focus_key = Some("panel-find"); }
        }
    }

    fn save_shortcut(&mut self, edit: Edit) {
        if self.panel != Some(Panel::Shortcuts) || self.menu.as_ref().map(|m| m.kind) != Some(MenuKind::Shortcut(edit)) { return }
        let Ok(shortcuts) = edit.proposed(&self.settings.shortcuts) else { return };
        self.close_shortcut();
        if shortcuts != self.settings.shortcuts {
            self.set_settings(crate::settings::Settings { shortcuts, ..self.settings.clone() });
            self.invalidate_palette();
        }
    }

    pub fn shortcut_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(MenuKind::Shortcut(edit)) = self.menu.as_ref().map(|m| m.kind) else { return false };
        if self.panel != Some(Panel::Shortcuts) { self.close_shortcut(); return false }
        // The emergency stop always works, even while recording.
        if !self.agents.runs.is_empty() && self.settings.shortcuts.rune_key(ev) == Some(Shortcut::StopAgents) {
            self.stop_agent_runs();
            return true;
        }
        if ev.key == Key::Escape { self.close_shortcut(); return true }
        if !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt {
            if ev.key == Key::Tab { return false }
            let button = matches!(tx.focused(), Some("key-default" | "key-cancel" | "key-save"));
            if button && matches!(&ev.key, Key::Text(t) if t == " ") { return false }
            if ev.key == Key::Enter {
                match tx.focused() {
                    Some("key-default" | "key-cancel") => return false,
                    _ => { self.save_shortcut(edit); return true }
                }
            }
        }
        if matches!(ev.key, Key::Modifier { .. }) { return true }
        if let Edit::Record(action, _) = edit {
            let attempt = Chord::read(ev).map_or(Attempt::Unsupported, Attempt::Pressed);
            self.try_shortcut(Edit::Record(action, attempt), tx);
        }
        true
    }

    fn try_shortcut(&mut self, edit: Edit, tx: &mut Tx) {
        if let Some(menu) = &mut self.menu {
            menu.kind = MenuKind::Shortcut(edit);
            if edit.proposed(&self.settings.shortcuts).is_ok_and(|k| k != self.settings.shortcuts) {
                tx.focus("key-save", false);
            } else {
                tx.blur();
            }
        }
    }
}

pub fn reset_button(s: &State) -> El {
    Btn::quiet("keys-reset-all", "Reset all").compact().disabled(s.settings.shortcuts.is_default())
        .on_press_tx(|s: &mut State, tx| s.edit_shortcut(Edit::ResetAll, tx))
}

pub fn list(s: &State) -> El {
    let mut sheet = crate::panels::Sheet::new(&s.find.text);
    let keys = &s.settings.shortcuts;
    use Shortcut::*;
    let group = |a: Shortcut| match a {
        _ if !a.editable() => "Fixed shortcuts",
        NewTab | NewPrivateTab | ReopenClosed | NewSpace | CloseTab | NextTab | PrevTab | TogglePin | Duplicate => "Tabs and spaces",
        SwitchTab | Commands | FocusAddress | History | Bookmarks | Downloads | Bookmark => "Search and library",
        Quiet | FoldSidebar | FullScreen | Reader | FloatVideo | HideElement => "Window and page",
        _ => "Settings and tools",
    };
    for section in ["Tabs and spaces", "Search and library", "Window and page", "Settings and tools", "Fixed shortcuts"] {
        sheet.section(section);
        for &(action, name, default) in COMMANDS {
            if group(action) != section { continue }
            let hint = keys.hint(action);
            let label = shortcut_name(&hint);
            let mut item = ListRow::compact_row(name).key(format!("shortcut-{action:?}")).truncate();
            if keys.changed(action) { item = item.detail(Some(format!("Default: {}", shortcut_name(default)))); }
            let row = if action.editable() {
                let cap = el().h(28.0).px(SPACE_12).center().radius(exo_kit::RADIUS_PILL)
                    .motion(exo_kit::MOTION_FAST).fill(exo_kit::hover_fill()).label(label.to_string())
                    .child(text(if hint.is_empty() { "Assign".into() } else { hint.to_string() })
                        .font(exo_kit::type_label()).color(FG));
                item.value(cap).on_press_tx(move |s: &mut State, tx| s.edit_shortcut(Edit::Record(action, Attempt::Waiting), tx))
            } else {
                item.value(text(label.to_string()).font(type_body()).color(fg_secondary())).build()
            };
            sheet.add(&format!("{name} {label} {default}"), row);
        }
    }
    for (name, hint) in [
        ("New tab", "Ctrl+N"), ("Focus address", "F6"), ("Reload page", "F5"),
        ("Select a tab by position", "Ctrl+1–8"), ("Select the last tab", "Ctrl+9"),
        ("Keep a link preview", "Ctrl+Enter"), ("Dismiss a link preview", "Esc"),
    ] {
        sheet.add(&format!("{name} {hint}"), ListRow::compact_row(name).key(format!("fixed-{hint}")).truncate()
            .value(text(hint).font(type_body()).color(fg_secondary())).build());
    }
    sheet.done()
}

pub fn dialog(s: &State, edit: Edit) -> El {
    let current = &s.settings.shortcuts;
    let proposed = edit.proposed(current);
    let mut card = col().key("shortcut-dialog").w_full().max_w(448.0).padding(20.0).gap(SPACE_16)
        .hit().role("dialog").label("Keyboard shortcuts")
        .modal_tx(true, |s: &mut State, _| s.close_shortcut());
    let mut buttons = row().w_full().gap(SPACE_8).center_y();
    let save = match edit {
        Edit::ResetAll => {
            card = card.child(text("Reset all shortcuts?").font(type_dialog_title()).color(FG))
                .child(text("Your custom shortcuts will be replaced with the defaults.").font(type_body()).color(fg_secondary()));
            "Reset all"
        }
        Edit::Record(action, attempt) => {
            let hint = current.hint(action);
            let display = match attempt {
                Attempt::Waiting | Attempt::Unsupported => "Press a shortcut".to_string(),
                Attempt::Pressed(chord) => chord.label(),
                Attempt::Default => shortcut_name(action.default_hint()).to_string(),
            };
            let line = match &proposed {
                Err(message) => message.clone(),
                Ok(keys) if keys == current => "Already assigned to this command.".into(),
                _ => format!("Current: {}", shortcut_name(&hint)),
            };
            let ink = if proposed.is_err() && attempt != Attempt::Waiting { exo_kit::warn() } else { fg_secondary() };
            card = card.child(row().w_full().gap(SPACE_12).center_y()
                    .child(exo_kit::icon_keyboard(20.0, FG))
                    .child(text(action.name()).font(type_dialog_title()).color(FG)))
                .child(el().w_full().h(64.0).radius(12.0).fill(exo_kit::placeholder_fill()).center()
                    .child(text(display).font(type_title()).color(FG)))
                .child(text(line).font(type_body()).color(ink));
            if current.changed(action) {
                buttons = buttons.child(Btn::plain("key-default", "Use default").compact().on_press_tx(move |s: &mut State, tx| {
                    if s.menu.as_ref().is_some_and(|menu| menu.kind == MenuKind::Shortcut(edit)) {
                        s.try_shortcut(Edit::Record(action, Attempt::Default), tx);
                    }
                }));
            }
            "Save"
        }
    };
    let buttons = buttons.child(el().grow(1.0))
        .child(Btn::quiet("key-cancel", "Cancel").compact().on_press(State::close_shortcut))
        .child(Btn::primary("key-save", save).compact().disabled(!proposed.is_ok_and(|v| v != *current))
            .on_press(move |s: &mut State| s.save_shortcut(edit)));
    let glass = exo_kit::material(exo_kit::apply_sheet_motion(card.child(buttons)), Material::Dialog, Ground::Art);
    col().key("shortcut-host").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center().px(20.0).transition(exo_kit::glass_host_transition()).motion_intent(rune::MotionIntent::CUT)
        .child(exo_kit::scrim_layer("shortcut-dim", 0.0)).child(glass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_stay_local_until_accepted_and_reset_checks_for_a_new_owner() {
        let original = Bindings::default();
        let event = KeyEvent { key: Key::Function(8), mods: rune::Mods::NONE };
        let proposed = Edit::Record(Shortcut::Downloads, Attempt::Pressed(Chord::read(&event).unwrap()));
        let mut changed = proposed.proposed(&original).unwrap();
        assert_eq!(changed.hint(Shortcut::Downloads), "F8");
        assert!(original.is_default());
        let reset = Edit::Record(Shortcut::Downloads, Attempt::Default);
        assert_eq!(reset.proposed(&changed).unwrap(), original);
        let ctrl_j = KeyEvent { key: Key::Command('j'), mods: rune::Mods::CTRL };
        changed.set(Shortcut::History, Chord::read(&ctrl_j)).unwrap();
        assert!(reset.proposed(&changed).unwrap_err().contains("History"));
        assert_eq!(Edit::ResetAll.proposed(&changed).unwrap(), original);
        assert!(Edit::Record(Shortcut::History, Attempt::Unsupported).proposed(&changed).is_err());
        assert!(Edit::Record(Shortcut::History, Attempt::Waiting).proposed(&changed).is_err());
    }

    #[test]
    fn switching_to_a_page_drops_the_recorder_and_its_stale_save() {
        let mut s = State::from_session(None, Default::default());
        s.open_panel(Panel::Shortcuts);
        let edit = Edit::Record(Shortcut::NewTab, Attempt::Waiting);
        s.open_menu(MenuKind::Shortcut(edit), None);
        s.cover_pages();
        assert!(s.pages_covered);
        s.open_tab("https://example.test/", false);
        assert!(s.menu.is_none() && s.panel.is_none() && !s.pages_covered);
        s.save_shortcut(edit);
        assert!(s.settings.shortcuts.is_default());
    }
}
