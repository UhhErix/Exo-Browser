use crate::button::{BtnKind, IconBtn, hover_mark_in};
use crate::components::{hover_mark_anim, selection_pill};
use crate::icons::{icon_close, icon_search};
use crate::material::{Ground, Material, material};
use crate::tokens::*;
use rune::{Color, Cursor, El, Shadow, TextEdit, Tx, el, row, text, text_input};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchSize {
    Standard,
    Compact,
}

impl SwitchSize {
    pub const fn track_size(self) -> (f32, f32) {
        match self {
            Self::Standard => (SWITCH_W, SWITCH_H),
            Self::Compact => (38.0, 22.0),
        }
    }

    pub const fn knob_size(self) -> f32 {
        match self {
            Self::Standard => SWITCH_KNOB,
            Self::Compact => 16.0,
        }
    }
}

pub struct Switch {
    key: String,
    label: String,
    on: bool,
    size: SwitchSize,
    disabled: bool,
    ground: Ground,
}

impl Switch {
    pub fn new(key: impl Into<String>, label: impl Into<String>, on: bool) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            on,
            size: SwitchSize::Standard,
            disabled: false,
            ground: Ground::current(),
        }
    }

    pub fn size(mut self, size: SwitchSize) -> Self {
        self.size = size;
        self
    }

    pub fn compact(self) -> Self {
        self.size(SwitchSize::Compact)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn build(self) -> El {
        let interactive = !self.disabled;
        let (w, h) = self.size.track_size();
        let k = self.size.knob_size();
        let inset = (h - k) * 0.5;
        let over_art = self.ground.is_art();
        let knob = el()
            .size(k, k)
            .scale(if self.on {
                1.0
            } else {
                SWITCH_KNOB_OFF / SWITCH_KNOB
            })
            .radius(RADIUS_PILL)
            .fill(if self.on {
                switch_on_knob()
            } else {
                switch_off_knob()
            })
            .absolute(if self.on { w - k - inset } else { inset }, inset)
            .motion(MOTION_STANDARD);
        let mut track = el()
            .size(w, h)
            .radius(RADIUS_PILL)
            .fill(if self.on { FG } else { BG })
            .motion(MOTION_STANDARD)
            .child(knob);
        if !self.on {
            track = track.box_shadow(rune::Shadow {
                spread: SWITCH_OFF_RING,
                color: switch_off_fill(),
                inset: true,
                ..rune::Shadow::default()
            });
        }
        if over_art {
            track = track.box_shadow(knob_shadow());
        }
        if interactive {
            track = crate::focus::focus_rings(track, RADIUS_PILL);
        }
        let mut node = el()
            .key(self.key)
            .role("switch")
            .label(self.label)
            .checked(self.on)
            .size(w, h.max(24.0))
            .center_y()
            .hit()
            .disabled(self.disabled)
            .focusable(interactive)
            .cursor(if interactive {
                Cursor::Pointer
            } else {
                Cursor::NotAllowed
            })
            .child(track);
        if interactive {
            node = node.press_on_down();
        } else {
            node = node.opacity(DISABLED_ALPHA);
        }
        node
    }

    pub fn on_press<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> El {
        let interactive = !self.disabled;
        let node = self.build();
        if interactive { node.on_press(f) } else { node }
    }

    pub fn on_press_tx<S: 'static>(self, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        let interactive = !self.disabled;
        let node = self.build();
        if interactive { node.on_press(f) } else { node }
    }
}

pub fn switch_pill(key: &'static str, label: &'static str, on: bool) -> El {
    Switch::new(key, label, on).build()
}

pub fn switch_pill_keyed(key: impl Into<String>, label: impl Into<String>, on: bool) -> El {
    Switch::new(key, label, on).build()
}

pub trait IdlePlaceholder {
    fn placeholder_when_idle(self, edit: &TextEdit, words: impl Into<String>, ink: Color) -> El;
}

impl IdlePlaceholder for El {
    fn placeholder_when_idle(self, edit: &TextEdit, words: impl Into<String>, ink: Color) -> El {
        if edit.focused && edit.text.is_empty() {
            self
        } else {
            self.placeholder(words, ink)
        }
    }
}

pub struct TextField<'a> {
    key: String,
    edit: &'a TextEdit,
    label: String,
    placeholder: Option<String>,
    width: Option<f32>,
    height: f32,
    pill: bool,
    keep_hint: bool,
    disabled: bool,
    autofocus: bool,
}

