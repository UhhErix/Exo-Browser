#[allow(unused_imports)]
use crate::components::{apply_popover_motion, hover_mark_anim, selection_pill};
use crate::icons::{icon_check, icon_chevron_right};
use crate::layout::compact_scroll_fade;
use crate::material::{Ground, Material, Shape, material};
use crate::scrollbar::ExoScrollBar;
use crate::tokens::{
    BG, FG, INSET_X, MENU_PAD, MENU_ROW_GAP, MENU_ROW_H, MENU_ROW_PAD_X, MOTION_FAST,
    PALETTE_COVER_H, PALETTE_COVER_W, PALETTE_FOOT_H, PALETTE_QUERY_H, PALETTE_ROW_H,
    PALETTE_SECTION_H, PALETTE_TILE, PRESSED_ALPHA, RADIUS_PALETTE_TILE, RADIUS_PILL,
    RADIUS_RAISED, SPACE_2, SPACE_4, SPACE_8, SPACE_12, SPACE_16, SPACE_24, TRANSPARENT, bad,
    fg_quiet, fg_secondary, fg_tertiary, floating_row_selection, hairline, palette_tile_fill,
    pressed_ink, selected_row_fill, selected_row_hover, track_fill, type_caption, type_control,
    type_label, type_menu, type_row_title, type_section,
};
use rune::{
    Align, Color, Cursor, El, Key, Pixels, ScrollSpec, Side, SurfaceFit, Tx, Vec2, col, el, row,
    text,
};
use std::rc::Rc;

pub type MenuAction<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

pub enum MenuAnchor {
    Point(f32, f32),
    Element {
        key: String,
        side: Side,
        align: Align,
        gap: f32,
    },
}

pub struct MenuItem<S: 'static> {
    pub key: String,
    pub label: String,
    pub subtitle: Option<String>,
    pub icon: Option<El>,
    pub trailing_icon: Option<El>,
    pub hint: Option<String>,
    pub checked: bool,
    checkable: bool,
    checkbox: bool,
    pub danger: bool,
    pub disabled: bool,
    pub on_select: Option<MenuAction<S>>,
    pub submenu: Option<Vec<MenuEntry<S>>>,
}

impl<S: 'static> MenuItem<S> {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            subtitle: None,
            icon: None,
            trailing_icon: None,
            hint: None,
            checked: false,
            checkable: false,
            checkbox: false,
            danger: false,
            disabled: false,
            on_select: None,
            submenu: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn checkbox(mut self) -> Self {
        self.checkbox = true;
        self
    }

    pub fn icon(mut self, ic: El) -> Self {
        self.icon = Some(ic);
        self
    }

    pub fn trailing_icon(mut self, ic: El) -> Self {
        self.trailing_icon = Some(ic);
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self.checkable = true;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_select(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn submenu(mut self, items: Vec<MenuEntry<S>>) -> Self {
        self.submenu = Some(items);
        self
    }
}

pub type MenuDismissCb<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
pub type MenuSubmenuCb<S> = Rc<dyn Fn(&mut S, Option<usize>, &mut Tx)>;
type SubmenuBranch<S> = (String, Vec<MenuEntry<S>>);

pub enum MenuEntry<S: 'static> {
    Item(Box<MenuItem<S>>),
    Row(El, f32),
    Separator,
    Section(String),
}

impl<S: 'static> MenuEntry<S> {
    pub fn item(item: MenuItem<S>) -> Self {
        Self::Item(Box::new(item))
    }
}

pub struct ContextMenuSpec<S: 'static> {
    pub id: String,
    pub anchor: MenuAnchor,
    pub width: f32,
    pub open_submenu: Option<usize>,
    pub return_focus: Option<String>,
    pub gamepad_focus: bool,
    pub entries: Vec<MenuEntry<S>>,
    pub on_dismiss: MenuDismissCb<S>,
    pub on_submenu: MenuSubmenuCb<S>,
}

thread_local! {
    static MENU_ROOM: std::cell::Cell<Option<(f32, f32)>> = const { std::cell::Cell::new(None) };
}

#[must_use = "the room holds only while the scope is alive"]
pub struct MenuRoomScope {
    previous: Option<(f32, f32)>,
}

impl MenuRoomScope {
    pub fn enter(top: f32, bottom: f32) -> Self {
        let room = (top.is_finite() && bottom.is_finite() && bottom > top).then_some((top, bottom));
        Self {
            previous: MENU_ROOM.with(|r| r.replace(room)),
        }
    }
}

impl Drop for MenuRoomScope {
    fn drop(&mut self) {
        MENU_ROOM.with(|r| r.set(self.previous));
    }
}

pub fn menu_room() -> Option<(f32, f32)> {
    MENU_ROOM.with(|r| r.get())
}

pub const MENU_SEPARATOR_H: f32 = 9.0;

#[derive(Clone, Copy)]
pub struct MenuStyle {
    pub row_h: f32,
    pub fill: Option<Color>,
    pub pad: f32,
    pub separator_h: f32,
}

