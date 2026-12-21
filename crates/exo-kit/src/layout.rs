#[allow(unused_imports)]
use crate::button::{Btn, BtnKind, IconBtn, hover_mark_in, hover_mark_row, spinner};
use crate::components::{
    apply_drawer_motion, apply_sheet_motion, glass_host_transition, hover_mark_anim, selection_pill,
};
use crate::icons::{icon_chevron_right, icon_close};
use crate::material::{Ground, Material, Shape, material};
use crate::scrollbar::ExoScrollBar;
use crate::tokens::{
    ACTION_GAP, BG, CHANGED_DOT, CHANGED_DOT_GAP, CHANGED_INLINE_GAP, CONTENT_MAX_W, CONTROL_GAP,
    DIALOG_MAX_W, DOCK_CLEARANCE, DRAWER_PAD, DRAWER_PANEL_PAD, DRAWER_PANEL_W, DRAWER_W, FG,
    HOVER_MARK_H, HOVER_MARK_W, HOVER_MARK_W_ROW, INLINE_GAP, LABEL_VALUE_GAP, LIST_ROW_PAD_X,
    MOTION_FAST, OPEN_LINE_HEIGHT, PAGE_BOTTOM, PAGE_SCROLL_FADE_BOTTOM, PAGE_SCROLL_FADE_TOP,
    PAGE_TITLE_H, PAGE_TITLE_TOP, PAGE_TITLE_WIDE_FROM, PAGE_X, PRIMARY_FG, RADIUS_FIELD,
    RADIUS_PILL, RADIUS_RAISED, READING_MAX_W, ROW_COMPACT_H, ROW_DENSE_H, ROW_FRIEND_H, ROW_GAP,
    ROW_H, ROW_MIN_H, ROW_MIN_H_OPEN, ROW_PAD_Y_OPEN, SECTION_HEAD_H, SECTION_HEAD_PAD,
    SECTION_HEAD_TO_ROWS, SETTINGS_ROW_H, SHEET_HEAD_BOTTOM, SHEET_HEAD_TOP, SHEET_HEAD_X,
    SHEET_PAD, SHELF_HEAD_TO_CONTENT, SLIDER_VALUE_W, SPACE_2, SPACE_4, SPACE_8, SPACE_12,
    SPACE_16, SPACE_24, SPLIT_STACK_BELOW, Space, TITLE_TO_CONTENT_GAP, TOAST_H, TOAST_PAD_X,
    TOAST_PAD_Y, TOP_BAR_H, TOP_BAR_ROOM_INSET, TRANSPARENT, WIDE_MAX_W, bad, fg_secondary,
    fg_tertiary, floating_row_selection, good, hairline, hairline_strong, placeholder_fill,
    pressed_fill, pressed_ink, primary_press_fill, room_gutter, scaled, scrim_fill, selected_pill,
    selected_row_fill, selected_row_hover, type_body, type_control, type_dialog_title,
    type_display, type_page_title, type_row_title, type_section, type_tabular, type_title, warn,
};
use rune::{Color, Cursor, Edge, El, ScrollFade, ScrollSpec, TextStyle, Tx, col, el, row, text};
use std::rc::Rc;

fn open_line(style: TextStyle) -> TextStyle {
    style.lh(style.size * OPEN_LINE_HEIGHT)
}

pub fn divider() -> El {
    el().w_full().h(1.0).fill(hairline()).a11y_hidden()
}

pub fn divider_strong() -> El {
    el().w_full().h(1.0).fill(hairline_strong()).a11y_hidden()
}

pub fn page_scroll_fade() -> ScrollFade {
    ScrollFade::strength(PAGE_SCROLL_FADE_TOP)
        .with_end(ScrollFade::strength(PAGE_SCROLL_FADE_BOTTOM))
}

pub fn room_scroll_fade() -> ScrollFade {
    ScrollFade::strength(TOP_BAR_ROOM_INSET)
        .full_at(TOP_BAR_H)
        .stops(&[(0.50, 0.0), (0.75, 0.12), (0.90, 0.78)])
        .with_end(ScrollFade::strength(PAGE_SCROLL_FADE_BOTTOM))
}

pub fn compact_scroll_fade() -> ScrollFade {
    ScrollFade::strength(12.0).with_end(ScrollFade::strength(18.0))
}

fn section_label(title: String) -> El {
    text(title)
        .font(type_section())
        .color(fg_secondary())
        .grow(1.0)
        .min_w(0.0)
        .wrap()
}

pub fn section_head(title: impl Into<String>, action: Option<El>) -> El {
    col()
        .w_full()
        .child(
            row()
                .w_full()
                .pb(SECTION_HEAD_PAD)
                .gap(SPACE_12)
                .center_y()
                .justify_between()
                .child(section_label(title.into()))
                .children(action),
        )
        .child(divider_strong())
}

pub fn section_head_keyed(
    key: impl rune::IntoMemoKey,
    title: impl Into<String>,
    action: Option<El>,
) -> El {
    col()
        .w_full()
        .child(
            row()
                .w_full()
                .pb(SECTION_HEAD_PAD)
                .gap(SPACE_12)
                .center_y()
                .justify_between()
                .child(section_label(title.into()).key(key))
                .children(action),
        )
        .child(divider_strong())
}

pub fn section_head_count(title: impl Into<String>, count: Option<&str>) -> El {
    row()
        .w_full()
        .h(SECTION_HEAD_H)
        .gap(SPACE_12)
        .center_y()
        .justify_between()
        .child(section_label(title.into()))
        .children(count.map(|c| {
            text(c.to_string())
                .font(type_tabular(type_section()))
                .color(fg_secondary())
        }))
}

pub struct PageTitle {
    key: Option<String>,
    title: String,
    title_key: Option<String>,
    status: Option<String>,
    action: Option<El>,
    compact: bool,
    max_lines: Option<usize>,
    top_pad: f32,
}

impl PageTitle {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            key: None,
            title: title.into(),
            title_key: None,
            status: None,
            action: None,
            compact: false,
            max_lines: None,
            top_pad: PAGE_TITLE_TOP,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn title_key(mut self, key: impl Into<String>) -> Self {
        self.title_key = Some(key.into());
        self
    }

    pub fn status(mut self, status: Option<impl Into<String>>) -> Self {
        self.status = status.map(Into::into).filter(|s| !s.is_empty());
        self
    }

    pub fn action(mut self, action: El) -> Self {
        self.action = Some(action);
        self
    }

    pub fn action_opt(mut self, action: Option<El>) -> Self {
        self.action = action;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn for_width(mut self, content_w: f32) -> Self {
        self.compact = content_w.is_finite() && content_w > 0.0 && content_w < PAGE_TITLE_WIDE_FROM;
        self
    }

    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = Some(lines);
        self
    }

    pub fn from_top_inset(mut self, already_inset: f32) -> Self {
        let inset = if already_inset.is_finite() {
            already_inset.max(0.0)
        } else {
            0.0
        };
        self.top_pad = (PAGE_TITLE_TOP - inset).max(0.0);
        self
    }

    pub fn build(self) -> El {
        let font = if self.compact {
            type_page_title()
        } else {
            type_display()
        };
        let mut heading = text(self.title)
            .role("heading")
            .font(font)
            .color(FG)
            .grow(1.0)
            .w(0.0)
            .min_w(0.0);
        if let Some(tk) = self.title_key {
            heading = heading.key(tk);
        }
        heading = match self.max_lines {
            Some(n) => heading.max_lines(n),
            None => heading.truncate(),
        };
        let head_row = row()
            .w_full()
            .min_h(if self.compact {
                scaled(36.0)
            } else {
                scaled(PAGE_TITLE_H)
            })
            .gap(CONTROL_GAP * 2.0)
            .center_y()
            .justify_between()
            .child(heading)
            .children(self.action);
        let mut root = col().w_full().pt(self.top_pad).child(head_row);
        if let Some(status) = self.status {
            root = root.child(
                text(status)
                    .font(type_body())
                    .color(fg_secondary())
                    .mt(SPACE_8)
                    .w_full()
                    .truncate(),
            );
        }
        if let Some(k) = self.key {
            root = root.key(k);
        }
        root
    }
}