impl<'a> TextField<'a> {
    pub fn new(key: impl Into<String>, edit: &'a TextEdit, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            edit,
            label: label.into(),
            placeholder: None,
            width: None,
            height: CONTROL_H,
            pill: false,
            keep_hint: false,
            disabled: false,
            autofocus: false,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn hint_while_focused(mut self) -> Self {
        self.keep_hint = true;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn pill(mut self) -> Self {
        self.pill = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    fn base_input(&self) -> El {
        let placeholder = self
            .placeholder
            .clone()
            .unwrap_or_else(|| self.label.clone());
        let ink = if self.disabled { fg_tertiary() } else { FG };
        let input = text_input(self.edit, type_body())
            .key(self.key.clone())
            .label(self.label.clone())
            .grow(1.0)
            .min_w(0.0)
            .single_line()
            .disabled(self.disabled)
            .color(ink);
        let input = if self.keep_hint {
            input.placeholder(placeholder, fg_tertiary())
        } else {
            input.placeholder_when_idle(self.edit, placeholder, fg_tertiary())
        };
        if self.autofocus && !self.disabled {
            input.autofocus()
        } else {
            input
        }
    }

    fn assemble(self, input: El, whole_box: impl Fn(El) -> El) -> El {
        let focused = self.edit.focused && !self.disabled;
        let line_color = if focused { FG.alpha(0.36) } else { hairline() };
        let frame = match self.width {
            Some(w) => row().w(w),
            None => row().w_full(),
        };
        if self.pill {
            let bar = row()
                .min_h(self.height)
                .px(FIELD_PAD_X)
                .center_y()
                .radius(RADIUS_PILL)
                .fill(BG)
                .box_shadow(Shadow {
                    spread: 1.0,
                    color: line_color,
                    inset: true,
                    ..Shadow::default()
                })
                .cursor(if self.disabled {
                    Cursor::NotAllowed
                } else {
                    Cursor::Text
                })
                .child(input);
            crate::focus::focus_within_rings(frame, whole_box(bar), RADIUS_PILL)
        } else {
            let border_color = if focused {
                FG.alpha(0.36)
            } else {
                hairline_strong()
            };
            let bar = row()
                .min_h(self.height)
                .px(FIELD_PAD_X)
                .py(FIELD_PAD_Y)
                .center_y()
                .radius(RADIUS_FIELD)
                .fill(BG)
                .box_shadow(Shadow {
                    spread: 1.0,
                    color: border_color,
                    inset: true,
                    ..Shadow::default()
                })
                .cursor(if self.disabled {
                    Cursor::NotAllowed
                } else {
                    Cursor::Text
                })
                .child(input);
            crate::focus::focus_within_rings(frame, whole_box(bar), RADIUS_FIELD)
        }
    }

    fn whole_box<S: 'static>(&self) -> impl Fn(El) -> El + use<S> {
        let (key, disabled) = (self.key.clone(), self.disabled);
        move |bar| {
            if disabled {
                bar
            } else {
                press_focuses::<S>(bar, key.clone())
            }
        }
    }

    pub fn build(self) -> El {
        let input = self.base_input();
        self.assemble(input, |bar| bar)
    }

    pub fn on_edit<S: 'static, F>(self, access: F) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
    {
        let input = self.base_input().on_edit(access);
        let whole_box = self.whole_box::<S>();
        self.assemble(input, whole_box)
    }

    pub fn on_edit_with_key<S: 'static, F, K>(self, access: F, on_key: K) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
        K: Fn(&mut S, &rune::KeyEvent, &mut Tx) -> bool + 'static,
    {
        let input = self.base_input().on_edit(access).on_input_key(on_key);
        let whole_box = self.whole_box::<S>();
        self.assemble(input, whole_box)
    }
}

pub fn text_field(input: El) -> El {
    text_field_on(input, Ground::current())
}

pub fn text_field_on(input: El, _ground: Ground) -> El {
    crate::focus::focus_within_rings(row().w_full(), text_field_box(input), RADIUS_FIELD)
}

/// [`text_field`] whose whole box is the field: a press on the box that is not on the text puts
/// the caret in the input keyed `key`.
pub fn text_field_for<S: 'static>(key: impl Into<String>, input: El) -> El {
    crate::focus::focus_within_rings(
        row().w_full(),
        press_focuses::<S>(text_field_box(input), key),
        RADIUS_FIELD,
    )
}

/// A press on `shell` that is not on a control inside it focuses the field keyed `key`: the box
/// drawn around a text field is the field to whoever clicks it. The box does not become a button
/// or a Tab stop.
pub fn press_focuses<S: 'static>(shell: El, key: impl Into<String>) -> El {
    let key = key.into();
    shell
        .hit()
        .on_background_press(move |_: &mut S, tx: &mut Tx| tx.focus(key.clone(), false))
}