impl MenuStyle {
    pub const fn standard() -> Self {
        Self {
            row_h: MENU_ROW_H,
            fill: None,
            pad: MENU_PAD,
            separator_h: MENU_SEPARATOR_H,
        }
    }
}

thread_local! {
    static MENU_STYLE: std::cell::RefCell<MenuStyle> = const { std::cell::RefCell::new(MenuStyle::standard()) };
}

pub fn menu_style() -> MenuStyle {
    MENU_STYLE.with(|s| *s.borrow())
}

pub struct MenuStyleScope(MenuStyle);

impl MenuStyleScope {
    pub fn enter(style: MenuStyle) -> Self {
        MENU_STYLE.with(|s| Self(s.replace(style)))
    }
}

impl Drop for MenuStyleScope {
    fn drop(&mut self) {
        MENU_STYLE.with(|s| *s.borrow_mut() = self.0);
    }
}

pub fn menu_height<S>(entries: &[MenuEntry<S>]) -> f32 {
    let style = menu_style();
    let row_h = style.row_h;
    2.0 * style.pad
        + entries
            .iter()
            .map(|e| match e {
                MenuEntry::Separator => style.separator_h,
                MenuEntry::Row(_, h) => *h,
                MenuEntry::Section(_) | MenuEntry::Item(_) => row_h,
            })
            .sum::<f32>()
}

fn sanitize_anchor(anchor: MenuAnchor) -> MenuAnchor {
    match anchor {
        MenuAnchor::Point(x, y) => MenuAnchor::Point(
            if x.is_finite() { x } else { 0.0 },
            if y.is_finite() { y } else { 0.0 },
        ),
        other => other,
    }
}

pub fn place_in_room(
    anchor: MenuAnchor,
    width: f32,
    height: f32,
    rect_of: impl Fn(&str) -> Option<[f32; 4]>,
) -> MenuAnchor {
    let Some((top, bottom)) = menu_room() else {
        return sanitize_anchor(anchor);
    };
    if !top.is_finite() || !bottom.is_finite() || bottom <= top {
        return sanitize_anchor(anchor);
    }
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
    let h = height.min(bottom - top);
    let (r, side, align, gap) = match &anchor {
        MenuAnchor::Point(x, y) => ([*x, *y, *x, *y], Side::Bottom, Align::Start, 1.0),
        MenuAnchor::Element {
            key,
            side,
            align,
            gap,
        } => match (side, rect_of(key)) {
            (Side::Top | Side::Bottom, Some([x, y, w, rh])) => {
                ([x, y, x + w, y + rh], *side, *align, *gap)
            }
            _ => return anchor,
        },
    };
    let gap = if gap.is_finite() { gap } else { 0.0 };
    let below = r[3] + gap;
    let above = r[1] - gap;
    let fits_below = below.is_finite() && below >= top && below + h <= bottom;
    let fits_above = above.is_finite() && above - h >= top && above <= bottom;
    let keep = match side {
        Side::Bottom => fits_below,
        _ => fits_above,
    };
    if keep && r[0].is_finite() && r[1].is_finite() {
        return anchor;
    }
    let raw_x = match align {
        Align::Start => r[0],
        Align::Center => (r[0] + r[2] - width) * 0.5,
        Align::End => r[2] - width,
    };
    let x = if raw_x.is_finite() { raw_x } else { 0.0 };
    let max_y = (bottom - h).max(top);
    let y = if fits_below {
        below
    } else if fits_above {
        above - h
    } else if below.is_finite() {
        below.clamp(top, max_y)
    } else {
        top
    };
    MenuAnchor::Point(x, y - 1.0)
}

fn fit_room(menu: El) -> El {
    match menu_room() {
        Some((top, bottom)) => menu.max_h(bottom - top),
        None => menu,
    }
}

pub fn menu_surface(key: String, width: f32, origin: Vec2, rows: Vec<El>) -> El {
    let style = menu_style();
    let scroll = col()
        .key(format!("{key}-scroll"))
        .w_full()
        .min_h(0.0)
        .shrink()
        .padding(style.pad)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_fade(compact_scroll_fade())
        .children(rows)
        .exo_scroll_bar();
    let surface = col()
        .key(key)
        .min_w(width)
        .min_h(0.0)
        .hit()
        .cursor(Cursor::Default)
        .child(scroll);
    let surface = material(surface, Material::Smoke, Ground::current());
    apply_popover_motion(surface, origin)
}

pub fn menu_hint(hint: impl Into<String>) -> El {
    text(hint.into())
        .font(type_label())
        .color(crate::glass::floating_ink(fg_secondary()))
}

pub fn menu_separator() -> El {
    let sep_pad_y = (menu_style().separator_h - 1.0) * 0.5;
    el().w_full()
        .py(sep_pad_y)
        .px(MENU_ROW_PAD_X)
        .child(el().w_full().h(1.0).fill(hairline()))
        .a11y_hidden()
}