pub fn shelf_head(title: impl Into<String>, action: Option<El>) -> El {
    row()
        .w_full()
        .gap(SPACE_12)
        .center_y()
        .justify_between()
        .child(
            text(title.into())
                .font(type_title())
                .color(FG)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .children(action)
}

pub fn shelf_head_link<S: 'static>(
    key: impl rune::IntoMemoKey,
    title: impl Into<String>,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let title = title.into();
    let (enter, exit) = hover_mark_anim();
    let trigger = row()
        .key(key)
        .role("button")
        .label(title.clone())
        .gap(INLINE_GAP)
        .center_y()
        .radius(RADIUS_PILL)
        .hit()
        .focusable(true)
        .cursor(Cursor::Pointer)
        .press_on_down()
        .press_color(pressed_ink())
        .hover_group_pointer()
        .hover(TRANSPARENT)
        .press(TRANSPARENT)
        .hover_motion(enter, exit)
        .press_motion(enter, exit)
        .motion(MOTION_FAST)
        .child(text(title).font(type_title()).color(FG).truncate())
        .child(icon_chevron_right(16.0, FG))
        .child(hover_mark_in(HOVER_MARK_W, -4.0, FG))
        .on_press(on_press);
    row()
        .w_full()
        .center_y()
        .child(crate::focus::focus_rings(trigger, RADIUS_PILL))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowDensity {
    Standard,
    Friend,
    Compact,
    Dense,
}

impl RowDensity {
    pub const fn height(self) -> f32 {
        match self {
            Self::Standard => ROW_H,
            Self::Friend => ROW_FRIEND_H,
            Self::Compact => ROW_COMPACT_H,
            Self::Dense => ROW_DENSE_H,
        }
    }

    pub const fn pad_x(self) -> f32 {
        match self {
            Self::Standard => 20.0,
            Self::Friend => 16.0,
            Self::Compact => 14.0,
            Self::Dense => 12.0,
        }
    }

    pub const fn gap(self) -> f32 {
        match self {
            Self::Standard => 16.0,
            Self::Friend => 14.0,
            Self::Compact => 12.0,
            Self::Dense => 10.0,
        }
    }

    pub const fn hover_mark_h(self) -> f32 {
        match self {
            Self::Standard | Self::Friend => HOVER_MARK_W_ROW,
            Self::Compact | Self::Dense => 16.0,
        }
    }
}

pub struct SelectableRow {
    key: String,
    title: String,
    subtitle: Option<String>,
    aria_label: Option<String>,
    role: &'static str,
    density: RowDensity,
    title_style: Option<TextStyle>,
    leading: Option<El>,
    trailing: Option<El>,
    selected: bool,
    matched_pill: Option<String>,
    disabled: bool,
    divider: bool,
    press_on_down: bool,
    inset_focus: bool,
    floating_glass: bool,
}

impl SelectableRow {
    fn with_density(density: RowDensity, key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            aria_label: None,
            role: "option",
            density,
            title_style: None,
            leading: None,
            trailing: None,
            selected: false,
            matched_pill: None,
            disabled: false,
            divider: false,
            press_on_down: true,
            inset_focus: false,
            floating_glass: false,
        }
    }

    pub fn standard(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self::with_density(RowDensity::Standard, key, title)
    }

    pub fn friend(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self::with_density(RowDensity::Friend, key, title)
    }

    pub fn compact(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self::with_density(RowDensity::Compact, key, title)
    }

    pub fn dense(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self::with_density(RowDensity::Dense, key, title)
    }

    pub fn title_style(mut self, style: TextStyle) -> Self {
        self.title_style = Some(style);
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        let s = subtitle.into();
        self.subtitle = (!s.is_empty()).then_some(s);
        self
    }

    pub fn leading(mut self, leading: El) -> Self {
        self.leading = Some(leading);
        self
    }

    pub fn trailing(mut self, trailing: El) -> Self {
        self.trailing = Some(trailing);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn matched_pill(mut self, id: impl Into<String>) -> Self {
        self.matched_pill = Some(id.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Keep the keyboard indicator inside rows that meet a scroll edge.
    pub fn inset_focus(mut self) -> Self {
        self.inset_focus = true;
        self
    }

    pub fn floating_glass(mut self) -> Self {
        self.floating_glass = true;
        self
    }

    /// Draggable rows need the complete click before activation. Keep
    /// keyboard and accessibility activation on the same press handler.
    pub fn press_on_release(mut self) -> Self {
        self.press_on_down = false;
        self
    }

    pub fn divider(mut self, divider: bool) -> Self {
        self.divider = divider;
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

    pub fn build(self) -> El {
        self.assemble(|node| node)
    }

    pub fn on_press<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> El {
        let disabled = self.disabled;
        self.assemble(|node| if disabled { node } else { node.on_press(f) })
    }

    pub fn on_press_tx<S: 'static>(self, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        let disabled = self.disabled;
        self.assemble(|node| if disabled { node } else { node.on_press(f) })
    }

    pub fn build_with(self, wire: impl FnOnce(El) -> El) -> El {
        self.assemble(wire)
    }

    fn assemble(self, wire: impl FnOnce(El) -> El) -> El {
        let (enter, exit) = hover_mark_anim();
        let height = scaled(self.density.height()).max(self.density.height());
        let pad_x = self.density.pad_x();
        let selected = self.selected && !self.disabled;
        let glass_selected = selected && self.floating_glass;
        let (glass_sel_fill, glass_sel_hover) = if crate::glass::floats() {
            floating_row_selection()
        } else {
            (selected_row_fill(), selected_row_hover())
        };
        let title_ink = if self.disabled {
            fg_tertiary()
        } else if glass_selected {
            FG
        } else if selected {
            PRIMARY_FG
        } else {
            FG
        };
        let sub_ink = if self.disabled {
            fg_tertiary()
        } else if glass_selected {
            fg_secondary()
        } else if selected {
            PRIMARY_FG
        } else {
            fg_secondary()
        };
        let title_style = self.title_style.unwrap_or_else(|| {
            if selected {
                TextStyle {
                    weight: 600.0,
                    ..type_row_title()
                }
            } else {
                type_row_title()
            }
        });
        let words = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(SPACE_2)
            .child(
                text(self.title.clone())
                    .font(title_style)
                    .color(title_ink)
                    .truncate(),
            )
            .children(
                self.subtitle
                    .map(|sub| text(sub).font(type_body()).color(sub_ink).truncate()),
            );
        let mut node = row()
            .key(self.key.clone())
            .role(self.role)
            .label(self.aria_label.unwrap_or(self.title))
            .checked(selected)
            .focus_selected(selected)
            .w_full()
            .h(height)
            .px(pad_x)
            .gap(self.density.gap())
            .center_y()
            .radius(RADIUS_PILL)
            .fill(if selected && self.matched_pill.is_none() {
                if glass_selected {
                    glass_sel_fill
                } else {
                    selected_pill()
                }
            } else {
                TRANSPARENT
            })
            .hit()
            .disabled(self.disabled)
            .focusable(!self.disabled)
            .cursor(if self.disabled {
                Cursor::NotAllowed
            } else {
                Cursor::Pointer
            })
            .motion(MOTION_FAST);
        if selected && let Some(pill_id) = self.matched_pill {
            node = node.child(selection_pill(
                el().key(format!("{}-pill-bg", self.key))
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .radius(RADIUS_PILL)
                    .fill(if glass_selected {
                        glass_sel_fill
                    } else {
                        selected_pill()
                    })
                    .inert()
                    .a11y_hidden(),
                pill_id,
            ));
        }
        if !self.disabled {
            if self.press_on_down {
                node = node.press_on_down();
            }
            node = node
                .hover_group_pointer()
                .hover(if glass_selected {
                    glass_sel_hover
                } else {
                    TRANSPARENT
                })
                .press(if glass_selected {
                    pressed_fill()
                } else if selected {
                    primary_press_fill()
                } else {
                    TRANSPARENT
                })
                .hover_motion(enter, exit)
                .press_motion(enter, exit);
            if !selected {
                node = node
                    .press_color(pressed_ink())
                    .child(hover_mark_row(self.density.hover_mark_h(), 2.0, FG).key("row-hover"));
            }
            let rings = if self.inset_focus {
                crate::focus::inset_focus_rings
            } else {
                crate::focus::focus_rings
            };
            node = rings(wire(node), RADIUS_PILL);
        } else {
            node = wire(node);
        }
        if self.divider && !selected {
            node = node.child(
                el().pin(Some(pad_x), None, Some(pad_x), Some(0.0))
                    .h(1.0)
                    .fill(hairline())
                    .inert()
                    .a11y_hidden(),
            );
        }
        node.children(self.leading)
            .child(words)
            .children(self.trailing)
    }
}

pub struct EmptyState {
    key: Option<String>,
    title: String,
    body: String,
    error: bool,
    actions: Vec<El>,
}

impl EmptyState {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            key: None,
            title: title.into(),
            body: body.into(),
            error: false,
            actions: Vec::new(),
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    pub fn action(mut self, action: El) -> Self {
        self.actions.push(action);
        self
    }

    pub fn build(self) -> El {
        let mut root = col()
            .w_full()
            .items_start()
            .gap(SPACE_8)
            .child(
                text(self.title)
                    .font(type_title())
                    .color(FG)
                    .w_full()
                    .wrap(),
            )
            .child(
                text(self.body)
                    .font(type_body())
                    .color(if self.error { bad() } else { fg_secondary() })
                    .w_full()
                    .wrap(),
            );
        if !self.actions.is_empty() {
            root = root.child(
                row()
                    .mt(SPACE_12)
                    .gap(ACTION_GAP)
                    .center_y()
                    .children(self.actions),
            );
        }
        if let Some(key) = self.key {
            root = root.key(key);
        }
        root
    }
}

pub struct Skeleton;

impl Skeleton {
    pub fn rect(w: f32, h: f32, radius: f32) -> El {
        el().size(w, h)
            .radius(radius)
            .fill(placeholder_fill())
            .a11y_hidden()
    }

    pub fn fill_rect(h: f32, radius: f32) -> El {
        el().w_full()
            .h(h)
            .radius(radius)
            .fill(placeholder_fill())
            .a11y_hidden()
    }

    pub fn circle(size: f32) -> El {
        Self::rect(size, size, RADIUS_PILL)
    }

    pub fn line(w: f32) -> El {
        Self::rect(w, 14.0, RADIUS_PILL)
    }

    pub fn row(height: f32) -> El {
        Self::fill_rect(height, RADIUS_PILL)
    }
}

pub struct LoadingState {
    key: String,
    message: String,
    skeleton: Option<El>,
}

impl LoadingState {
    pub fn new(key: impl Into<String>, message: impl Into<String>) -> Self {
        let raw = message.into();
        let message = if let Some(prefix) = raw.strip_suffix("...") {
            format!("{prefix}\u{2026}")
        } else {
            raw
        };
        Self {
            key: key.into(),
            message,
            skeleton: None,
        }
    }

    pub fn skeleton(mut self, skeleton: El) -> Self {
        self.skeleton = Some(skeleton);
        self
    }

    pub fn build(self) -> El {
        let header = row()
            .gap(INLINE_GAP)
            .center_y()
            .child(spinner(format!("{}-spinner", self.key), 16.0, FG))
            .child(text(self.message).font(type_body()).color(fg_secondary()));
        col()
            .key(self.key)
            .w_full()
            .items_start()
            .gap(SPACE_16)
            .child(header)
            .children(self.skeleton)
    }
}

pub struct SideDrawer<S: 'static> {
    key: String,
    title: String,
    width: f32,
    pad: f32,
    overlay: bool,
    extra_live: Vec<String>,
    return_focus: Option<String>,
    actions: Vec<El>,
    footer: Option<El>,
    children: Vec<El>,
    on_close: ModalCloseCb<S>,
}

impl<S: 'static> SideDrawer<S> {
    pub fn overlay(
        key: impl Into<String>,
        title: impl Into<String>,
        on_close: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            width: DRAWER_W,
            pad: DRAWER_PAD,
            overlay: true,
            extra_live: Vec::new(),
            return_focus: None,
            actions: Vec::new(),
            footer: None,
            children: Vec::new(),
            on_close: Rc::new(on_close),
        }
    }

    pub fn panel(
        key: impl Into<String>,
        title: impl Into<String>,
        on_close: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            width: DRAWER_PANEL_W,
            pad: DRAWER_PANEL_PAD,
            overlay: false,
            extra_live: Vec::new(),
            return_focus: None,
            actions: Vec::new(),
            footer: None,
            children: Vec::new(),
            on_close: Rc::new(on_close),
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }

    pub fn action(mut self, action: El) -> Self {
        self.actions.push(action);
        self
    }

    pub fn footer(mut self, footer: El) -> Self {
        self.footer = Some(footer);
        self
    }

    pub fn child(mut self, child: El) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = El>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn live<K: Into<String>>(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.extra_live.extend(keys.into_iter().map(Into::into));
        self
    }

    pub fn return_focus(mut self, key: impl Into<String>) -> Self {
        self.return_focus = Some(key.into());
        self
    }

    pub fn build(self) -> El {
        let on_close_btn = Rc::clone(&self.on_close);
        let head = row()
            .w_full()
            .px(self.pad)
            .pt(self.pad)
            .pb(SPACE_16)
            .gap(CONTROL_GAP)
            .center_y()
            .child(
                text(self.title.clone())
                    .font(type_page_title())
                    .color(FG)
                    .role("heading")
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .children(self.actions)
            .child(
                IconBtn::plain(
                    format!("{}-close", self.key),
                    format!("Close {}", self.title),
                    icon_close(20.0, FG),
                )
                .tip("Close (Esc)")
                .on_press_tx(move |s: &mut S, tx| on_close_btn(s, tx)),
            );
        let body = col()
            .key(format!("{}-scroll", self.key))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_fade(compact_scroll_fade())
            .child(
                col()
                    .w_full()
                    .px(self.pad)
                    .pt(SPACE_4)
                    .pb(self.pad)
                    .gap(SPACE_12)
                    .children(self.children),
            )
            .exo_scroll_bar();
        let glass = self.overlay && crate::glass::floats();
        let panel_inner = col()
            .key(self.key.clone())
            .role(if self.overlay {
                "dialog"
            } else {
                "complementary"
            })
            .label(self.title)
            .w(self.width)
            .h_full()
            .min_h(0.0)
            .fill(if glass { TRANSPARENT } else { BG })
            .hit()
            .cursor(Cursor::Default)
            .children((!glass).then(|| {
                el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(1.0)
                    .fill(hairline())
                    .inert()
                    .a11y_hidden()
            }))
            .child(head)
            .child(body)
            .children(self.footer);
        let panel_inner = if glass {
            material(
                panel_inner,
                Material::Dialog.shaped(Shape::Square),
                Ground::Void,
            )
        } else {
            panel_inner
        };
        let mut drawer = apply_drawer_motion(panel_inner, Edge::Trailing);
        if !self.overlay {
            return drawer;
        }
        let mut live_keys: Vec<String> = Vec::with_capacity(1 + self.extra_live.len());
        live_keys.push("top-bar".into());
        live_keys.extend(self.extra_live);
        let dismiss = Rc::clone(&self.on_close);
        drawer = drawer
            .modal_tx(true, move |s: &mut S, tx| dismiss(s, tx))
            .modal_live(live_keys)
            .modal_scrim(scrim_fill());
        if let Some(rf) = self.return_focus {
            drawer = drawer.focus_return(rf);
        }
        row()
            .key(format!("{}-host", self.key))
            .pin(Some(0.0), Some(TOP_BAR_H), Some(0.0), Some(0.0))
            .justify_end()
            .transition(glass_host_transition())
            // Invisible holder: it appears at once, the card and dim inside fade themselves.
            .motion_intent(rune::MotionIntent::CUT)
            .child(drawer)
    }
}

pub fn rows_of(rows: Vec<El>) -> El {
    col().w_full().children(rows)
}

pub fn row_note(words: impl Into<String>, ink: Color) -> El {
    el().w_full().py(SPACE_8).child(
        text(words.into())
            .font(crate::tokens::type_detail())
            .color(ink)
            .w_full()
            .wrap(),
    )
}

pub fn row_extra(child: El) -> El {
    col().w_full().pb(SPACE_12).gap(SPACE_8).child(child)
}

thread_local! {
    static TALL_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[must_use = "rows are tall only while the scope is alive"]
pub struct TallRowScope {
    previous: bool,
}

impl TallRowScope {
    pub fn enter() -> Self {
        Self {
            previous: TALL_ROWS.with(|t| t.replace(true)),
        }
    }
}

impl Drop for TallRowScope {
    fn drop(&mut self) {
        TALL_ROWS.with(|t| t.set(self.previous));
    }
}

pub fn interactive_row_states(
    node: El,
    role: &'static str,
    label: impl Into<String>,
    mark_h: f32,
) -> El {
    let (enter, exit) = hover_mark_anim();
    let styled = node
        .role(role)
        .label(label.into())
        .focusable(true)
        .hit()
        .cursor(Cursor::Pointer)
        .press_on_return()
        .press_on_down()
        .hover_group_pointer()
        .hover(TRANSPARENT)
        .press(TRANSPARENT)
        .press_color(pressed_ink())
        .hover_motion(enter, exit)
        .press_motion(enter, exit)
        .motion(MOTION_FAST)
        .child(hover_mark_row(mark_h, 0.0, FG));
    crate::focus::focus_rings(styled, RADIUS_FIELD)
}

pub struct ListRow {
    label: String,
    tall: bool,
    detail: Option<String>,
    error: Option<String>,
    changed: Option<String>,
    warning: Option<String>,
    below: Option<El>,
    changed_inline: bool,
    highlight: bool,
    interactive: bool,
    compact: bool,
    open: bool,
    divider: bool,
    truncate: bool,
    passive: bool,
    key: Option<String>,
    icon: Option<El>,
    control: Option<El>,
    ground: Ground,
    option: Option<String>,
}

pub type SetRow = ListRow;

impl ListRow {
    pub fn new(label: impl Into<String>) -> Self {
        let tall = TALL_ROWS.with(std::cell::Cell::get);
        Self {
            label: label.into(),
            tall,
            detail: None,
            error: None,
            changed: None,
            warning: None,
            below: None,
            changed_inline: false,
            highlight: false,
            interactive: false,
            compact: false,
            open: false,
            divider: !tall,
            truncate: false,
            passive: false,
            key: None,
            icon: None,
            control: None,
            ground: Ground::Void,
            option: None,
        }
    }

    pub fn setting(label: impl Into<String>) -> Self {
        Self {
            tall: true,
            divider: false,
            ..Self::new(label)
        }
    }

    pub fn compact_row(label: impl Into<String>) -> Self {
        Self {
            tall: false,
            compact: true,
            divider: false,
            ..Self::new(label)
        }
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn option(mut self, name: impl Into<String>) -> Self {
        self.option = Some(name.into());
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn tall(mut self, on: bool) -> Self {
        self.tall = on;
        self
    }

    pub fn open(mut self) -> Self {
        self.open = true;
        self
    }

    pub fn warning(mut self, warning: Option<impl Into<String>>) -> Self {
        self.warning = warning.map(Into::into).filter(|s| !s.is_empty());
        self
    }

    pub fn below(mut self, below: Option<El>) -> Self {
        self.below = below;
        self
    }

    pub fn detail(mut self, detail: Option<impl Into<String>>) -> Self {
        self.detail = detail.map(Into::into).filter(|s| !s.is_empty());
        self
    }

    pub fn error(mut self, error: Option<impl Into<String>>) -> Self {
        self.error = error.map(Into::into).filter(|s| !s.is_empty());
        self
    }

    pub fn changed(mut self, from: Option<impl Into<String>>) -> Self {
        self.changed = from.map(Into::into).filter(|s| !s.is_empty());
        self
    }

    pub fn changed_inline(mut self, from: Option<impl Into<String>>) -> Self {
        self.changed_inline = true;
        self.changed(from)
    }

    pub fn highlight(mut self, on: bool) -> Self {
        self.highlight = on;
        self
    }

    pub fn interactive(mut self, on: bool) -> Self {
        self.interactive = on;
        self
    }

    pub fn divider(mut self, on: bool) -> Self {
        self.divider = on;
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    pub fn value(mut self, value: El) -> Self {
        self.control = Some(value);
        self.passive = true;
        self
    }

    pub fn icon(mut self, icon: El) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn control(mut self, control: El) -> Self {
        self.control = Some(control);
        self
    }

    fn text_col(&self) -> El {
        let line = |style: TextStyle| {
            if self.open { open_line(style) } else { style }
        };
        let (label_key, sub_key) = match self.key {
            Some(ref k) => (format!("{k}-label"), format!("{k}-sub")),
            None => (
                format!("set-label-{}", self.label),
                format!("set-sub-{}", self.label),
            ),
        };
        let gap = if self.open { 4.0 } else { 3.0 };
        let title = text(self.label.clone())
            .key(label_key)
            .font(line(if self.tall {
                TextStyle {
                    weight: 500.0,
                    ..type_row_title()
                }
            } else {
                type_row_title()
            }))
            .color(FG);
        let truncate = self.truncate;
        let finish = |el: El| if truncate { el.truncate() } else { el.wrap() };
        let changed_mark = |from: &String, key: String| {
            row()
                .min_w(0.0)
                .gap(CHANGED_DOT_GAP)
                .center_y()
                .child(
                    el().size(CHANGED_DOT, CHANGED_DOT)
                        .radius(RADIUS_PILL)
                        .fill(FG),
                )
                .child(
                    text(from.clone())
                        .key(key)
                        .font(crate::tokens::type_detail())
                        .color(FG)
                        .min_w(0.0)
                        .wrap(),
                )
        };
        let detail_ink = match self.ground {
            Ground::Glass => fg_secondary(),
            Ground::Void | Ground::Raised | Ground::Art if self.tall => fg_secondary(),
            Ground::Void | Ground::Raised | Ground::Art => fg_tertiary(),
        };
        let detail_font = if self.tall {
            crate::tokens::type_body()
        } else {
            crate::tokens::type_detail()
        };
        let detail_line = |words: &String, key: String| {
            finish(
                text(words.clone())
                    .key(key)
                    .font(line(detail_font))
                    .color(detail_ink)
                    .w_full(),
            )
        };
        let mut left = col().grow(1.0).min_w(0.0).gap(gap);
        match self.changed {
            Some(ref from) if self.changed_inline => {
                let mark_key = match self.key {
                    Some(ref k) => format!("{k}-changed"),
                    None => format!("set-changed-{}", self.label),
                };
                left = left
                    .child(
                        row()
                            .w_full()
                            .gap(CHANGED_INLINE_GAP)
                            .center_y()
                            .child(finish(title.min_w(0.0)))
                            .child(changed_mark(from, mark_key)),
                    )
                    .children(self.detail.as_ref().map(|d| detail_line(d, sub_key)));
            }
            Some(ref from) => {
                left = left
                    .child(finish(title.w_full()))
                    .child(changed_mark(from, sub_key));
            }
            None => {
                left = left
                    .child(finish(title.w_full()))
                    .children(self.detail.as_ref().map(|d| detail_line(d, sub_key)));
            }
        }
        if let Some(ref words) = self.warning {
            let key = match self.key {
                Some(ref k) => format!("{k}-warning"),
                None => format!("set-warning-{}", self.label),
            };
            left = left.child(
                text(words.clone())
                    .key(key)
                    .font(line(crate::tokens::type_detail()))
                    .color(warn())
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(ref err) = self.error {
            left = left.child(
                text(err.clone())
                    .font(line(detail_font))
                    .color(bad())
                    .w_full()
                    .wrap(),
            );
        }
        left
    }

    fn surface(&self, interactive: bool) -> El {
        let (pad_y, min_h) = if self.compact {
            (8.0, ROW_COMPACT_H)
        } else if self.open {
            (ROW_PAD_Y_OPEN, ROW_MIN_H_OPEN)
        } else if self.tall {
            (10.0, SETTINGS_ROW_H - if self.divider { 1.0 } else { 0.0 })
        } else {
            (12.0, ROW_MIN_H - 1.0)
        };
        let inset = interactive || self.highlight;
        let mut surface = col()
            .min_h(min_h)
            .py(pad_y)
            .justify_center()
            .radius(RADIUS_FIELD);
        surface = if inset {
            surface.mx(-LIST_ROW_PAD_X).px(LIST_ROW_PAD_X)
        } else {
            surface.w_full()
        };
        if let Some(ref k) = self.key {
            surface = surface.key(format!("{k}-surface"));
        }
        if self.highlight {
            surface = surface
                .box_shadow(rune::Shadow {
                    spread: 1.0,
                    color: hairline_strong(),
                    inset: true,
                    ..rune::Shadow::default()
                })
                .child(
                    el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                        .w(HOVER_MARK_H)
                        .center_y()
                        .inert()
                        .a11y_hidden()
                        .child(
                            el().size(HOVER_MARK_H, HOVER_MARK_W_ROW)
                                .radius(HOVER_MARK_H * 0.5)
                                .fill(FG),
                        ),
                );
        }
        if interactive {
            let (role, name) = match self.option {
                Some(ref name) => ("option", name.clone()),
                None => ("button", self.label.clone()),
            };
            surface = interactive_row_states(surface, role, name, HOVER_MARK_W_ROW);
        }
        surface
    }

    fn outer(&self, surface: El) -> El {
        let mut outer = col().w_full();
        if let Some(ref k) = self.key {
            outer = outer.key(k.clone());
        }
        outer = outer.child(surface);
        if self.divider {
            outer = outer.child(divider());
        }
        outer
    }

    fn build_inner(mut self, interactive: bool) -> (Self, El) {
        let text_col = self.text_col();
        let left = match self.icon.take() {
            Some(ic) => row()
                .grow(1.0)
                .min_w(0.0)
                .gap(SPACE_12)
                .center_y()
                .child(ic)
                .child(text_col),
            None => text_col,
        };
        let trailing = self.control.take().map(|ctrl| {
            let mut wrap = row().gap(CONTROL_GAP).justify_end().center_y().child(ctrl);
            if crate::material::Ground::current() == crate::material::Ground::Raised {
                wrap = wrap.min_w(crate::tokens::scaled(crate::tokens::SETTINGS_CONTROL_COL_W));
            }
            if interactive && !self.passive {
                wrap.hover_alone()
            } else {
                wrap
            }
        });
        let gap = if self.passive {
            crate::tokens::PASSIVE_VALUE_GAP
        } else {
            ROW_GAP
        };
        let content = row()
            .w_full()
            .gap(gap)
            .justify_between()
            .center_y()
            .child(left)
            .children(trailing);
        let mut surface = self.surface(interactive).child(content);
        if let Some(below) = self.below.take() {
            surface = surface.child(below);
        }
        (self, surface)
    }

    pub fn build(self) -> El {
        let interactive = self.interactive;
        let (me, surface) = self.build_inner(interactive);
        me.outer(surface)
    }

    pub fn on_press<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> El {
        let (me, surface) = self.build_inner(true);
        me.outer(surface.on_press(f))
    }

    pub fn on_press_tx<S: 'static>(self, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        let (me, surface) = self.build_inner(true);
        me.outer(surface.on_press(f))
    }

    /// The row's words with `below` under them. Exo Cinema's settings use it (the kit is shared).
    pub fn build_stacked(mut self, below: El) -> El {
        let text_col = self.text_col();
        let _ = self.control.take();
        let interactive = self.interactive;
        let surface = self.surface(interactive).child(
            col()
                .w_full()
                .gap(if self.compact { SPACE_8 } else { SPACE_12 })
                .child(row().w_full().center_y().child(text_col))
                .child(below),
        );
        self.outer(surface)
    }
}

pub fn set_row(
    title: &str,
    subtitle: Option<&str>,
    error: Option<&str>,
    highlight: bool,
    control: El,
) -> El {
    ListRow::new(title)
        .detail(subtitle)
        .error(error)
        .highlight(highlight)
        .control(control)
        .build()
}

pub fn slider_control(track: El, value: impl Into<String>) -> El {
    row().gap(SPACE_16).center_y().child(track).child(
        row()
            .w(scaled(SLIDER_VALUE_W))
            .justify_end()
            .center_y()
            .child(
                text(value.into())
                    .font(type_tabular(type_control()))
                    .color(FG),
            ),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Neutral,
}

impl Tone {
    pub fn color(self) -> Color {
        match self {
            Self::Good => good(),
            Self::Warn => warn(),
            Self::Bad => bad(),
            Self::Neutral => fg_tertiary(),
        }
    }
}

pub fn status_dot(tone: Tone, size: f32, ring: Option<(f32, Color)>) -> El {
    status_dot_color(tone.color(), size, ring)
}

pub fn status_dot_color(color: Color, size: f32, ring: Option<(f32, Color)>) -> El {
    let mut dot = el().size(size, size).radius(RADIUS_PILL).fill(color);
    if let Some((ring_w, ring_color)) = ring
        && ring_w > 0.0
    {
        dot = dot.outline(ring_w, 0.0, ring_color);
    }
    dot
}

pub fn status_text(label: String, tone: Tone) -> El {
    if tone == Tone::Neutral {
        return text(label).font(type_control()).color(fg_tertiary());
    }
    row()
        .gap(INLINE_GAP)
        .center_y()
        .child(status_dot(tone, 7.0, None))
        .child(
            text(label)
                .font(rune::TextStyle {
                    weight: 400.0,
                    ..type_control()
                })
                .color(fg_secondary()),
        )
}

pub fn status_line(label: impl Into<String>, tone: Tone) -> El {
    text(label.into())
        .font(crate::tokens::type_detail())
        .color(match tone {
            Tone::Neutral | Tone::Good => fg_tertiary(),
            other => other.color(),
        })
}

pub type ModalCloseCb<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

pub struct ModalHost<S: 'static> {
    key: String,
    label: Option<String>,
    title: Option<String>,
    max_w: f32,
    max_h: Option<f32>,
    material: Material,
    ground: Ground,
    radius: Option<f32>,
    click_outside: bool,
    extra_live: Vec<String>,
    return_focus: Option<String>,
    header: Option<El>,
    footer: Option<El>,
    pad_x: f32,
    pad_y: f32,
    gap: f32,
    children: Vec<El>,
    close: ModalCloseCb<S>,
}

impl<S: 'static> ModalHost<S> {
    pub fn new(key: impl Into<String>, close: impl Fn(&mut S) + 'static) -> Self {
        Self::new_tx(key, move |s: &mut S, _| close(s))
    }

    pub fn new_tx(key: impl Into<String>, close: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        Self {
            key: key.into(),
            label: None,
            title: None,
            max_w: scaled(520.0),
            max_h: None,
            material: Material::Dialog,
            ground: Ground::Void,
            radius: None,
            click_outside: true,
            extra_live: Vec::new(),
            return_focus: None,
            header: None,
            footer: None,
            pad_x: SHEET_PAD,
            pad_y: 24.0,
            gap: 12.0,
            children: Vec::new(),
            close: Rc::new(close),
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn width(mut self, max_w: f32) -> Self {
        self.max_w = max_w;
        self
    }

    pub fn max_h(mut self, max_h: f32) -> Self {
        self.max_h = Some(max_h);
        self
    }

    pub fn material(mut self, material: Material) -> Self {
        self.material = material;
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = Some(radius);
        self
    }

    pub fn click_outside(mut self, enabled: bool) -> Self {
        self.click_outside = enabled;
        self
    }

    pub fn live<K: Into<String>>(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.extra_live.extend(keys.into_iter().map(Into::into));
        self
    }

    pub fn return_focus(mut self, key: impl Into<String>) -> Self {
        self.return_focus = Some(key.into());
        self
    }

    pub fn header(mut self, header: El) -> Self {
        self.header = Some(header);
        self
    }

    pub fn footer(mut self, footer: El) -> Self {
        self.footer = Some(footer);
        self
    }

    pub fn body_padding(mut self, pad_x: f32, pad_y: f32) -> Self {
        self.pad_x = pad_x;
        self.pad_y = pad_y;
        self
    }

    pub fn body_gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn child(mut self, child: El) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = El>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn build(self) -> El {
        let radius = self.radius.unwrap_or(self.material.radius());
        let aria_label = self
            .label
            .or_else(|| self.title.clone())
            .unwrap_or_else(|| self.key.clone());
        let ground = if self.material.floats() {
            Ground::Glass
        } else {
            Ground::Raised
        };
        let header = match self.header {
            Some(h) => Some(h),
            None => self.title.map(|t| {
                let on_close = Rc::clone(&self.close);
                row()
                    .w_full()
                    .pl(self.pad_x)
                    .pr(self.pad_x)
                    .pt(SHEET_PAD)
                    .gap(SPACE_12)
                    .center_y()
                    .justify_between()
                    .child(
                        text(t)
                            .font(type_dialog_title())
                            .color(FG)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        IconBtn::new(
                            BtnKind::Plain,
                            format!("{}-close", self.key),
                            "Close dialog",
                            icon_close(20.0, FG),
                        )
                        .ground(ground)
                        .on_press_tx(move |s: &mut S, tx| on_close(s, tx)),
                    )
            }),
        };
        let scroll_body = col()
            .key(format!("{}-scroll", self.key))
            .w_full()
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_fade(page_scroll_fade())
            .child(
                col()
                    .w_full()
                    .px(self.pad_x)
                    .py(self.pad_y)
                    .gap(self.gap)
                    .children(self.children),
            )
            .exo_scroll_bar();
        let mut live_keys: Vec<String> = Vec::with_capacity(1 + self.extra_live.len());
        live_keys.push("top-bar".into());
        live_keys.extend(self.extra_live);
        let dismiss = Rc::clone(&self.close);
        let mut card = apply_sheet_motion(
            col()
                .key(self.key.clone())
                .role("dialog")
                .label(aria_label)
                .w_full()
                .max_w(self.max_w)
                .shrink()
                .min_h(0.0)
                .hit()
                .cursor(Cursor::Default)
                .modal_tx(self.click_outside, move |s: &mut S, tx| dismiss(s, tx))
                .modal_live(live_keys)
                .modal_scrim(scrim_fill()),
        );
        if let Some(mh) = self.max_h {
            card = card.max_h(mh);
        }
        if let Some(rf) = self.return_focus {
            card = card.focus_return(rf);
        }
        card = material(
            card,
            self.material.shaped(Shape::Radius(radius)),
            self.ground,
        );
        if let Some(h) = header {
            card = card.child(h);
        }
        card = card.child(scroll_body);
        if let Some(f) = self.footer {
            card = card.child(f);
        }
        col()
            .key(format!("{}-host", self.key))
            .pin(Some(0.0), Some(TOP_BAR_H), Some(0.0), Some(0.0))
            .padding(PAGE_X * 0.6)
            .center()
            .transition(glass_host_transition())
            // Invisible holder: it appears at once, the card and dim inside fade themselves.
            .motion_intent(rune::MotionIntent::CUT)
            .child(card)
    }
}

pub fn modal_host<S: 'static>(
    key: impl Into<String>,
    close: impl Fn(&mut S) + 'static,
) -> ModalHost<S> {
    ModalHost::new(key, close)
}

pub fn close_group<S: 'static>(
    key: impl Into<String>,
    label: impl Into<String>,
    on_close: impl Fn(&mut S) + 'static,
) -> El {
    IconBtn::quiet(key, label, icon_close(16.0, FG))
        .tip("Close (Esc)")
        .on_press(on_close)
}

pub fn sheet_header(title: impl Into<String>, aside: Option<El>, actions: Vec<El>) -> El {
    row()
        .w_full()
        .px(SHEET_HEAD_X)
        .pt(SHEET_HEAD_TOP)
        .pb(SHEET_HEAD_BOTTOM)
        .gap(CONTROL_GAP)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(LABEL_VALUE_GAP)
                .center_y()
                .child(
                    text(title.into())
                        .font(type_page_title())
                        .color(FG)
                        .role("heading")
                        .truncate(),
                )
                .children(aside),
        )
        .children(actions)
}

pub struct ConfirmDialog<S: 'static> {
    key: String,
    title: String,
    body: Option<String>,
    cancel: String,
    action: String,
    destructive: bool,
    ground: Ground,
    on_cancel: ModalCloseCb<S>,
    on_confirm: ModalCloseCb<S>,
}

impl<S: 'static> ConfirmDialog<S> {
    pub fn new(
        key: impl Into<String>,
        title: impl Into<String>,
        action: impl Into<String>,
        on_cancel: impl Fn(&mut S, &mut Tx) + 'static,
        on_confirm: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            body: None,
            cancel: "Cancel".into(),
            action: action.into(),
            destructive: false,
            ground: Ground::Void,
            on_cancel: Rc::new(on_cancel),
            on_confirm: Rc::new(on_confirm),
        }
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn cancel_label(mut self, label: impl Into<String>) -> Self {
        self.cancel = label.into();
        self
    }

    pub fn destructive(mut self, on: bool) -> Self {
        self.destructive = on;
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn build(self) -> El {
        let key = self.key.clone();
        let dismiss = Rc::clone(&self.on_cancel);
        let card = apply_sheet_motion(self.card())
            .modal_tx(true, move |s: &mut S, tx| dismiss(s, tx))
            .modal_live(["top-bar"])
            .modal_scrim(scrim_fill());
        col()
            .key(format!("{key}-host"))
            .pin(Some(0.0), Some(TOP_BAR_H), Some(0.0), Some(0.0))
            .padding(PAGE_X)
            .center()
            .transition(glass_host_transition())
            // Invisible holder: it appears at once, the card and dim inside fade themselves.
            .motion_intent(rune::MotionIntent::CUT)
            .child(card)
    }

    pub fn card(self) -> El {
        let cancel = Rc::clone(&self.on_cancel);
        let confirm = Rc::clone(&self.on_confirm);
        let action_btn = if self.destructive {
            Btn::destructive(format!("{}-confirm", self.key), self.action)
        } else {
            Btn::floating_primary(format!("{}-confirm", self.key), self.action)
        };
        let mut content = col()
            .w_full()
            .pl(SHEET_PAD)
            .pr(SHEET_PAD)
            .pt(SHEET_PAD)
            .child(
                text(self.title.clone())
                    .font(type_dialog_title())
                    .color(FG)
                    .w_full()
                    .wrap(),
            );
        if let Some(b) = self.body {
            content = content.child(
                text(b)
                    .font(type_body())
                    .color(crate::glass::floating_ink(fg_secondary()))
                    .w_full()
                    .wrap()
                    .mt(SPACE_8),
            );
        }
        material(
            col()
                .key(self.key.clone())
                .role("alertdialog")
                .label(self.title)
                .w_full()
                .max_w(DIALOG_MAX_W)
                .hit()
                .cursor(Cursor::Default)
                .on_key(|_s: &mut S, ev, tx| ev.key == rune::Key::Enter && tx.key_repeat()),
            Material::Dialog,
            self.ground,
        )
        .child(content)
        .child(
            row()
                .w_full()
                .px(SHEET_PAD)
                .pt(SPACE_24)
                .pb(SHEET_PAD)
                .gap(ACTION_GAP)
                .justify_end()
                .center_y()
                .child(
                    Btn::plain(format!("{}-cancel", self.key), self.cancel)
                        .on_press_tx(move |s: &mut S, tx| cancel(s, tx))
                        .on_key(|_s: &mut S, ev, tx| ev.key == rune::Key::Enter && tx.key_repeat()),
                )
                .child(
                    action_btn
                        .on_press_tx(move |s: &mut S, tx| confirm(s, tx))
                        .on_key(|_s: &mut S, ev, tx| ev.key == rune::Key::Enter && tx.key_repeat()),
                ),
        )
    }
}

pub struct Toast {
    key: String,
    title: String,
    detail: Option<String>,
    icon: Option<El>,
    action: Option<El>,
    body: Option<String>,
    note: Option<String>,
    trailing: Vec<El>,
    below: Option<El>,
    main: Option<Box<dyn FnOnce(El) -> El>>,
    wrapping: bool,
    alone: bool,
}

impl Toast {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            detail: None,
            icon: None,
            action: None,
            body: None,
            note: None,
            trailing: Vec::new(),
            below: None,
            main: None,
            wrapping: false,
            alone: false,
        }
    }

    pub fn wrapping(mut self) -> Self {
        self.wrapping = true;
        self
    }

    pub fn alone(mut self) -> Self {
        self.alone = true;
        self
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into()).filter(|s| !s.is_empty());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into()).filter(|s| !s.is_empty());
        self
    }

    pub fn trailing(mut self, trailing: El) -> Self {
        self.trailing.push(trailing);
        self
    }

    pub fn below(mut self, below: El) -> Self {
        self.below = Some(below);
        self
    }

    pub fn main(mut self, wire: impl FnOnce(El) -> El + 'static) -> Self {
        self.main = Some(Box::new(wire));
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, icon: El) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn action(mut self, action: El) -> Self {
        self.action = Some(action);
        self
    }

    pub fn build(self) -> El {
        let title = text(self.title.clone())
            .font(rune::TextStyle {
                weight: 500.0,
                ..type_body()
            })
            .color(FG);
        let title = if self.wrapping && self.body.is_none() && self.detail.is_none() {
            title.w_full().wrap()
        } else {
            title.truncate()
        };
        let mut head = row().w_full().min_w(0.0).center_y().child(title);
        if let Some(d) = self.detail {
            head = head.child(
                text(format!(" · {d}"))
                    .font(rune::TextStyle {
                        weight: 500.0,
                        ..type_control()
                    })
                    .color(fg_tertiary())
                    .truncate(),
            );
        }
        let eyebrow = self.note.clone().filter(|_| self.alone).map(|note| {
            text(note)
                .font(crate::tokens::type_detail())
                .color(fg_secondary())
                .truncate()
        });
        if let Some(note) = self.note.filter(|_| !self.alone) {
            head = head.child(
                text(note)
                    .font(crate::tokens::type_detail())
                    .color(fg_tertiary())
                    .grow(1.0)
                    .min_w(0.0)
                    .ml(CONTROL_GAP)
                    .truncate(),
            );
        }
        let has_body = self.body.is_some();
        let words = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(SPACE_2)
            .children(eyebrow)
            .child(head)
            .children(self.body.map(|body| {
                let body = text(body).font(type_body()).color(fg_secondary());
                if self.alone {
                    body.truncate()
                } else {
                    body.w_full().wrap()
                }
            }));
        let two_lines = has_body || self.below.is_some() || self.main.is_some();
        let mut main = row()
            .grow(1.0)
            .min_w(0.0)
            .gap(SPACE_12)
            .center_y()
            .children(self.icon)
            .child(words);
        if let Some(wire) = self.main {
            main = wire(main);
        }
        let has_trailing = !self.trailing.is_empty();
        let line = row()
            .w_full()
            .min_h(TOAST_H)
            .pl(TOAST_PAD_X)
            .pr(if has_trailing { SPACE_12 } else { TOAST_PAD_X })
            .py(if two_lines { TOAST_PAD_Y } else { SPACE_8 })
            .gap(if self.action.is_some() {
                ACTION_GAP
            } else {
                CONTROL_GAP
            })
            .center_y()
            .child(main)
            .children(self.action)
            .children(self.trailing);
        let line = if self.alone { line.grow(1.0) } else { line };
        let card = col()
            .key(self.key)
            .role("status")
            .label(self.title)
            .radius(RADIUS_RAISED)
            .clip_rounded(RADIUS_RAISED)
            .fill(BG)
            .box_shadow(rune::Shadow {
                spread: 1.0,
                color: hairline_strong(),
                inset: true,
                ..rune::Shadow::default()
            });
        card.child(line).children(
            self.below
                .map(|below| el().w_full().px(TOAST_PAD_X).pb(TOAST_PAD_Y).child(below)),
        )
    }
}