fn text_field_box(input: El) -> El {
    row()
        .min_h(CONTROL_H)
        .px(FIELD_PAD_X)
        .py(FIELD_PAD_Y)
        .center_y()
        .radius(RADIUS_FIELD)
        .fill(TRANSPARENT)
        .box_shadow(Shadow {
            spread: 1.0,
            color: hairline_strong(),
            inset: true,
            ..Shadow::default()
        })
        .cursor(Cursor::Text)
        .child(input.grow(1.0).color(FG))
}

pub struct SearchField<'a> {
    key: String,
    clear_key: Option<String>,
    edit: &'a TextEdit,
    label: String,
    placeholder: Option<String>,
    clear_label: String,
    input_style: rune::TextStyle,
    keep_hint: bool,
    width: Option<f32>,
    height: f32,
    ground: Ground,
    material: Material,
    autofocus: bool,
}

impl<'a> SearchField<'a> {
    pub fn new(key: impl Into<String>, edit: &'a TextEdit, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            clear_key: None,
            edit,
            label: label.into(),
            placeholder: None,
            clear_label: "Clear search".into(),
            input_style: rune::TextStyle {
                weight: 500.0,
                ..type_control()
            },
            keep_hint: false,
            width: None,
            height: CONTROL_H,
            ground: Ground::current(),
            material: Material::Control,
            autofocus: false,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    pub fn clear_key(mut self, key: impl Into<String>) -> Self {
        self.clear_key = Some(key.into());
        self
    }

    /// A search that opens focused still needs to say what it searches.
    pub fn hint_while_focused(mut self) -> Self {
        self.keep_hint = true;
        self
    }

    pub fn input_style(mut self, style: rune::TextStyle) -> Self {
        self.input_style = style;
        self
    }

    pub fn clear_label(mut self, label: impl Into<String>) -> Self {
        self.clear_label = label.into();
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn on_art(self, over_art: bool) -> Self {
        self.ground(Ground::from_media(over_art))
    }

    pub fn glass(mut self) -> Self {
        self.material = Material::Bar;
        self
    }

    fn assemble(self, input: El, clear_btn: Option<El>, whole_box: impl Fn(El) -> El) -> El {
        let has_clear = clear_btn.is_some();
        let mut bar = whole_box(
            row()
                .h(self.height)
                .pl(FIELD_PAD_X)
                .pr(if has_clear { SPACE_4 } else { FIELD_PAD_X })
                .gap(INLINE_GAP)
                .center_y()
                .hit()
                .cursor(Cursor::Text),
        );
        let tall_search = self.height >= 42.0;
        let search_icon = icon_search(
            if tall_search { 20.0 } else { 16.0 },
            if tall_search {
                FG
            } else {
                self.ground.muted_ink()
            },
        );
        bar = if self.material == Material::Bar {
            if crate::glass::liquid() && matches!(self.ground, Ground::Art | Ground::Glass) {
                crate::glass::rounded_surface(bar.radius(RADIUS_PILL), false)
            } else {
                material(bar, Material::Bar, self.ground)
            }
        } else if self.ground == Ground::Glass && crate::glass::liquid() {
            bar.radius(RADIUS_PILL).fill(self.ground.control_fill())
        } else {
            bar.radius(RADIUS_PILL).fill(BG).box_shadow(Shadow {
                spread: 1.0,
                color: hairline_strong(),
                inset: true,
                ..Shadow::default()
            })
        };
        bar = bar.child(search_icon).child(input);
        if let Some(btn) = clear_btn {
            bar = bar.child(btn);
        }
        let frame = match self.width {
            Some(w) => row().w(w),
            None => row().w_full(),
        };
        crate::focus::focus_within_rings(frame, bar, RADIUS_PILL)
    }

    fn base_input(&self) -> El {
        let placeholder = self
            .placeholder
            .clone()
            .unwrap_or_else(|| self.label.clone());
        let field = text_input(self.edit, self.input_style)
            .key(self.key.clone())
            .label(self.label.clone())
            .grow(1.0)
            .min_w(0.0)
            .single_line()
            .color(FG);
        let input = if self.keep_hint {
            field.placeholder(placeholder, self.ground.muted_ink())
        } else {
            field.placeholder_when_idle(self.edit, placeholder, self.ground.muted_ink())
        };
        if self.autofocus {
            input.autofocus()
        } else {
            input
        }
    }

    fn whole_box<S: 'static>(&self) -> impl Fn(El) -> El + use<S> {
        let key = self.key.clone();
        move |bar| press_focuses::<S>(bar, key.clone())
    }

    fn clear_key_name(&self) -> String {
        self.clear_key
            .clone()
            .unwrap_or_else(|| format!("{}-clear", self.key))
    }

    fn clear_button(&self) -> Option<IconBtn> {
        (!self.edit.text.trim().is_empty()).then(|| {
            IconBtn::new(
                BtnKind::Plain,
                self.clear_key_name(),
                self.clear_label.clone(),
                icon_close(16.0, self.ground.muted_ink()),
            )
            .size_px(28.0)
        })
    }

    pub fn on_submit<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> SearchFieldSubmit<'a, S> {
        self.on_submit_tx(move |s: &mut S, _| f(s))
    }