pub fn menu_section_label(title: impl Into<String>) -> El {
    el().w_full()
        .px(MENU_ROW_PAD_X)
        .pt(SPACE_8)
        .pb(SPACE_4)
        .child(
            text(title.into())
                .font(rune::TextStyle {
                    weight: 600.0,
                    ..type_label()
                })
                .color(crate::glass::floating_ink(fg_tertiary())),
        )
}

pub fn palette_section_label(title: impl Into<String>) -> El {
    row()
        .w_full()
        .h(PALETTE_SECTION_H)
        .px(INSET_X)
        .center_y()
        .child(
            text(title.into())
                .font(type_section())
                .color(crate::glass::floating_ink(fg_secondary())),
        )
}

pub fn palette_sheet_size(w: f32, h: f32) -> (f32, f32) {
    use crate::tokens::{
        PALETTE_GROWTH, PALETTE_MAX_H_MAX, PALETTE_TOP_GAP, PALETTE_W, PALETTE_W_MAX, TOP_BAR_H,
        room_gutter, scaled,
    };
    let width = if w.is_finite() && w > 0.0 {
        (w * PALETTE_GROWTH)
            .clamp(scaled(PALETTE_W), scaled(PALETTE_W_MAX))
            .min((w - 2.0 * room_gutter(w)).max(1.0))
    } else {
        scaled(PALETTE_W_MAX)
    };
    let cap = scaled(PALETTE_MAX_H_MAX);
    let height = if h.is_finite() && h > 0.0 {
        cap.min((h - TOP_BAR_H - PALETTE_TOP_GAP - SPACE_16).max(1.0))
    } else {
        cap
    };
    (width, height)
}

pub fn palette_list_room(sheet_h: f32) -> f32 {
    (sheet_h - PALETTE_QUERY_H - PALETTE_FOOT_H - 2.0 * MENU_PAD - 2.0).max(0.0)
}

pub fn palette_row_height() -> f32 {
    PALETTE_ROW_H.max(crate::scaled(40.0) + SPACE_8)
}

pub fn palette_results_height<'a>(room: f32, groups: impl IntoIterator<Item = &'a str>) -> f32 {
    let row = palette_row_height();
    let mut previous = "";
    let mut fit = 0.0;
    for group in groups {
        let section = if previous == group {
            0.0
        } else {
            PALETTE_SECTION_H
        };
        let next = fit + section + row;
        if next > room {
            break;
        }
        fit = next;
        previous = group;
    }
    if fit > 0.0 { fit } else { room }
}

pub fn palette_query<S: 'static>(key: &'static str, input: El, clear: Option<El>) -> El {
    row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(SPACE_12)
        .center_y()
        .cursor(Cursor::Text)
        .hit()
        .on_background_press(move |_: &mut S, tx: &mut Tx| tx.focus(key, false))
        .child(crate::icon_search(22.0, fg_secondary()).a11y_hidden())
        .child(input)
        .children(clear)
}

fn palette_key_hint(keys: El, label: &'static str) -> El {
    row()
        .gap(SPACE_8)
        .center_y()
        .child(keys)
        .child(text(label).font(type_caption()).color(fg_secondary()))
}

fn palette_hint(keys: &'static str, label: &'static str) -> El {
    palette_key_hint(
        text(keys)
            .font(rune::TextStyle {
                weight: 600.0,
                ..type_caption()
            })
            .color(FG),
        label,
    )
}

fn palette_footer(width: f32, extra: Option<(&'static str, &'static str)>) -> El {
    let arrows = row()
        .center_y()
        .child(crate::icon_arrow_up(14.0, FG))
        .child(crate::icon_arrow_down(14.0, FG));
    let roomy = width >= crate::scaled(460.0);
    row()
        .key("palette-foot")
        .w_full()
        .h(PALETTE_FOOT_H)
        .px(SPACE_24)
        .gap(if roomy { SPACE_24 } else { SPACE_12 })
        .center_y()
        .a11y_hidden()
        .children((width >= crate::scaled(312.0)).then(|| palette_key_hint(arrows, "move")))
        .child(palette_hint("Enter", "open"))
        .child(palette_hint("Esc", "close"))
        .children(extra.filter(|_| roomy).map(|(keys, label)| {
            row()
                .grow(1.0)
                .min_w(0.0)
                .justify_end()
                .child(palette_hint(keys, label))
        }))
}

pub fn palette_sheet(key: impl rune::IntoMemoKey, width: f32, query: El, body: El) -> El {
    palette_sheet_with_hint(key, width, query, body, Some((">", "actions")))
}