pub fn toast_action(key: impl Into<String>, label: impl Into<String>, destructive: bool) -> Btn {
    let b = if destructive {
        Btn::destructive(key, label)
    } else {
        Btn::plain(key, label)
    };
    b.compact()
}

pub fn stack(gap: Space) -> El {
    col().w_full().gap(gap.px())
}

pub fn cluster(gap: Space) -> El {
    row().center_y().gap(gap.px())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentAlign {
    Start,
    Center,
}

pub struct ContentColumn {
    key: Option<String>,
    max_w: f32,
    align: ContentAlign,
    gap: Space,
    children: Vec<El>,
}

impl ContentColumn {
    pub fn new(max_w: f32) -> Self {
        Self {
            key: None,
            max_w,
            align: ContentAlign::Center,
            gap: Space::None,
            children: Vec::new(),
        }
    }

    pub fn reading() -> Self {
        Self::new(READING_MAX_W).start()
    }

    pub fn standard() -> Self {
        Self::new(CONTENT_MAX_W)
    }

    pub fn wide() -> Self {
        Self::new(WIDE_MAX_W)
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn align(mut self, align: ContentAlign) -> Self {
        self.align = align;
        self
    }

    pub fn start(mut self) -> Self {
        self.align = ContentAlign::Start;
        self
    }

    pub fn center(mut self) -> Self {
        self.align = ContentAlign::Center;
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn child(mut self, child: El) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = El>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn build(self) -> El {
        let mut inner = col()
            .w_full()
            .max_w(scaled(self.max_w))
            .min_w(0.0)
            .gap(self.gap.px())
            .children(self.children);
        if let Some(k) = self.key {
            inner = inner.key(k);
        }
        match self.align {
            ContentAlign::Center => row().w_full().justify_center().child(inner),
            ContentAlign::Start => col().w_full().child(inner),
        }
    }
}

pub fn split_should_stack(avail_w: f32, stack_below: f32) -> bool {
    avail_w.is_finite() && stack_below.is_finite() && avail_w < stack_below
}

pub struct TwoColSplit {
    key: Option<String>,
    avail_w: f32,
    stack_below: f32,
    gap: Space,
    stack_gap: Space,
    primary_ratio: f32,
    secondary_ratio: f32,
    fixed_primary: Option<f32>,
    fixed_secondary: Option<f32>,
    primary: El,
    secondary: El,
}

impl TwoColSplit {
    pub fn new(avail_w: f32, primary: El, secondary: El) -> Self {
        Self {
            key: None,
            avail_w,
            stack_below: SPLIT_STACK_BELOW,
            gap: Space::SPLIT,
            stack_gap: Space::SECTION_COMPACT,
            primary_ratio: 1.0,
            secondary_ratio: 1.0,
            fixed_primary: None,
            fixed_secondary: None,
            primary,
            secondary,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn stack_below(mut self, width: f32) -> Self {
        self.stack_below = width;
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn stack_gap(mut self, gap: Space) -> Self {
        self.stack_gap = gap;
        self
    }

    pub fn ratio(mut self, primary: f32, secondary: f32) -> Self {
        self.primary_ratio = if primary.is_finite() && primary > 0.0 {
            primary
        } else {
            1.0
        };
        self.secondary_ratio = if secondary.is_finite() && secondary > 0.0 {
            secondary
        } else {
            1.0
        };
        self
    }

    pub fn fixed_primary(mut self, width: f32) -> Self {
        self.fixed_primary = Some(width);
        self
    }

    pub fn fixed_secondary(mut self, width: f32) -> Self {
        self.fixed_secondary = Some(width);
        self
    }

    pub fn is_stacked(&self) -> bool {
        split_should_stack(self.avail_w, self.stack_below)
    }

    pub fn build(self) -> El {
        let mut root = if self.is_stacked() {
            col()
                .w_full()
                .gap(self.stack_gap.px())
                .child(col().w_full().min_w(0.0).child(self.primary))
                .child(col().w_full().min_w(0.0).child(self.secondary))
        } else {
            let left = match self.fixed_primary {
                Some(w) => col().w(w).min_w(0.0).child(self.primary),
                None => col()
                    .w(0.0)
                    .grow(self.primary_ratio)
                    .min_w(0.0)
                    .child(self.primary),
            };
            let right = match self.fixed_secondary {
                Some(w) => col().w(w).min_w(0.0).child(self.secondary),
                None => col()
                    .w(0.0)
                    .grow(self.secondary_ratio)
                    .min_w(0.0)
                    .child(self.secondary),
            };
            row()
                .w_full()
                .items_start()
                .gap(self.gap.px())
                .child(left)
                .child(right)
        };
        if let Some(k) = self.key {
            root = root.key(k);
        }
        root
    }
}

enum SectionKind {
    Titled,
    Counted(Option<String>),
    Shelf,
}

pub struct Section {
    key: Option<String>,
    title: String,
    title_key: Option<String>,
    kind: SectionKind,
    action: Option<El>,
    body_gap: Space,
    children: Vec<El>,
}

impl Section {
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            key: None,
            title: title.into(),
            title_key: None,
            kind: SectionKind::Titled,
            action: None,
            body_gap: Space::LIST_ROW,
            children: Vec::new(),
        }
    }

    pub fn counted(title: impl Into<String>, count: Option<impl Into<String>>) -> Self {
        Self {
            key: None,
            title: title.into(),
            title_key: None,
            kind: SectionKind::Counted(count.map(Into::into)),
            action: None,
            body_gap: Space::LIST_ROW,
            children: Vec::new(),
        }
    }

    pub fn shelf(title: impl Into<String>) -> Self {
        Self {
            key: None,
            title: title.into(),
            title_key: None,
            kind: SectionKind::Shelf,
            action: None,
            body_gap: Space::S16,
            children: Vec::new(),
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn title_key(mut self, key: impl Into<String>) -> Self {
        self.title_key = Some(key.into());
        self
    }

    pub fn action(mut self, action: El) -> Self {
        self.action = Some(action);
        self
    }

    pub fn action_opt(mut self, action: Option<El>) -> Self {
        self.action = action;
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.body_gap = gap;
        self
    }

    pub fn child(mut self, child: El) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = El>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn build(self) -> El {
        let (head, head_gap) = match self.kind {
            SectionKind::Titled => {
                let h = match self.title_key {
                    Some(tk) => section_head_keyed(tk, self.title, self.action),
                    None => section_head(self.title, self.action),
                };
                (h, SECTION_HEAD_TO_ROWS)
            }
            SectionKind::Counted(count) => {
                let mut h = section_head_count(self.title, count.as_deref());
                if let Some(tk) = self.title_key {
                    h = h.key(tk);
                }
                (h, SECTION_HEAD_TO_ROWS)
            }
            SectionKind::Shelf => {
                let mut h = shelf_head(self.title, self.action);
                if let Some(tk) = self.title_key {
                    h = h.key(tk);
                }
                (h, SHELF_HEAD_TO_CONTENT)
            }
        };
        let mut root = col().w_full().gap(head_gap).child(head);
        if !self.children.is_empty() {
            root = root.child(
                col()
                    .w_full()
                    .gap(self.body_gap.px())
                    .children(self.children),
            );
        }
        if let Some(k) = self.key {
            root = root.key(k);
        }
        root
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBottom {
    Standard,
    Dock,
}

impl PageBottom {
    pub const fn px(self) -> f32 {
        match self {
            Self::Standard => PAGE_BOTTOM,
            Self::Dock => DOCK_CLEARANCE,
        }
    }
}

pub struct PageScaffold {
    key: Option<String>,
    scroll_y: Option<Rc<std::cell::Cell<f32>>>,
    scroll_key: Option<String>,
    scroll_margin: f32,
    window_w: f32,
    top_inset: f32,
    title: Option<PageTitle>,
    bottom: PageBottom,
    content_column: Option<(f32, ContentAlign)>,
    gap: Space,
    children: Vec<El>,
}

impl PageScaffold {
    pub fn new(window_w: f32) -> Self {
        Self {
            key: None,
            scroll_key: None,
            scroll_margin: 0.0,
            scroll_y: None,
            window_w,
            top_inset: 0.0,
            title: None,
            bottom: PageBottom::Standard,
            content_column: None,
            gap: Space::SECTION,
            children: Vec::new(),
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn scroll_key(mut self, key: impl Into<String>) -> Self {
        self.scroll_key = Some(key.into());
        self
    }

    pub fn scroll_margin(mut self, pts: f32) -> Self {
        self.scroll_margin = pts.max(0.0);
        self
    }

    pub fn track_scroll_y(mut self, offset: Rc<std::cell::Cell<f32>>) -> Self {
        self.scroll_y = Some(offset);
        self
    }

    pub fn title(mut self, title: PageTitle) -> Self {
        self.title = Some(title);
        self
    }

    pub fn top_inset(mut self, already_inset: f32) -> Self {
        self.top_inset = if already_inset.is_finite() {
            already_inset.max(0.0)
        } else {
            0.0
        };
        self
    }

    pub fn bottom(mut self, bottom: PageBottom) -> Self {
        self.bottom = bottom;
        self
    }

    pub fn content_column(mut self, max_w: f32, align: ContentAlign) -> Self {
        self.content_column = Some((max_w, align));
        self
    }

    pub fn gap(mut self, gap: Space) -> Self {
        self.gap = gap;
        self
    }

    pub fn child(mut self, child: El) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = El>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn build(self) -> El {
        let gutter = room_gutter(self.window_w);
        let body = stack(self.gap).children(self.children);
        let (top_pad, inner_content) = match self.title {
            Some(title) => {
                let title_el = title.from_top_inset(self.top_inset).build();
                let stacked = col()
                    .w_full()
                    .gap(TITLE_TO_CONTENT_GAP)
                    .child(title_el)
                    .child(body);
                (0.0, stacked)
            }
            None => {
                let pt = (TOP_BAR_ROOM_INSET - self.top_inset).max(0.0);
                (pt, body)
            }
        };
        let framed = match self.content_column {
            Some((max_w, align)) => ContentColumn::new(max_w)
                .align(align)
                .child(inner_content)
                .build(),
            None => inner_content,
        };
        let mut page = col()
            .w_full()
            .px(gutter)
            .pt(top_pad)
            .pb(self.bottom.px())
            .child(framed);
        if let Some(sk) = self.scroll_key {
            let mut scroll = col()
                .key(sk)
                .w_full()
                .h_full()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_resize_proportion(true)
                .scroll_fade(if self.top_inset >= TOP_BAR_H {
                    page_scroll_fade()
                } else {
                    room_scroll_fade()
                })
                .scroll_margin(self.scroll_margin.max(TOP_BAR_ROOM_INSET - self.top_inset))
                .child(page);
            if let Some(offset) = self.scroll_y {
                scroll = scroll.on_scroll_offset(move |pos| offset.set(pos.offset[1]));
            }
            scroll = scroll.exo_page_scroll_bar();
            if let Some(k) = self.key {
                scroll = col().key(k).w_full().h_full().min_h(0.0).child(scroll);
            }
            scroll
        } else {
            if let Some(k) = self.key {
                page = page.key(k);
            }
            page
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::search_field;
    use crate::tokens::CONTROL_H;
    use rune::{Cx, Env, Runtime, TextEdit};

    #[derive(Default)]
    struct Demo {
        closed: u32,
        opened: u32,
        query: TextEdit,
    }

    const SEARCH_H: f32 = 40.0;

    fn view(s: &Demo, _cx: &mut Cx<Demo>) -> El {
        col()
            .w(480.0)
            .child(sheet_header(
                "Downloads",
                None,
                vec![close_group("close", "Close downloads", |s: &mut Demo| {
                    s.closed += 1;
                })],
            ))
            .child(
                Toast::new("toast", "Updating Control")
                    .note("2 min left")
                    .body(
                        "Exo restarts the download if the connection drops, from where it stopped.",
                    )
                    .trailing(el().key("toast-end").size(24.0, 24.0))
                    .below(el().key("toast-below").w_full().h(4.0))
                    .main(|main| {
                        main.key("toast-main")
                            .role("button")
                            .label("Updating Control, open downloads")
                            .hit()
                            .on_press(|s: &mut Demo| s.opened += 1)
                    })
                    .build(),
            )
            .child(
                search_field("find", &s.query, "Search settings")
                    .height(SEARCH_H)
                    .build(),
            )
    }

    fn rect(rt: &Runtime<Demo>, key: &str) -> [f32; 4] {
        rt.presented(key).unwrap_or_else(|| panic!("{key}")).0
    }

    fn press(rt: &mut Runtime<Demo>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.2);
    }

    #[test]
    fn sheet_header_toast_and_tall_search_hold_their_shape_and_act() {
        let mut rt = Runtime::new(Demo::default(), view, (480.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.1);

        let elements = rt.elements();
        let title = elements
            .iter()
            .find(|e| e.role == "heading")
            .expect("sheet title");
        assert!(
            (title.rect[0] - SHEET_HEAD_X).abs() < 0.5,
            "{:?}",
            title.rect
        );
        let close = rect(&rt, "close");
        assert!(
            (480.0 - (close[0] + close[2]) - SHEET_HEAD_X).abs() < 0.5,
            "{close:?}"
        );
        let button = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("close"))
            .expect("close button");
        assert_eq!(button.label.as_deref(), Some("Close downloads"));

        let toast = rect(&rt, "toast");
        for key in ["toast-end", "toast-below", "toast-main"] {
            let part = rect(&rt, key);
            assert!(
                part[0] >= toast[0] - 0.5
                    && part[0] + part[2] <= toast[0] + toast[2] + 0.5
                    && part[1] >= toast[1] - 0.5
                    && part[1] + part[3] <= toast[1] + toast[3] + 0.5,
                "{key} {part:?} leaves {toast:?}"
            );
        }
        assert!(
            toast[3] > TOAST_H,
            "a body makes the toast taller: {toast:?}"
        );
        let input = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("find"))
            .expect("search input");
        let pill = &elements[input.parent.expect("search pill")];
        assert!((pill.rect[3] - SEARCH_H).abs() < 0.5, "{:?}", pill.rect);

        assert_eq!(button.help.as_deref(), Some("Close (Esc)"));
        assert!(
            (close[2] - CONTROL_H).abs() < 0.5 && (close[3] - CONTROL_H).abs() < 0.5,
            "close is an icon circle: {close:?}"
        );

        press(&mut rt, "close");
        press(&mut rt, "toast-main");
        assert_eq!((rt.state.closed, rt.state.opened), (1, 1));
    }

    #[test]
    fn layout_helpers_enforce_scale_gutters_splits_and_max_widths() {
        fn scaffold_view(size: &(f32, f32), _: &mut Cx<(f32, f32)>) -> El {
            let vw = size.0;
            let avail = (vw - room_gutter(vw) * 2.0).min(CONTENT_MAX_W);
            col().w_full().child(
                PageScaffold::new(vw)
                    .key("page-root")
                    .title(
                        PageTitle::new("Library")
                            .key("page-title")
                            .title_key("page-title-text"),
                    )
                    .content_column(CONTENT_MAX_W, ContentAlign::Center)
                    .bottom(PageBottom::Dock)
                    .child(
                        Section::shelf("Featured")
                            .key("sec-shelf")
                            .title_key("sec-shelf-head")
                            .child(
                                TwoColSplit::new(
                                    avail,
                                    el().key("split-a").w_full().h(40.0),
                                    el().key("split-b").w_full().h(40.0),
                                )
                                .key("split-root")
                                .build(),
                            )
                            .build(),
                    )
                    .child(
                        Section::titled("Details")
                            .key("sec-titled")
                            .title_key("sec-titled-head")
                            .child(
                                cluster(Space::ACTION)
                                    .key("act-cluster")
                                    .child(el().key("c1").size(80.0, 36.0))
                                    .child(el().key("c2").size(80.0, 36.0)),
                            )
                            .build(),
                    )
                    .build(),
            )
        }

        for (vw, vh, want_stacked, want_col_w) in [
            (1000.0, 720.0, true, 1000.0 - room_gutter(1000.0) * 2.0),
            (1280.0, 720.0, false, 1152.0),
            (1920.0, 1080.0, false, 1280.0),
            (2560.0, 1440.0, false, 1280.0),
            (3440.0, 1440.0, false, 1280.0),
        ] {
            let mut rt = Runtime::new((vw, vh), scaffold_view, (vw, vh), Env::new(true, 1.0));
            rt.frame(0.0);
            rt.settle_all();
            rt.frame(0.1);

            let title = rt.presented("page-title-text").expect("title").0;
            assert!(
                (title[1] - PAGE_TITLE_TOP).abs() <= 0.5,
                "vw={vw}: title y={} != {PAGE_TITLE_TOP}",
                title[1]
            );
            let title_box = rt.presented("page-title").expect("title box").0;
            let shelf = rt.presented("sec-shelf").expect("shelf").0;
            assert!(
                (shelf[1] - (title_box[1] + title_box[3]) - TITLE_TO_CONTENT_GAP).abs() <= 0.5,
                "vw={vw}: title-to-content gap mismatch: title={title_box:?} shelf={shelf:?}"
            );
            assert!(
                (shelf[2] - want_col_w).abs() <= 1.0,
                "vw={vw}: shelf width {} != {want_col_w}",
                shelf[2]
            );
            let want_x = ((vw - want_col_w) * 0.5).max(room_gutter(vw));
            assert!(
                (shelf[0] - want_x).abs() <= 1.0,
                "vw={vw}: shelf x {} != {want_x}",
                shelf[0]
            );

            let a = rt.presented("split-a").expect("split-a").0;
            let b = rt.presented("split-b").expect("split-b").0;
            if want_stacked {
                assert!(b[1] > a[1] + a[3], "vw={vw}: expected stacked split");
                assert!((b[1] - (a[1] + a[3]) - Space::SECTION_COMPACT.px()).abs() <= 0.5);
            } else {
                assert!((a[1] - b[1]).abs() <= 0.5, "vw={vw}: expected side-by-side");
                assert!((b[0] - (a[0] + a[2]) - Space::SPLIT.px()).abs() <= 0.5);
            }

            let c1 = rt.presented("c1").expect("c1").0;
            let c2 = rt.presented("c2").expect("c2").0;
            assert!((c2[0] - (c1[0] + c1[2]) - Space::ACTION.px()).abs() <= 0.5);

            let shelf_head_r = rt.presented("sec-shelf-head").expect("shelf head").0;
            let split_root = rt.presented("split-root").expect("split root").0;
            assert!(
                (split_root[1] - (shelf_head_r[1] + shelf_head_r[3]) - SHELF_HEAD_TO_CONTENT).abs()
                    <= 0.5,
                "shelf head to content must be {SHELF_HEAD_TO_CONTENT}"
            );

            let titled = rt.presented("sec-titled").expect("titled").0;
            let page = rt.presented("page-root").expect("page root").0;
            assert!(
                (page[3] - (titled[1] + titled[3]) - DOCK_CLEARANCE).abs() <= 1.0,
                "dock clearance bottom mismatch: page={page:?} titled={titled:?}"
            );
        }

        assert!(split_should_stack(959.0, SPLIT_STACK_BELOW));
        assert!(!split_should_stack(960.0, SPLIT_STACK_BELOW));
    }

    #[test]
    fn titleless_page_scaffold_starts_at_bar_inset_and_start_aligned_column_keeps_gutter() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            PageScaffold::new(2560.0)
                .content_column(READING_MAX_W, ContentAlign::Start)
                .child(el().key("first").w_full().h(40.0))
                .build()
        }
        let mut rt = Runtime::new((), view, (2560.0, 1440.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.1);
        let first = rt.presented("first").expect("first").0;
        assert!((first[0] - room_gutter(2560.0)).abs() <= 0.5);
        assert!((first[1] - TOP_BAR_ROOM_INSET).abs() <= 0.5);
        assert!((first[2] - READING_MAX_W).abs() <= 0.5);
    }
}