    pub fn on_submit_tx<S: 'static>(
        self,
        f: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> SearchFieldSubmit<'a, S> {
        SearchFieldSubmit {
            field: self,
            on_submit: Rc::new(f),
        }
    }

    pub fn build(self) -> El {
        let input = self.base_input();
        let clear = self.clear_button().map(IconBtn::build);
        self.assemble(input, clear, |bar| bar)
    }

    pub fn on_edit<S: 'static, F>(self, access: F) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
    {
        self.on_edit_with_clear(access, move |s: &mut S| {
            let e = access(s);
            e.text.clear();
            e.sync_invariants();
        })
    }

    pub fn on_edit_with_clear<S: 'static, F, C>(self, access: F, on_clear: C) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
        C: Fn(&mut S) + 'static,
    {
        let input = self.base_input().on_edit(access);
        let clear = self.clear_button().map(|b| b.on_press(on_clear));
        let whole_box = self.whole_box::<S>();
        self.assemble(input, clear, whole_box)
    }

    pub fn on_edit_with_key<S: 'static, F, K>(self, access: F, on_key: K) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
        K: Fn(&mut S, &rune::KeyEvent, &mut Tx) -> bool + 'static,
    {
        let input = self.base_input().on_edit(access).on_input_key(on_key);
        let clear = self.clear_button().map(|b| {
            b.on_press(move |s: &mut S| {
                let e = access(s);
                e.text.clear();
                e.sync_invariants();
            })
        });
        let whole_box = self.whole_box::<S>();
        self.assemble(input, clear, whole_box)
    }

    /// A compact idle presentation for a longer editable value. The same
    /// text input owns focus, selection, clipboard and accessibility in
    /// both states. Pass `None` while editing.
    pub fn on_edit_with_summary<S: 'static, F, K>(
        self,
        summary: Option<El>,
        access: F,
        on_key: K,
    ) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
        K: Fn(&mut S, &rune::KeyEvent, &mut Tx) -> bool + 'static,
    {
        let input = self.base_input().on_edit(access).on_input_key(on_key);
        let slot = row().grow(1.0).min_w(0.0).center_y();
        let slot = if let Some(summary) = summary {
            let key = self.key.clone();
            // A position in the summary has no corresponding caret offset.
            // The first press focuses the editor; subsequent presses edit.
            slot.child(input.color(TRANSPARENT).caret(TRANSPARENT, TRANSPARENT))
                .child(
                    summary
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .transition(rune::Transition::none())
                        .hit()
                        .cursor(Cursor::Text)
                        .press_on_down()
                        .on_press(move |_: &mut S, tx: &mut Tx| tx.focus(key.clone(), false))
                        .focusable(false)
                        .a11y_hidden(),
                )
        } else {
            slot.child(input)
        };
        let clear = self.clear_button().map(|b| {
            let key = self.key.clone();
            b.on_press_tx(move |s: &mut S, tx| {
                let e = access(s);
                e.text.clear();
                e.sync_invariants();
                tx.focus(key.clone(), false);
            })
        });
        let whole_box = self.whole_box::<S>();
        self.assemble(slot, clear, whole_box)
    }
}

pub type SearchSubmitCb<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

pub struct SearchFieldSubmit<'a, S: 'static> {
    field: SearchField<'a>,
    on_submit: SearchSubmitCb<S>,
}