pub fn palette_sheet_with_hint(
    key: impl rune::IntoMemoKey,
    width: f32,
    query: El,
    body: El,
    extra: Option<(&'static str, &'static str)>,
) -> El {
    let surface = Material::Dialog.shaped(Shape::Radius(RADIUS_RAISED));
    material(
        col()
            .key(key)
            .role("dialog")
            .w(width)
            .max_w(width)
            .min_h(0.0)
            .hit()
            .cursor(Cursor::Default),
        surface,
        Ground::Void,
    )
    .child(
        row()
            .w_full()
            .h(PALETTE_QUERY_H)
            .px(SPACE_24)
            .gap(SPACE_16)
            .center_y()
            .child(query),
    )
    .child(el().w_full().h(1.0).fill(hairline()).a11y_hidden())
    .child(col().w_full().padding(MENU_PAD).min_h(0.0).child(body))
    .child(el().w_full().h(1.0).fill(hairline()).a11y_hidden())
    .child(palette_footer(width, extra))
}

pub fn palette_tile(icon: El) -> El {
    el().size(PALETTE_TILE, PALETTE_TILE)
        .radius(RADIUS_PALETTE_TILE)
        .fill(palette_tile_fill())
        .center()
        .child(icon)
}

pub fn palette_cover(art: &Pixels) -> El {
    el().size(PALETTE_COVER_W, PALETTE_COVER_H)
        .radius(RADIUS_PALETTE_TILE)
        .clip_rounded(RADIUS_PALETTE_TILE)
        .pixels_fit(art, SurfaceFit::Fill)
}

pub fn palette_row_with_action(
    key: impl rune::IntoMemoKey,
    leading: El,
    label: impl Into<String>,
    subtitle: Option<String>,
    action: Option<&str>,
    selected: bool,
) -> El {
    palette_result(key, leading, label.into(), subtitle, action, None, selected)
}

pub fn palette_result(
    key: impl rune::IntoMemoKey,
    leading: El,
    label: String,
    subtitle: Option<String>,
    action: Option<&str>,
    shortcut: Option<&str>,
    selected: bool,
) -> El {
    let title_style = if selected {
        rune::TextStyle {
            weight: 600.0,
            ..type_row_title()
        }
    } else {
        type_row_title()
    };
    let text_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(SPACE_2)
        .child(text(label.clone()).font(title_style).color(FG).truncate())
        .children(subtitle.map(|sub| {
            text(sub)
                .font(crate::type_detail())
                .color(if selected {
                    fg_quiet()
                } else {
                    crate::glass::floating_ink(fg_secondary())
                })
                .truncate()
        }));
    let (enter, exit) = hover_mark_anim();
    let mut node = row()
        .key(key)
        .role("option")
        .label(label)
        .checked(selected)
        .w_full()
        .h(palette_row_height())
        .px(SPACE_16)
        .gap(SPACE_12)
        .center_y()
        .radius(RADIUS_PILL)
        .fill(TRANSPARENT)
        .hover(TRANSPARENT)
        .press_color(if selected { fg_quiet() } else { pressed_ink() })
        .hit()
        .cursor(Cursor::Pointer)
        .hover_group_pointer()
        .hover_motion(enter, exit)
        .press_motion(enter, exit);
    if selected {
        let (fill, hover) = if crate::glass::floats() {
            floating_row_selection()
        } else {
            (selected_row_fill(), selected_row_hover())
        };
        node = node.child(selection_pill(
            el().key("palette-selected-pill-bg")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(RADIUS_PILL)
                .fill(fill)
                .group_fill(hover)
                .inert()
                .a11y_hidden(),
            "palette-selected-pill",
        ));
    }
    node = node
        .child(
            el().size(PALETTE_TILE, PALETTE_TILE)
                .center()
                .child(leading),
        )
        .child(text_col)
        .children(
            shortcut
                .filter(|s| !s.is_empty())
                .map(|s| menu_hint(s).max_w(168.0).truncate()),
        );
    if !selected {
        node = node.hover(crate::glass_hover_fill());
    } else if shortcut.is_none() {
        let mut right = row().gap(SPACE_8).center_y();
        if let Some(verb) = action {
            right = right.child(text(verb).font(type_control()).color(FG));
        }
        right = right.child(crate::icon_chevron_right(16.0, fg_quiet()).a11y_hidden());
        node = node.child(right);
    }
    node
}

fn first_enabled_key<S: 'static>(entries: &[MenuEntry<S>]) -> Option<String> {
    entries.iter().find_map(|entry| match entry {
        MenuEntry::Item(item) if !item.disabled => Some(item.key.clone()),
        _ => None,
    })
}

struct MenuRowOpts {
    open_submenu: Option<usize>,
    gamepad_focus: bool,
    is_submenu: bool,
    parent_trigger_key: Option<String>,
}

