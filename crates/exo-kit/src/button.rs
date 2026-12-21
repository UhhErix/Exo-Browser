use crate::components::hover_mark_anim;
use crate::material::Ground;
use crate::tokens::{
    BG, CONTROL_GAP, CONTROL_H, CONTROL_H_COMPACT, CONTROL_H_HERO, CONTROL_ICON_GAP, CONTROL_PAD_X,
    CONTROL_PAD_X_COMPACT, CONTROL_PAD_X_HERO, FG, HOVER_MARK_H, INLINE_GAP, MOTION_FAST,
    PRESSED_ALPHA, PRIMARY_FG, PRIMARY_HERO_PAD_X, RADIUS_PILL, SPACE_4, SPACE_16,
    SPINNER_ROTATION, TRANSPARENT, bad, fg_tertiary, pressed_ink, primary_hover_fill,
    primary_press_fill, track_fill, type_control, type_control_hero,
};
use crate::{Answer, AnswerControl, DotTone, answer_transition};
use rune::{Color, Cursor, El, Shadow, Shape, Tx, canvas, el, row, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Quiet,
    Plain,
    Destructive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnSize {
    Standard,
    Hero,
    Compact,
}

impl BtnSize {
    pub const fn height(self) -> f32 {
        match self {
            Self::Standard => CONTROL_H,
            Self::Hero => CONTROL_H_HERO,
            Self::Compact => CONTROL_H_COMPACT,
        }
    }

    pub const fn pad_x(self) -> f32 {
        match self {
            Self::Standard => CONTROL_PAD_X,
            Self::Hero => CONTROL_PAD_X_HERO,
            Self::Compact => CONTROL_PAD_X_COMPACT,
        }
    }

    pub const fn icon_size(self) -> f32 {
        match self {
            Self::Hero => 20.0,
            _ => 16.0,
        }
    }

    pub fn font(self) -> rune::TextStyle {
        match self {
            Self::Hero => type_control_hero(),
            _ => type_control(),
        }
    }
}

const SPINNER_STEPS: usize = 24;

fn spinner_unit_points(from: f32, to: f32) -> [[f32; 2]; SPINNER_STEPS + 1] {
    std::array::from_fn(|i| {
        let t = from + (to - from) * i as f32 / SPINNER_STEPS as f32;
        [t.cos(), t.sin()]
    })
}

pub fn spinner(key: impl rune::IntoMemoKey, size: f32, color: Color) -> El {
    static TRACK_UNIT: std::sync::LazyLock<[[f32; 2]; SPINNER_STEPS + 1]> =
        std::sync::LazyLock::new(|| spinner_unit_points(0.0, std::f32::consts::TAU));
    static ARC_UNIT: std::sync::LazyLock<[[f32; 2]; SPINNER_STEPS + 1]> =
        std::sync::LazyLock::new(|| {
            spinner_unit_points(-std::f32::consts::TAU * 0.25, std::f32::consts::TAU * 0.05)
        });
    let w = (size * 0.12).clamp(1.5, 2.5);
    let r = 12.0 - w * 12.0 / size;
    let ring = |unit: &[[f32; 2]; SPINNER_STEPS + 1]| -> [[f32; 2]; SPINNER_STEPS + 1] {
        unit.map(|[cx, sy]| [12.0 + r * cx, 12.0 + r * sy])
    };
    let track = Shape::new().view_box(24.0, 24.0).stroke(
        ring(&TRACK_UNIT),
        w * 24.0 / size,
        color.alpha(0.22),
    );
    let arc = Shape::new()
        .view_box(24.0, 24.0)
        .stroke(ring(&ARC_UNIT), w * 24.0 / size, color);
    let head = el()
        .absolute(0.0, 0.0)
        .size(size, size)
        .child(canvas(arc).size(size, size));
    let head = if crate::motion_reduced() {
        head
    } else {
        head.key("spinner-rotation").looping(SPINNER_ROTATION)
    };
    el().key(key)
        .size(size, size)
        .child(canvas(track).size(size, size).absolute(0.0, 0.0))
        .child(head)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drawn {
    Kind(BtnKind),
    Selected,
}

fn ink(drawn: Drawn) -> Color {
    match drawn {
        Drawn::Kind(BtnKind::Primary) => PRIMARY_FG,
        Drawn::Kind(BtnKind::Quiet | BtnKind::Plain) | Drawn::Selected => FG,
        Drawn::Kind(BtnKind::Destructive) => bad(),
    }
}

pub fn hover_mark_in(width: f32, inset_bottom: f32, color: Color) -> El {
    row()
        .pin(Some(0.0), None, Some(0.0), Some(inset_bottom))
        .h(HOVER_MARK_H)
        .justify_center()
        .inert()
        .a11y_hidden()
        .group_opacity(0.0, 1.0)
        .child(
            el().size(width, HOVER_MARK_H)
                .radius(HOVER_MARK_H * 0.5)
                .fill(color),
        )
}

pub fn hover_mark_row(height: f32, inset_left: f32, color: Color) -> El {
    el().pin(Some(inset_left), Some(0.0), None, Some(0.0))
        .w(HOVER_MARK_H)
        .center_y()
        .inert()
        .a11y_hidden()
        .group_opacity(0.0, 1.0)
        .child(
            el().size(HOVER_MARK_H, height)
                .radius(HOVER_MARK_H * 0.5)
                .fill(color),
        )
}

fn selected_surface(node: El, _ground: Ground, interactive: bool) -> El {
    let (enter, exit) = hover_mark_anim();
    let styled = node.fill(TRANSPARENT);
    if !interactive {
        return styled;
    }
    styled
        .hover_brightness(0.84)
        .hover(TRANSPARENT)
        .press(TRANSPARENT)
        .press_color(pressed_ink())
        .hover_motion(enter, exit)
        .press_motion(enter, exit)
}

struct SurfaceOpts {
    drawn: Drawn,
    ground: Ground,
    interactive: bool,
    disabled: bool,
    expanded: bool,
    padded: bool,
    glass: bool,
}

fn surface(node: El, opts: SurfaceOpts) -> El {
    if opts.glass && opts.ground != Ground::Glass && opts.drawn != Drawn::Kind(BtnKind::Primary) {
        if crate::glass::liquid() {
            let (enter, exit) = hover_mark_anim();
            let mut node = node
                .fill(TRANSPARENT)
                .hover_motion(enter, exit)
                .press_motion(enter, exit);
            if opts.interactive {
                node = match opts.drawn {
                    Drawn::Kind(BtnKind::Destructive) => {
                        node.press_color(bad().alpha(PRESSED_ALPHA))
                    }
                    Drawn::Kind(BtnKind::Quiet | BtnKind::Plain) => node.press_color(pressed_ink()),
                    _ => node,
                };
            }
            return crate::glass::rounded_surface(node, opts.interactive);
        }
        if crate::glass::solid_fallback() {
            return node.fill(crate::bar_still());
        }
    }
    let Drawn::Kind(kind) = opts.drawn else {
        return selected_surface(node, opts.ground, opts.interactive);
    };
    let styled = match kind {
        BtnKind::Primary if opts.disabled => node.fill(BG).box_shadow(Shadow {
            spread: 1.5,
            color: track_fill(),
            inset: true,
            ..Shadow::default()
        }),
        BtnKind::Primary => node.fill(FG),
        BtnKind::Quiet | BtnKind::Plain | BtnKind::Destructive => node.fill(TRANSPARENT),
    };
    if !opts.interactive {
        return styled;
    }
    let (enter, exit) = hover_mark_anim();
    let press = match kind {
        BtnKind::Primary => primary_press_fill(),
        BtnKind::Quiet | BtnKind::Plain | BtnKind::Destructive => TRANSPARENT,
    };
    let styled = if opts.expanded {
        styled
    } else if kind == BtnKind::Primary {
        styled.hover(primary_hover_fill())
    } else if opts.padded {
        styled.hover(opts.ground.selected_hover())
    } else {
        styled.hover_brightness(0.84)
    };
    let mut out = styled
        .press(press)
        .hover_motion(enter, exit)
        .press_motion(enter, exit);
    out = match kind {
        BtnKind::Quiet | BtnKind::Plain => out.press_color(pressed_ink()),
        BtnKind::Destructive => out.press_color(bad().alpha(PRESSED_ALPHA)),
        BtnKind::Primary => out,
    };
    out
}

fn drawn_as(kind: BtnKind, checked: Option<bool>, broadcast: bool) -> Drawn {
    match (kind, checked) {
        (BtnKind::Quiet | BtnKind::Plain, Some(true)) if broadcast => Drawn::Kind(BtnKind::Primary),
        (BtnKind::Quiet | BtnKind::Plain, Some(true)) => Drawn::Selected,
        _ => Drawn::Kind(kind),
    }
}

fn state_icon(icon: El, checked_icon: Option<El>, checked: bool, on: bool, ink: Color) -> El {
    let icon = match checked_icon {
        Some(twin) if checked => twin,
        _ => icon,
    };
    if on { icon.color(ink) } else { icon }
}

fn interaction(node: El, interactive: bool, busy: bool, press_on_down: bool) -> El {
    let mut node = node
        .hit()
        .disabled(!interactive)
        .focusable(interactive)
        .cursor(if interactive {
            Cursor::Pointer
        } else {
            Cursor::NotAllowed
        })
        .motion(MOTION_FAST);
    if busy {
        node = node.busy(true);
    }
    if interactive {
        let node = if press_on_down {
            node.press_on_down()
        } else {
            node
        };
        crate::focus::focus_rings(node.press_on_return(), RADIUS_PILL)
    } else {
        node
    }
}

pub struct Btn {
    answer: Option<Answer>,
    responds: bool,
    kind: BtnKind,
    size: BtnSize,
    key: String,
    label: String,
    aria_label: Option<String>,
    tip: Option<String>,
    keys: Option<&'static str>,
    icon: Option<El>,
    checked_icon: Option<El>,
    broadcast: bool,
    trailing: Option<El>,
    ground: Ground,
    disabled: bool,
    busy: bool,
    checked: Option<bool>,
    expanded: Option<bool>,
    pad_x: Option<f32>,
    glass: bool,
    floating_primary: bool,
}

impl Btn {
    pub fn new(kind: BtnKind, key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            answer: None,
            responds: false,
            kind,
            size: BtnSize::Standard,
            key: key.into(),
            label: label.into(),
            aria_label: None,
            tip: None,
            keys: None,
            icon: None,
            checked_icon: None,
            broadcast: false,
            trailing: None,
            ground: Ground::current(),
            disabled: false,
            busy: false,
            checked: None,
            expanded: None,
            pad_x: None,
            glass: false,
            floating_primary: false,
        }
    }

    pub fn pad_x(mut self, pad: f32) -> Self {
        self.pad_x = Some(pad);
        self
    }

    pub fn primary(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(BtnKind::Primary, key, label)
    }

    pub fn floating_primary(key: impl Into<String>, label: impl Into<String>) -> Self {
        let mut button = Self::primary(key, label);
        button.floating_primary = crate::glass::floats();
        button
    }

    pub fn quiet(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(BtnKind::Quiet, key, label)
    }

    pub fn plain(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(BtnKind::Plain, key, label)
    }

    pub fn destructive(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(BtnKind::Destructive, key, label)
    }

    pub fn size(mut self, size: BtnSize) -> Self {
        self.size = size;
        self
    }

    pub fn hero(self) -> Self {
        self.size(BtnSize::Hero)
    }

    pub fn compact(self) -> Self {
        self.size(BtnSize::Compact)
    }

    pub fn icon(mut self, icon: El) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_opt(mut self, icon: Option<El>) -> Self {
        self.icon = icon;
        self
    }

    pub fn checked_icon(mut self, icon: El) -> Self {
        self.checked_icon = Some(icon);
        self
    }

    pub fn broadcast_look(mut self) -> Self {
        self.broadcast = true;
        self
    }

    pub fn trailing(mut self, trailing: El) -> Self {
        self.trailing = Some(trailing);
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn on_art(mut self, over_art: bool) -> Self {
        self.glass = over_art;
        self.ground(Ground::from_media(over_art))
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn answer(mut self, answer: Option<&Answer>) -> Self {
        self.responds = true;
        self.answer = answer.cloned();
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn tip(mut self, words: impl Into<String>) -> Self {
        self.tip = Some(words.into());
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = Some(keys);
        self
    }

    fn interactive(&self) -> bool {
        !self.disabled && !self.busy
    }

    pub fn build(self) -> El {
        let interactive = self.interactive();
        let drawn = drawn_as(self.kind, self.checked, self.broadcast);
        let checked = self.checked == Some(true);
        let disabled_ink = self.disabled && !self.busy;
        let recolor_icon = drawn == Drawn::Kind(BtnKind::Primary) || disabled_ink;
        let ink = if self.floating_primary {
            FG
        } else if disabled_ink {
            if self.glass && crate::glass::liquid() {
                crate::glass::inactive_ink_on_glass()
            } else {
                fg_tertiary()
            }
        } else {
            ink(drawn)
        };
        let h = self.size.height();
        let pad = self
            .pad_x
            .unwrap_or(if drawn == Drawn::Kind(BtnKind::Primary) {
                if self.size == BtnSize::Hero {
                    PRIMARY_HERO_PAD_X
                } else {
                    self.size.pad_x()
                }
            } else {
                0.0
            });
        let lead = self.answer.is_some() || self.busy || self.icon.is_some();
        let lead_pad = (pad - SPACE_4).max(0.0);
        let gap = if self.trailing.is_some() && !lead {
            INLINE_GAP
        } else {
            CONTROL_ICON_GAP
        };
        let spinner_key = self.busy.then(|| format!("{}-spinner", self.key));
        let mut node = row()
            .key(self.key.clone())
            .role("button")
            .label(self.aria_label.unwrap_or_else(|| self.label.clone()))
            .h(h)
            .pl(if lead { lead_pad } else { pad })
            .pr(pad)
            .gap(gap)
            .justify_center()
            .center_y()
            .radius(RADIUS_PILL);
        if let Some(on) = self.checked {
            node = node.checked(on);
        }
        if let Some(tip) = self.tip {
            node = node.help(tip);
        }
        if let Some(keys) = self.keys {
            node = node.help_keys([keys]).shortcut_hint(keys);
        }
        if let Some(open) = self.expanded {
            node = node.expanded(open);
        }
        node = interaction(node, interactive, self.busy, true);
        node = surface(
            node,
            SurfaceOpts {
                drawn,
                ground: self.ground,
                interactive,
                disabled: disabled_ink,
                expanded: self.expanded == Some(true),
                padded: pad > 0.0,
                glass: self.glass,
            },
        );
        if self.floating_primary {
            node = node
                .fill(crate::segment_selected_on_glass())
                .hover(crate::hover_fill())
                .press(crate::pressed_fill());
        }
        if self.responds && !crate::motion_reduced() {
            node = node.animate_layout().frame_motion(MOTION_FAST);
        }
        if let Some(answer) = self.answer.as_ref() {
            let (glyph, name, color) = match answer {
                Answer::Done(_) => (
                    crate::icon_check(
                        self.size.icon_size(),
                        if drawn == Drawn::Kind(BtnKind::Primary) {
                            PRIMARY_FG
                        } else {
                            crate::good()
                        },
                    ),
                    "check",
                    ink,
                ),
                Answer::Failed { .. } => {
                    let alert = if matches!(self.ground, Ground::Art | Ground::Glass)
                        && matches!(drawn, Drawn::Kind(BtnKind::Quiet | BtnKind::Plain))
                    {
                        FG
                    } else {
                        bad()
                    };
                    (
                        crate::icon_alert(self.size.icon_size(), alert),
                        "warning",
                        alert,
                    )
                }
            };
            return node
                .answer_feedback(answer)
                .child(
                    glyph
                        .key(format!("{}-{name}", self.key))
                        .transition(answer_transition(name == "check")),
                )
                .child(
                    text(answer.words())
                        .key(format!("{}-answer-{name}", self.key))
                        .font(self.size.font())
                        .color(color)
                        .transition(answer_transition(false)),
                );
        }
        if let Some(spinner_key) = spinner_key {
            node = node.child(spinner(spinner_key, 14.0, ink));
        } else if let Some(ic) = self.icon {
            node = node.child(state_icon(
                ic,
                self.checked_icon,
                checked,
                recolor_icon,
                ink,
            ));
        }
        let trailing = self
            .trailing
            .map(|t| if disabled_ink { t.color(ink) } else { t });
        let label_font = if self.glass && crate::glass::liquid() {
            crate::glass_label_style(self.size.font())
        } else {
            self.size.font()
        };
        let mut label = text(self.label).font(label_font).color(ink);
        if self.responds {
            label = label
                .key(format!("{}-label", self.key))
                .transition(answer_transition(false));
        }
        node.child(label).children(trailing)
    }

    pub fn on_press<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> El {
        let interactive = self.interactive();
        let node = self.build();
        if interactive { node.on_press(f) } else { node }
    }

    pub fn on_press_tx<S: 'static>(self, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        let interactive = self.interactive();
        let node = self.build();
        if interactive { node.on_press(f) } else { node }
    }
}

pub struct IconBtn {
    press_on_down: bool,
    dot: Option<DotTone>,
    icon_size: Option<f32>,
    answer: Option<Answer>,
    responds: bool,
    kind: BtnKind,
    size: f32,
    key: String,
    label: String,
    icon: El,
    checked_icon: Option<El>,
    broadcast: bool,
    ground: Ground,
    disabled: bool,
    busy: bool,
    checked: Option<bool>,
    expanded: Option<bool>,
    tooltip: bool,
    keys: Option<&'static str>,
    tip: Option<String>,
    glass: bool,
}

impl IconBtn {
    pub fn new(kind: BtnKind, key: impl Into<String>, label: impl Into<String>, icon: El) -> Self {
        Self {
            answer: None,
            responds: false,
            press_on_down: true,
            kind,
            dot: None,
            icon_size: None,
            size: CONTROL_H,
            key: key.into(),
            label: label.into(),
            icon,
            checked_icon: None,
            broadcast: false,
            ground: Ground::current(),
            disabled: false,
            busy: false,
            checked: None,
            expanded: None,
            tooltip: true,
            keys: None,
            tip: None,
            glass: false,
        }
    }

    /// Wait for a completed click on actions like removing a record.
    /// Pointer cancellation or dragging away leaves it in place.
    pub fn press_on_release(mut self) -> Self {
        self.press_on_down = false;
        self
    }

    pub fn primary(key: impl Into<String>, label: impl Into<String>, icon: El) -> Self {
        Self::new(BtnKind::Primary, key, label, icon)
    }

    /// A quiet button floating over a picture, on its own pane of Liquid Glass while the window
    /// draws glass (else as before). Never inside a glass bar: glass doesn't refract glass.
    pub fn glass(mut self, on: bool) -> Self {
        self.glass = on;
        self
    }

    pub fn quiet(key: impl Into<String>, label: impl Into<String>, icon: El) -> Self {
        Self::new(BtnKind::Quiet, key, label, icon)
    }

    pub fn plain(key: impl Into<String>, label: impl Into<String>, icon: El) -> Self {
        Self::new(BtnKind::Plain, key, label, icon)
    }

    pub fn destructive(key: impl Into<String>, label: impl Into<String>, icon: El) -> Self {
        Self::new(BtnKind::Destructive, key, label, icon)
    }

    pub fn size(mut self, size: BtnSize) -> Self {
        self.size = size.height();
        self
    }

    pub fn compact(self) -> Self {
        self.size(BtnSize::Compact)
    }

    pub fn dot(mut self, tone: Option<DotTone>) -> Self {
        self.dot = tone;
        self
    }

    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = Some(size);
        self
    }

    pub fn size_px(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn on_art(self, over_art: bool) -> Self {
        self.glass(over_art).ground(Ground::from_media(over_art))
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn answer(mut self, answer: Option<&Answer>) -> Self {
        self.responds = true;
        self.answer = answer.cloned();
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = Some(keys);
        self
    }

    pub fn tooltip(mut self, show: bool) -> Self {
        self.tooltip = show;
        self
    }

    pub fn checked_icon(mut self, icon: El) -> Self {
        self.checked_icon = Some(icon);
        self
    }

    pub fn broadcast_look(mut self) -> Self {
        self.broadcast = true;
        self
    }

    pub fn tip(mut self, words: impl Into<String>) -> Self {
        self.tip = Some(words.into());
        self
    }

    fn interactive(&self) -> bool {
        !self.disabled && !self.busy
    }

    pub fn build(self) -> El {
        let interactive = self.interactive();
        let drawn = drawn_as(self.kind, self.checked, self.broadcast);
        let checked = self.checked == Some(true);
        let disabled_ink = self.disabled && !self.busy;
        let recolor_icon = drawn == Drawn::Kind(BtnKind::Primary) || disabled_ink;
        let ink = if disabled_ink {
            if self.glass && crate::glass::liquid() {
                crate::glass::inactive_ink_on_glass()
            } else {
                fg_tertiary()
            }
        } else {
            ink(drawn)
        };
        let spinner_key = self.busy.then(|| format!("{}-spinner", self.key));
        let help = if self.tooltip {
            Some(self.tip.unwrap_or_else(|| self.label.clone()))
        } else {
            None
        };
        let mut node = el()
            .key(self.key.clone())
            .role("button")
            .label(self.label)
            .size(self.size, self.size)
            .center()
            .radius(RADIUS_PILL);
        if let Some(help) = help {
            node = node.help(help);
        }
        if let Some(keys) = self.keys {
            node = node.help_keys([keys]).shortcut_hint(keys);
        }
        if let Some(on) = self.checked {
            node = node.checked(on);
        }
        if let Some(open) = self.expanded {
            node = node.expanded(open);
        }
        node = interaction(node, interactive, self.busy, self.press_on_down);
        node = surface(
            node,
            SurfaceOpts {
                drawn,
                ground: self.ground,
                interactive,
                disabled: disabled_ink,
                expanded: self.expanded == Some(true),
                padded: true,
                glass: self.glass,
            },
        );
        if let Some(spinner_key) = spinner_key {
            node.child(spinner(spinner_key, 14.0, ink))
        } else if self.responds {
            let glyph = state_icon(self.icon, self.checked_icon, checked, recolor_icon, ink);
            node.dot(&self.key, self.size, self.dot).answer_icon(
                &self.key,
                glyph,
                self.icon_size.unwrap_or(16.0),
                if drawn == Drawn::Kind(BtnKind::Primary) {
                    PRIMARY_FG
                } else {
                    crate::good()
                },
                self.answer.as_ref(),
            )
        } else {
            node.dot(&self.key, self.size, self.dot).child(state_icon(
                self.icon,
                self.checked_icon,
                checked,
                recolor_icon,
                ink,
            ))
        }
    }

    pub fn on_press<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> El {
        let interactive = self.interactive();
        let node = self.build();
        if interactive { node.on_press(f) } else { node }
    }

    pub fn on_press_tx<S: 'static>(self, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        let interactive = self.interactive();
        let node = self.build();
        if interactive { node.on_press(f) } else { node }
    }
}

pub struct Chip {
    key: String,
    label: String,
    aria_label: Option<String>,
    count: Option<String>,
    active: bool,
    role: &'static str,
    icon: Option<El>,
    min_w: Option<f32>,
    ground: Ground,
    disabled: bool,
}

impl Chip {
    pub fn new(key: impl Into<String>, label: impl Into<String>, active: bool) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            aria_label: None,
            count: None,
            active,
            role: "tab",
            icon: None,
            min_w: None,
            ground: Ground::current(),
            disabled: false,
        }
    }

    pub fn icon(mut self, icon: El) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_opt(mut self, icon: Option<El>) -> Self {
        self.icon = icon;
        self
    }

    pub fn count(mut self, count: impl Into<String>) -> Self {
        self.count = Some(count.into());
        self
    }

    pub fn role(mut self, role: &'static str) -> Self {
        self.role = role;
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn min_w(mut self, width: f32) -> Self {
        self.min_w = Some(width);
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn on_art(self, over_art: bool) -> Self {
        self.ground(Ground::from_media(over_art))
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn build(self) -> El {
        let interactive = !self.disabled;
        let aria = self.aria_label.unwrap_or_else(|| match &self.count {
            Some(c) => format!("{} {c}", self.label),
            None => self.label.clone(),
        });
        let mut node = row()
            .key(self.key)
            .role(self.role)
            .label(aria)
            .checked(self.active)
            .focus_selected(self.active)
            .h(CONTROL_H)
            .px(SPACE_16)
            .gap(INLINE_GAP)
            .justify_center()
            .center_y()
            .radius(RADIUS_PILL);
        if let Some(mw) = self.min_w {
            node = node.min_w(mw);
        }
        node = interaction(node, interactive, false, true);
        let (ink, count_ink) = if self.disabled {
            (fg_tertiary(), fg_tertiary())
        } else if self.active {
            (PRIMARY_FG, crate::tokens::chip_count_on_primary())
        } else {
            (FG, self.ground.muted_ink())
        };
        node = if self.active {
            surface(
                node,
                SurfaceOpts {
                    drawn: Drawn::Kind(BtnKind::Primary),
                    ground: self.ground,
                    interactive,
                    disabled: self.disabled,
                    expanded: false,
                    padded: true,
                    glass: false,
                },
            )
        } else {
            surface(
                node,
                SurfaceOpts {
                    drawn: Drawn::Kind(BtnKind::Plain),
                    ground: self.ground,
                    interactive,
                    disabled: self.disabled,
                    expanded: false,
                    padded: true,
                    glass: false,
                },
            )
        };
        if let Some(ic) = self.icon {
            node = node.child(ic);
        }
        node.child(text(self.label).font(type_control()).color(ink))
            .children(self.count.map(|c| {
                text(c)
                    .font(rune::TextStyle {
                        weight: 500.0,
                        ..type_control()
                    })
                    .color(count_ink)
            }))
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

pub fn chip_row(chips: impl IntoIterator<Item = El>) -> El {
    row()
        .role("tablist")
        .focus_group()
        .gap(CONTROL_GAP)
        .center_y()
        .flex_wrap()
        .children(chips)
}