impl<'a, S: 'static> SearchFieldSubmit<'a, S> {
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.field = self.field.placeholder(placeholder);
        self
    }

    pub fn clear_key(mut self, key: impl Into<String>) -> Self {
        self.field = self.field.clear_key(key);
        self
    }

    pub fn clear_label(mut self, label: impl Into<String>) -> Self {
        self.field = self.field.clear_label(label);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.field = self.field.width(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.field = self.field.height(height);
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.field = self.field.ground(ground);
        self
    }

    pub fn on_art(mut self, over_art: bool) -> Self {
        self.field = self.field.on_art(over_art);
        self
    }

    pub fn glass(mut self) -> Self {
        self.field = self.field.glass();
        self
    }

    pub fn build(self) -> El {
        let submit = self.on_submit;
        let input = self
            .field
            .base_input()
            .on_submit(move |s: &mut S, tx| submit(s, tx));
        let clear = self.field.clear_button().map(IconBtn::build);
        let whole_box = self.field.whole_box::<S>();
        self.field.assemble(input, clear, whole_box)
    }

    pub fn on_edit<F>(self, access: F) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
    {
        self.on_edit_with_clear(access, move |s: &mut S| {
            let e = access(s);
            e.text.clear();
            e.sync_invariants();
        })
    }

    pub fn on_edit_with_clear<F, C>(self, access: F, on_clear: C) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
        C: Fn(&mut S) + 'static,
    {
        let submit = self.on_submit;
        let input = self
            .field
            .base_input()
            .on_edit(access)
            .on_submit(move |s: &mut S, tx| submit(s, tx));
        let clear = self.field.clear_button().map(|b| b.on_press(on_clear));
        let whole_box = self.field.whole_box::<S>();
        self.field.assemble(input, clear, whole_box)
    }

    /// Report text changes from typing, paste, input methods and the clear button alike.
    pub fn on_edit_with_change<F, C>(self, access: F, changed: C) -> El
    where
        F: for<'b> Fn(&'b mut S) -> &'b mut TextEdit + Copy + 'static,
        C: Fn(&mut S, &mut Tx) + Copy + 'static,
    {
        let submit = self.on_submit;
        let input = self
            .field
            .base_input()
            .on_edit(access)
            .on_input_change(changed)
            .on_submit(move |s: &mut S, tx| submit(s, tx));
        let clear = self.field.clear_button().map(|b| {
            b.on_press_tx(move |s: &mut S, tx| {
                let edit = access(s);
                edit.text.clear();
                edit.sync_invariants();
                changed(s, tx);
            })
        });
        let whole_box = self.field.whole_box::<S>();
        self.field.assemble(input, clear, whole_box)
    }
}

pub fn search_field<'a>(
    key: impl Into<String>,
    edit: &'a TextEdit,
    label: impl Into<String>,
) -> SearchField<'a> {
    SearchField::new(key, edit, label)
}

pub type PickCb<S> = Rc<dyn Fn(&mut S, &str, &mut Tx)>;

pub struct Segmented<S: 'static> {
    key: String,
    label: String,
    options: Vec<(String, String)>,
    names: Vec<(String, String)>,
    selected: String,
    ground: Ground,
    disabled: bool,
    on_pick: PickCb<S>,
}