fn build_menu_rows<S: 'static>(
    entries: Vec<MenuEntry<S>>,
    opts: MenuRowOpts,
    on_dismiss: &MenuDismissCb<S>,
    on_submenu: &MenuSubmenuCb<S>,
) -> (Vec<El>, Option<SubmenuBranch<S>>) {
    let MenuRowOpts {
        open_submenu,
        gamepad_focus,
        is_submenu,
        parent_trigger_key,
    } = opts;
    let has_icon_col = entries.iter().any(|e| match e {
        MenuEntry::Item(item) => item.icon.is_some(),
        _ => false,
    });

    let mut rows = Vec::with_capacity(entries.len());
    let mut active_sub: Option<SubmenuBranch<S>> = None;

    for (idx, entry) in entries.into_iter().enumerate() {
        match entry {
            MenuEntry::Row(node, _) => {
                rows.push(node);
            }
            MenuEntry::Separator => {
                rows.push(menu_separator());
            }
            MenuEntry::Section(title) => {
                rows.push(menu_section_label(title));
            }
            MenuEntry::Item(item) => {
                let MenuItem {
                    key,
                    label,
                    subtitle,
                    icon: item_icon,
                    trailing_icon,
                    hint,
                    checked,
                    checkable,
                    checkbox,
                    danger,
                    disabled,
                    on_select,
                    submenu,
                } = *item;

                let has_sub = submenu.is_some();
                let is_sub_open = !is_submenu && has_sub && open_submenu == Some(idx);
                let first_sub_key = submenu.as_deref().and_then(first_enabled_key);

                if is_sub_open && let Some(sub_entries) = submenu {
                    active_sub = Some((key.clone(), sub_entries));
                }

                let (enter, exit) = hover_mark_anim();
                let row_radius = RADIUS_PILL;
                let text_color = if danger { bad() } else { FG };

                let mut item_row = row()
                    .key(key.clone())
                    .role("menuitem")
                    .label(label.clone())
                    .w_full()
                    .min_h(menu_style().row_h)
                    .px(MENU_ROW_PAD_X)
                    .gap(MENU_ROW_GAP)
                    .center_y()
                    .radius(row_radius)
                    .hit()
                    .disabled(disabled)
                    .focusable(!disabled)
                    .cursor(if disabled {
                        Cursor::NotAllowed
                    } else {
                        Cursor::Pointer
                    })
                    .fill(TRANSPARENT)
                    .motion(MOTION_FAST);

                if checkable || checked {
                    item_row = item_row.checked(checked);
                }

                if !disabled {
                    let _ = gamepad_focus;
                    let hover = crate::tokens::hover_fill();
                    item_row = item_row
                        .press_on_down()
                        .fill(if is_sub_open { hover } else { TRANSPARENT })
                        .hover(hover)
                        .press(hover)
                        .press_color(if danger {
                            bad().alpha(PRESSED_ALPHA)
                        } else {
                            pressed_ink()
                        })
                        .hover_motion(enter, exit)
                        .press_motion(enter, exit);
                    item_row = crate::focus::focus_rings(item_row, row_radius);

                    if has_sub {
                        let on_sub_hover = Rc::clone(on_submenu);
                        item_row = item_row.on_hover_change(move |s: &mut S, hovering, tx| {
                            if hovering {
                                on_sub_hover(s, Some(idx), tx);
                            }
                        });
                        let on_sub_press = Rc::clone(on_submenu);
                        let sub_focus = first_sub_key.clone();
                        item_row = item_row.on_press(move |s: &mut S, tx: &mut Tx| {
                            on_sub_press(s, Some(idx), tx);
                            if let Some(ref k) = sub_focus {
                                tx.focus(k.clone(), tx.by_keys() || tx.focus_visible());
                            }
                        });
                        let on_sub_key = Rc::clone(on_submenu);
                        let sub_focus_key = first_sub_key;
                        item_row = item_row.on_key(move |s: &mut S, ev, tx| {
                            if ev.key == Key::Right {
                                on_sub_key(s, Some(idx), tx);
                                if let Some(ref k) = sub_focus_key {
                                    tx.focus(k.clone(), true);
                                }
                                return true;
                            }
                            false
                        });
                    } else {
                        if !is_submenu {
                            let on_sub_close = Rc::clone(on_submenu);
                            item_row = item_row.on_hover_change(move |s: &mut S, hovering, tx| {
                                if hovering {
                                    on_sub_close(s, None, tx);
                                }
                            });
                        } else if let Some(ref trigger_k) = parent_trigger_key {
                            let on_sub_close = Rc::clone(on_submenu);
                            let back_key = trigger_k.clone();
                            item_row = item_row.on_key(move |s: &mut S, ev, tx| {
                                if ev.key == Key::Left {
                                    on_sub_close(s, None, tx);
                                    tx.focus(back_key.clone(), true);
                                    return true;
                                }
                                false
                            });
                        }
                        if let Some(action) = on_select {
                            let dismiss = Rc::clone(on_dismiss);
                            item_row = item_row.on_press(move |s: &mut S, tx: &mut Tx| {
                                dismiss(s, tx);
                                action(s, tx);
                            });
                        }
                    }
                } else {
                    item_row = item_row.on_hover(|_: &mut S| {});
                }

                let row_ink = if disabled {
                    crate::glass::floating_ink(fg_tertiary())
                } else {
                    text_color
                };
                if has_icon_col {
                    let mut slot = el().key(format!("{key}-icon")).size(16.0, 16.0).center();
                    if let Some(ic) = item_icon {
                        slot = slot.child(if disabled { ic.color(row_ink) } else { ic });
                    }
                    item_row = item_row.child(slot);
                }

                let label_block = match subtitle {
                    Some(sub) => col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(SPACE_2)
                        .child(
                            text(label)
                                .font(type_menu())
                                .color(row_ink)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(
                            text(sub)
                                .font(type_label())
                                .color(if danger && !disabled {
                                    bad()
                                } else {
                                    crate::glass::floating_ink(fg_tertiary())
                                })
                                .min_w(0.0)
                                .truncate(),
                        ),
                    None => col().grow(1.0).min_w(0.0).gap(SPACE_2).child(
                        text(label)
                            .font(type_menu())
                            .color(row_ink)
                            .min_w(0.0)
                            .truncate(),
                    ),
                };
                item_row = item_row.child(label_block);

                if let Some(h) = hint {
                    item_row = item_row.child(menu_hint(h));
                }
                if let Some(tic) = trailing_icon {
                    item_row = item_row.child(el().size(16.0, 16.0).center().child(tic));
                }
                if checkbox {
                    let box_fill = if checked {
                        FG
                    } else if crate::glass::floats() {
                        TRANSPARENT
                    } else {
                        BG
                    };
                    let mark = if checked {
                        Some(crate::icons::icon_check(13.0, BG))
                    } else {
                        None
                    };
                    let mut slot = el()
                        .key(format!("{key}-check"))
                        .size(16.0, 16.0)
                        .radius(4.0)
                        .fill(box_fill)
                        .center();
                    if !checked {
                        slot = slot.box_shadow(rune::Shadow {
                            spread: 1.5,
                            color: track_fill(),
                            inset: true,
                            ..rune::Shadow::default()
                        });
                    }
                    if let Some(mark) = mark {
                        slot = slot.child(mark);
                    }
                    item_row = item_row.child(slot);
                } else if checked {
                    item_row = item_row.child(icon_check(16.0, FG));
                }
                if has_sub {
                    item_row = item_row.child(icon_chevron_right(
                        16.0,
                        crate::glass::floating_ink(fg_secondary()),
                    ));
                }

                rows.push(item_row);
            }
        }
    }

    (rows, active_sub)
}

pub fn context_menu_layers<S: 'static>(spec: ContextMenuSpec<S>) -> Vec<El> {
    build_context_menu_layers(spec, &[])
}