impl<S: 'static> Segmented<S> {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        selected: impl Into<String>,
        on_pick: impl Fn(&mut S, &str, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            options: Vec::new(),
            names: Vec::new(),
            selected: selected.into(),
            ground: Ground::current(),
            disabled: false,
            on_pick: Rc::new(on_pick),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn option(mut self, value: impl Into<String>, label: impl Into<String>) -> Self {
        self.options.push((value.into(), label.into()));
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn option_named(
        mut self,
        value: impl Into<String>,
        label: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        let value = value.into();
        self.names.push((value.clone(), name.into()));
        self.options.push((value, label.into()));
        self
    }

    pub fn build(self) -> El {
        self.group(false)
    }

    pub fn build_wrapped(self) -> El {
        self.group(true)
    }

    fn group(self, wrap: bool) -> El {
        let key = self.key;
        let disabled = self.disabled;
        let names = self.names;
        let (enter, exit) = hover_mark_anim();
        let pill_id = format!("{key}-pill");
        let segments = self.options.into_iter().map(|(value, label)| {
            let on = value == self.selected;
            let pick = Rc::clone(&self.on_pick);
            let picked = value.clone();
            let mut seg = row()
                .key(format!("{key}-{value}"))
                .role("radio")
                .label(
                    names
                        .iter()
                        .find(|(v, _)| *v == value)
                        .map_or_else(|| label.clone(), |(_, name)| name.clone()),
                )
                .checked(on)
                .focus_selected(on)
                .h(CONTROL_H - 2.0 * SEGMENT_PAD)
                .px(CONTROL_PAD_X_COMPACT)
                .center_y()
                .radius(RADIUS_PILL)
                .hit()
                .disabled(disabled)
                .focusable(!disabled)
                .cursor(if disabled {
                    Cursor::NotAllowed
                } else {
                    Cursor::Pointer
                })
                .motion(MOTION_FAST);
            if on && !disabled {
                seg = seg.child(selection_pill(
                    el().key(format!("{key}-pill-bg"))
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .radius(RADIUS_PILL)
                        .fill(selected_pill())
                        .inert()
                        .a11y_hidden(),
                    pill_id.clone(),
                ));
            } else if on {
                seg = seg.fill(BG).box_shadow(Shadow {
                    spread: 1.5,
                    color: track_fill(),
                    inset: true,
                    ..Shadow::default()
                });
            }
            if !disabled {
                seg = seg
                    .press_on_down()
                    .press_motion(enter, exit)
                    .on_press(move |s: &mut S, tx: &mut Tx| pick(s, &picked, tx));
                if !on {
                    seg = seg
                        .press_color(pressed_ink())
                        .hover_group_pointer()
                        .hover_motion(enter, exit)
                        .child(hover_mark_in(HOVER_MARK_W, 0.0, FG));
                }
                seg = crate::focus::focus_rings(seg, RADIUS_PILL);
            }
            seg.child(text(label).font(type_control()).color(if disabled {
                fg_tertiary()
            } else if on {
                PRIMARY_FG
            } else {
                FG
            }))
        });
        let group = if wrap {
            row().w_full().flex_wrap().min_h(CONTROL_H)
        } else {
            row().self_start().h(CONTROL_H)
        };
        group
            .role("radiogroup")
            .label(self.label)
            .focus_group()
            .padding(SEGMENT_PAD)
            .gap(SPACE_4)
            .center_y()
            .radius(RADIUS_PILL)
            .fill(TRANSPARENT)
            .children(segments)
            .key(key)
    }
}

struct PillTabItem {
    value: String,
    label: String,
    icon: Option<El>,
    count: Option<String>,
    urgent: bool,
}

pub struct PillTabs<S: 'static> {
    key: String,
    label: String,
    items: Vec<PillTabItem>,
    selected: String,
    height: f32,
    pad_x: f32,
    gap: f32,
    disabled: bool,
    on_pick: PickCb<S>,
}

impl<S: 'static> PillTabs<S> {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        selected: impl Into<String>,
        on_pick: impl Fn(&mut S, &str, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            items: Vec::new(),
            selected: selected.into(),
            height: CONTROL_H,
            pad_x: 16.0,
            gap: 4.0,
            disabled: false,
            on_pick: Rc::new(on_pick),
        }
    }

    pub fn tab(mut self, value: impl Into<String>, label: impl Into<String>) -> Self {
        self.items.push(PillTabItem {
            value: value.into(),
            label: label.into(),
            icon: None,
            count: None,
            urgent: false,
        });
        self
    }

    pub fn tab_count(
        mut self,
        value: impl Into<String>,
        label: impl Into<String>,
        count: impl Into<String>,
    ) -> Self {
        self.items.push(PillTabItem {
            value: value.into(),
            label: label.into(),
            icon: None,
            count: Some(count.into()),
            urgent: false,
        });
        self
    }

    pub fn tab_attention(
        mut self,
        value: impl Into<String>,
        label: impl Into<String>,
        count: i64,
    ) -> Self {
        let count_str = (count > 0).then(|| crate::badge::count_text(count));
        self.items.push(PillTabItem {
            value: value.into(),
            label: label.into(),
            icon: None,
            count: count_str,
            urgent: count > 0,
        });
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn pad_x(mut self, pad_x: f32) -> Self {
        self.pad_x = pad_x;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn build(self) -> El {
        let key = self.key;
        let disabled = self.disabled;
        let height = self.height;
        let pad_x = self.pad_x;
        let (enter, exit) = hover_mark_anim();
        let pill_id = format!("{key}-pill");
        let tabs = self.items.into_iter().map(|item| {
            let on = item.value == self.selected;
            let pick = Rc::clone(&self.on_pick);
            let picked = item.value.clone();
            let aria = match &item.count {
                Some(c) => format!("{} {c}", item.label),
                None => item.label.clone(),
            };
            let ink = if disabled {
                fg_tertiary()
            } else if on {
                PRIMARY_FG
            } else {
                FG
            };
            let count_ink = if disabled {
                fg_tertiary()
            } else if on {
                chip_count_on_primary()
            } else {
                fg_secondary()
            };
            let mut tab = row()
                .key(format!("{key}-{}", item.value))
                .role("tab")
                .label(aria)
                .checked(on)
                .focus_selected(on)
                .h(height)
                .px(pad_x)
                .gap(CONTROL_ICON_GAP)
                .justify_center()
                .center_y()
                .radius(RADIUS_PILL)
                .hit()
                .disabled(disabled)
                .focusable(!disabled)
                .cursor(if disabled {
                    Cursor::NotAllowed
                } else {
                    Cursor::Pointer
                })
                .motion(MOTION_FAST);
            if on && !disabled {
                tab = tab.child(selection_pill(
                    el().key(format!("{key}-pill-bg"))
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .radius(RADIUS_PILL)
                        .fill(selected_pill())
                        .inert()
                        .a11y_hidden(),
                    pill_id.clone(),
                ));
            }
            if !disabled {
                tab = tab
                    .press_on_down()
                    .press_motion(enter, exit)
                    .on_press(move |s: &mut S, tx: &mut Tx| pick(s, &picked, tx));
                if !on {
                    tab = tab
                        .press_color(pressed_ink())
                        .hover_group_pointer()
                        .hover_motion(enter, exit)
                        .child(hover_mark_in(HOVER_MARK_W, 2.0, FG));
                }
                tab = crate::focus::focus_rings(tab, RADIUS_PILL);
            }
            if let Some(ic) = item.icon {
                tab = tab.child(ic.color(ink));
            }
            tab = tab.child(text(item.label).font(type_control()).color(ink));
            if let Some(c) = item.count {
                tab = tab.child(if item.urgent && !on {
                    crate::badge::count_pill_words(c)
                } else {
                    text(c).font(type_tabular(type_control())).color(count_ink)
                });
            }
            tab
        });
        row()
            .key(key.clone())
            .role("tablist")
            .label(self.label)
            .focus_group()
            .gap(self.gap)
            .center_y()
            .children(tabs)
    }
}

pub struct Tabs<S: 'static> {
    key: String,
    label: String,
    items: Vec<(String, String, Option<String>)>,
    attention: Vec<String>,
    selected: String,
    hairline: bool,
    height: f32,
    on_pick: PickCb<S>,
}

impl<S: 'static> Tabs<S> {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        selected: impl Into<String>,
        on_pick: impl Fn(&mut S, &str, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            items: Vec::new(),
            attention: Vec::new(),
            selected: selected.into(),
            hairline: true,
            height: TAB_H,
            on_pick: Rc::new(on_pick),
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn tab(mut self, value: impl Into<String>, label: impl Into<String>) -> Self {
        self.items.push((value.into(), label.into(), None));
        self
    }

    pub fn tab_count(
        mut self,
        value: impl Into<String>,
        label: impl Into<String>,
        count: impl Into<String>,
    ) -> Self {
        self.items
            .push((value.into(), label.into(), Some(count.into())));
        self
    }

    pub fn tab_attention(
        mut self,
        value: impl Into<String>,
        label: impl Into<String>,
        count: i64,
    ) -> Self {
        let value = value.into();
        if count > 0 {
            self.attention.push(value.clone());
            self.items
                .push((value, label.into(), Some(crate::badge::count_text(count))));
        } else {
            self.items.push((value, label.into(), None));
        }
        self
    }

    pub fn hairline(mut self, on: bool) -> Self {
        self.hairline = on;
        self
    }

    pub fn build(self) -> El {
        let key = self.key;
        let attention = self.attention;
        let height = self.height;
        let tabs = self.items.into_iter().map(|(value, label, count)| {
            let on = value == self.selected;
            let pick = Rc::clone(&self.on_pick);
            let urgent = attention.contains(&value);
            let picked = value.clone();
            let tab = row()
                .key(format!("{key}-{value}"))
                .role("tab")
                .label(label.clone())
                .checked(on)
                .focus_selected(on)
                .h(height)
                .gap(INLINE_GAP)
                .center_y()
                .hit()
                .focusable(true)
                .cursor(Cursor::Pointer)
                .press_on_down()
                .radius(RADIUS_SMALL)
                .on_press(move |s: &mut S, tx: &mut Tx| pick(s, &picked, tx));
            crate::focus::focus_rings(tab, RADIUS_SMALL)
                .child(text(label).font(type_row_title()).color(if on {
                    FG
                } else {
                    fg_secondary_on_glass()
                }))
                .children(count.map(|c| {
                    if urgent {
                        crate::badge::count_pill_words(c)
                    } else {
                        text(c)
                            .font(rune::TextStyle {
                                weight: 500.0,
                                ..type_row_title()
                            })
                            .color(fg_tertiary())
                    }
                }))
                .children(on.then(|| {
                    el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                        .h(2.0)
                        .radius(1.0)
                        .fill(FG)
                        .matched(format!("{key}-underline"))
                        .motion(MOTION_STANDARD)
                }))
        });
        let mut strip = row()
            .key(key.clone())
            .role("tablist")
            .label(self.label)
            .focus_group()
            .gap(TAB_GAP)
            .center_y();
        if self.hairline {
            strip = strip.w_full().child(
                el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(1.0)
                    .fill(hairline_strong())
                    .a11y_hidden(),
            );
        }
        strip.children(tabs)
    }
}