pub fn context_menu_layers_live<S: 'static>(
    spec: ContextMenuSpec<S>,
    live_keys: &[&str],
) -> Vec<El> {
    build_context_menu_layers(spec, live_keys)
}

fn build_context_menu_layers<S: 'static>(spec: ContextMenuSpec<S>, live_keys: &[&str]) -> Vec<El> {
    let ContextMenuSpec {
        id,
        anchor,
        width,
        open_submenu,
        return_focus,
        gamepad_focus,
        entries,
        on_dismiss,
        on_submenu,
    } = spec;

    let mut menu_nodes = Vec::with_capacity(3);
    let anchor = place_in_room(anchor, width, menu_height(&entries), |_| None);

    let (anchor_key, side, align, gap, origin) = match anchor {
        MenuAnchor::Point(x, y) => {
            let pt_key = format!("{id}-anchor-pt-{}-{}", x.round() as i32, y.round() as i32);
            menu_nodes.push(el().key(pt_key.clone()).absolute(x, y).size(0.0, 0.0));
            (pt_key, Side::Bottom, Align::Start, 1.0, Vec2::new(0.0, 0.0))
        }
        MenuAnchor::Element {
            key,
            side,
            align,
            gap,
        } => {
            let origin = match align {
                Align::End => Vec2::new(1.0, 0.0),
                Align::Center => Vec2::new(0.5, 0.0),
                Align::Start => Vec2::new(0.0, 0.0),
            };
            (key, side, align, gap, origin)
        }
    };

    let (rows, active_sub) = build_menu_rows(
        entries,
        MenuRowOpts {
            open_submenu,
            gamepad_focus,
            is_submenu: false,
            parent_trigger_key: None,
        },
        &on_dismiss,
        &on_submenu,
    );

    let mut main_menu = fit_room(menu_surface(format!("{id}-menu"), width, origin, rows))
        .raise()
        .role("menu")
        .focus_group()
        .anchored_fit(anchor_key, side, align, gap);

    if let Some(ref rf) = return_focus {
        main_menu = main_menu.focus_return(rf.clone());
    }

    menu_nodes.push(main_menu);

    if let Some((trigger_key, sub_entries)) = active_sub {
        let (sub_rows, _) = build_menu_rows(
            sub_entries,
            MenuRowOpts {
                open_submenu: None,
                gamepad_focus,
                is_submenu: true,
                parent_trigger_key: Some(trigger_key.clone()),
            },
            &on_dismiss,
            &on_submenu,
        );
        let sub_menu = fit_room(menu_surface(
            format!("{id}-submenu"),
            // As wide as the menu it comes from: its rows keep their labels and hints whole.
            width,
            Vec2::new(0.0, 0.0),
            sub_rows,
        ))
        .raise()
        .role("menu")
        .focus_group();
        // Beside the menu when a side has room for it whole; in a window too narrow for that it
        // drops under its row, over the rows below (squeezed beside the menu, it cut its labels).
        let beside = match (
            rune::memo::window_layout(&format!("{id}-menu")),
            rune::memo::window_width(),
        ) {
            (Some([x, _, w, _]), Some(ww)) if ww > 0.0 && w > 0.0 => {
                x - 4.0 - width >= 8.0 || x + w + 4.0 + width <= ww - 8.0
            }
            _ => true,
        };
        let sub_menu = if beside {
            sub_menu.anchored_fit(trigger_key, Side::Right, Align::Start, 4.0)
        } else {
            sub_menu.anchored_fit(trigger_key, Side::Bottom, Align::End, 2.0)
        };
        menu_nodes.push(sub_menu);
    }

    let dismiss_modal = Rc::clone(&on_dismiss);
    let mut root = el()
        .key(format!("{id}-root"))
        .absolute(0.0, 0.0)
        .size(0.0, 0.0)
        .transition(crate::components::glass_host_transition())
        // Invisible holder: it appears at once, the card and dim inside fade themselves.
        .motion_intent(rune::MotionIntent::CUT)
        .modal_tx(true, move |s: &mut S, tx| dismiss_modal(s, tx))
        .modal_wheel_outside(true);
    if !live_keys.is_empty() {
        root = root.modal_live(live_keys.iter().copied());
    }
    let root = root.children(menu_nodes);
    vec![root]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::PALETTE_W;
    use rune::{Cx, Env, Runtime};

    struct MenuDemo {
        point: Option<(f32, f32)>,
    }

    fn demo_view(s: &MenuDemo, _cx: &mut Cx<MenuDemo>) -> El {
        let mut root = el().w_full().h_full();
        if let Some((x, y)) = s.point {
            let entries = vec![
                MenuEntry::item(MenuItem::new("copy", "Copy")),
                MenuEntry::item(MenuItem::new("open", "Open")),
            ];
            let layers = context_menu_layers(ContextMenuSpec {
                id: "test-ctx".into(),
                anchor: MenuAnchor::Point(x, y),
                width: 200.0,
                open_submenu: None,
                return_focus: None,
                gamepad_focus: false,
                entries,
                on_dismiss: Rc::new(|st: &mut MenuDemo, _| st.point = None),
                on_submenu: Rc::new(|_: &mut MenuDemo, _, _| {}),
            });
            root = root.children(layers);
        }
        root
    }

    #[test]
    fn point_menu_reopening_at_new_coords_anchors_to_new_position() {
        let mut rt = Runtime::new(
            MenuDemo {
                point: Some((120.0, 140.0)),
            },
            demo_view,
            (1920.0, 1080.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let (first_rect, _) = rt.presented("test-ctx-menu").expect("first menu");
        assert!(
            (first_rect[0] - 120.0).abs() < 24.0 && (first_rect[1] - 140.0).abs() < 24.0,
            "first menu should open at (120, 140), got {first_rect:?}"
        );

        rt.update(|s, _| s.point = Some((980.0, 460.0)));
        rt.frame(2.0 / 60.0);
        rt.settle_all();
        rt.frame(3.0 / 60.0);
        let (second_rect, _) = rt.presented("test-ctx-menu").expect("second menu");
        assert!(
            (second_rect[0] - 980.0).abs() < 24.0 && (second_rect[1] - 460.0).abs() < 24.0,
            "relocated menu should anchor at (980, 460), not stick to old point: {second_rect:?}"
        );
    }

    fn palette_view(_: &(), _cx: &mut Cx<()>) -> El {
        el().w_full().h_full().child(palette_sheet(
            "test-palette",
            PALETTE_W,
            row().child(text("Search")),
            col().w_full().child(palette_row_with_action(
                "test-palette-row",
                palette_tile(el().size(16.0, 16.0)),
                "Open settings",
                None,
                None,
                false,
            )),
        ))
    }

    #[test]
    fn palette_results_end_on_complete_rows_and_keep_the_header_clear() {
        let groups = ["Go to", "Go to", "Actions", "Actions"];
        let row = palette_row_height();
        let one = PALETTE_SECTION_H + row;
        let two = one + row;
        assert_eq!(palette_results_height(two + PALETTE_SECTION_H, groups), two);
        assert_eq!(palette_results_height(two + one, groups), two + one);
        assert_eq!(palette_results_height(row * 2.5, [""; 5]), row * 2.0);
        for w in [320.0, 640.0, 960.0, 1600.0, 3840.0] {
            for h in [320.0, 400.0, 720.0, 1080.0] {
                let (width, height) = palette_sheet_size(w, h);
                assert!(
                    width < w && height <= h - crate::TOP_BAR_H - crate::PALETTE_TOP_GAP - SPACE_16
                );
                assert!(palette_list_room(height) >= row);
            }
        }
    }

    #[test]
    fn palette_sheet_is_a_floating_dialog_with_square_leading_tiles() {
        let mut rt = Runtime::new((), palette_view, (900.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        let sheet = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("test-palette"))
            .expect("palette sheet");
        assert_eq!(sheet.role, "dialog");
        assert_eq!(sheet.radius, RADIUS_RAISED);
        assert!((sheet.rect[2] - PALETTE_W).abs() < 0.5, "{:?}", sheet.rect);
        let tile = rt
            .elements()
            .into_iter()
            .find(|e| e.radius == RADIUS_PALETTE_TILE)
            .expect("leading tile");
        assert_eq!([tile.rect[2], tile.rect[3]], [PALETTE_TILE, PALETTE_TILE]);
        let (row, _) = rt.presented("test-palette-row").expect("row");
        assert!((row[3] - PALETTE_ROW_H).abs() < 0.5, "{row:?}");
    }

    fn tall_view(_: &(), _cx: &mut Cx<()>) -> El {
        let entries = (0..40)
            .map(|i| MenuEntry::item(MenuItem::new(format!("tall-item-{i}"), format!("Item {i}"))))
            .collect();
        el().w_full()
            .h_full()
            .children(context_menu_layers(ContextMenuSpec {
                id: "tall-ctx".into(),
                anchor: MenuAnchor::Point(600.0, 400.0),
                width: 220.0,
                open_submenu: None,
                return_focus: None,
                gamepad_focus: false,
                entries,
                on_dismiss: Rc::new(|_: &mut (), _| {}),
                on_submenu: Rc::new(|_: &mut (), _, _| {}),
            }))
    }

    #[test]
    fn menu_taller_than_window_fits_inside_it_and_scrolls_to_its_last_item() {
        let (w, h) = (1280.0, 800.0);
        let mut rt = Runtime::new((), tall_view, (w, h), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let (menu, opacity) = rt.presented("tall-ctx-menu").expect("tall menu");
        assert!(opacity > 0.99, "menu must settle opaque: {opacity}");
        assert!(
            menu[1] >= 0.0 && menu[1] + menu[3] <= h + 0.5,
            "menu must stay inside the {h}pt window: {menu:?}"
        );
        assert!(menu[3] > 200.0, "menu collapsed: {menu:?}");
        let inside = |r: [f32; 4]| r[1] >= menu[1] - 0.5 && r[1] + r[3] <= menu[1] + menu[3] + 0.5;
        let (first, _) = rt.presented("tall-item-0").expect("first item");
        assert!(
            inside(first),
            "first item visible before scrolling: {first:?}"
        );
        let (last, _) = rt.presented("tall-item-39").expect("last item");
        assert!(
            !inside(last),
            "40 items must overflow an {h}pt window: {last:?}"
        );

        let (cx, cy) = (menu[0] + menu[2] / 2.0, menu[1] + menu[3] / 2.0);
        rt.pointer_move(cx, cy);
        for i in 0..40 {
            rt.wheel(cx, cy, -240.0);
            rt.frame((2 + i) as f64 / 60.0);
        }
        rt.settle_all();
        rt.frame(1.0);
        let (menu_after, _) = rt
            .presented("tall-ctx-menu")
            .expect("tall menu after scroll");
        let (last, _) = rt
            .presented("tall-item-39")
            .expect("last item after scroll");
        assert!(
            last[1] >= menu_after[1] - 0.5
                && last[1] + last[3] <= menu_after[1] + menu_after[3] + 0.5
                && last[1] + last[3] <= h,
            "last item must be reachable by scrolling: item {last:?} menu {menu_after:?}"
        );
        assert!(
            rt.contains(
                "tall-item-39",
                last[0] + last[2] / 2.0,
                last[1] + last[3] / 2.0
            ),
            "last item must take the pointer once scrolled into view"
        );
    }

    #[test]
    fn context_menu_layers_dismisses_on_outside_click_and_wheel() {
        let mut rt = Runtime::new(
            MenuDemo {
                point: Some((300.0, 240.0)),
            },
            demo_view,
            (1280.0, 800.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.settle_all();
        assert!(rt.presented("test-ctx-menu").is_some());

        rt.pointer_down(40.0, 40.0);
        rt.pointer_up(40.0, 40.0);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        assert!(
            rt.state.point.is_none(),
            "clicking outside context_menu_layers must dismiss it"
        );

        rt.update(|s, _| s.point = Some((300.0, 240.0)));
        rt.frame(2.0 / 60.0);
        rt.settle_all();
        assert!(rt.presented("test-ctx-menu").is_some());

        rt.wheel(40.0, 40.0, -120.0);
        rt.frame(3.0 / 60.0);
        rt.settle_all();
        assert!(
            rt.state.point.is_none(),
            "scrolling outside context_menu_layers must dismiss it"
        );
    }
}