/// A setting's current value beside its control. Exo Cinema's settings use it (the kit is shared).
pub fn value_text(value: impl Into<String>) -> El {
    text(value.into())
        .font(type_control())
        .color(fg_secondary())
}

pub fn controls(items: Vec<El>) -> El {
    row().gap(ACTION_GAP).center_y().children(items)
}

pub(crate) fn knob_shadow() -> Shadow {
    Shadow {
        y: 2.0,
        blur: 8.0,
        color: shadow_contact(),
        ..Shadow::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::ListRow;
    use crate::tokens::CHANGED_INLINE_GAP;
    use rune::{Cx, Env, Runtime, col};

    #[derive(Default)]
    struct Probe {
        picked: String,
        off: bool,
        note: TextEdit,
        name: TextEdit,
        find: TextEdit,
    }

    fn view(s: &Probe, _: &mut Cx<Probe>) -> El {
        col()
            .w_full()
            .padding(40.0)
            .gap(16.0)
            .child(
                Segmented::new("seg", "Strength", "full", |s: &mut Probe, v, _| {
                    s.picked = v.into();
                })
                .option("full", "Full")
                .option_named("off", "Off", "Off, vibration")
                .disabled(s.off)
                .build(),
            )
            .child(
                ListRow::new("Back side button")
                    .key("inline")
                    .detail(Some("Goes back a page"))
                    .changed_inline(Some("Changed"))
                    .build(),
            )
            .child(text_field_for::<Probe>(
                "note",
                text_input(&s.note, type_body())
                    .key("note")
                    .label("Note")
                    .single_line()
                    .on_edit(rune::edit_access(|s: &mut Probe| &mut s.note)),
            ))
            .child(
                TextField::new("name", &s.name, "Name")
                    .on_edit(rune::edit_access(|s: &mut Probe| &mut s.name)),
            )
            .child(
                search_field("find", &s.find, "Find")
                    .height(44.0)
                    .on_edit(|s: &mut Probe| &mut s.find),
            )
    }

    fn runtime(off: bool) -> Runtime<Probe> {
        let probe = Probe {
            off,
            ..Probe::default()
        };
        let mut rt = Runtime::new(probe, view, (600.0, 500.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        rt
    }

    fn press(rt: &mut Runtime<Probe>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0);
    }

    #[test]
    fn new_controls_press_name_themselves_and_stay_quiet_when_disabled() {
        let mut rt = runtime(false);
        press(&mut rt, "seg-off");
        assert_eq!(rt.state.picked, "off");
        assert!(rt.a11y_json().contains("Off, vibration"));

        let mut rt = runtime(true);
        press(&mut rt, "seg-off");
        assert_eq!(rt.state.picked, "");
    }

    /// The box drawn around a field is the field: a press on its padding, above the text, puts
    /// the caret in it.
    #[test]
    fn a_press_on_a_fields_padding_focuses_the_field() {
        for key in ["note", "name", "find"] {
            let mut rt = runtime(false);
            let (r, _) = rt.presented(key).expect("field");
            let (x, y) = (r[0] + r[2] * 0.5, r[1] - 4.0);
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_down(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.presented_focus_key(), Some(key), "{key}");
        }
    }

    #[test]
    fn an_inline_change_sits_on_the_title_line_and_keeps_the_detail() {
        let rt = runtime(false);
        let title = rt.presented("inline-label").expect("title").0;
        let mark = rt.presented("inline-changed").expect("mark").0;
        assert!(mark[0] >= title[0] + title[2] + CHANGED_INLINE_GAP);
        assert!((mark[1] + mark[3] * 0.5 - title[1] - title[3] * 0.5).abs() < 3.0);
        let detail = rt.presented("inline-sub").expect("detail").0;
        assert!(detail[1] >= title[1] + title[3]);
    }
}
