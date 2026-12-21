#[allow(unused_imports)]
use crate::components::{apply_popover_motion, hover_mark_anim};
use crate::icons::{icon_check, icon_chevron_right};
use crate::layout::compact_scroll_fade;
use crate::material::{Ground, Material, material};
use crate::scrollbar::ExoScrollBar;
use crate::tokens::{
    CONTROL_H, FG, HOVER_MARK_H, INLINE_GAP, MENU_PAD, MENU_ROW_GAP, MENU_ROW_H, MENU_ROW_PAD_X,
    MOTION_FAST, RADIUS_PILL, SPACE_8, TRANSPARENT, fg_tertiary, pressed_ink, scaled, type_control,
    type_menu,
};
use rune::{Align, Cursor, El, Key, ScrollSpec, Side, Tx, Vec2, col, el, row, text};
use std::rc::Rc;

pub struct SelectOption {
    pub value: String,
    pub label: String,
    pub icon: Option<El>,
    pub disabled: bool,
}

impl SelectOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            icon: None,
            disabled: false,
        }
    }

    pub fn icon(mut self, ic: El) -> Self {
        self.icon = Some(ic);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub type SelectPickCb<S> = Rc<dyn Fn(&mut S, &str, &mut Tx)>;
pub type SelectDismissCb<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

pub struct SelectTrigger {
    pub key: String,
    pub aria_label: String,
    pub display_label: String,
    pub leading_icon: Option<El>,
    pub open: bool,
    pub disabled: bool,
    pub gamepad_focus: bool,
    pub ground: Ground,
}

impl SelectTrigger {
    pub fn new(
        key: impl Into<String>,
        aria_label: impl Into<String>,
        display_label: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            aria_label: aria_label.into(),
            display_label: display_label.into(),
            leading_icon: None,
            open: false,
            disabled: false,
            gamepad_focus: false,
            ground: Ground::current(),
        }
    }

    pub fn leading(mut self, ic: Option<El>) -> Self {
        self.leading_icon = ic;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn gamepad_focus(mut self, gamepad_focus: bool) -> Self {
        self.gamepad_focus = gamepad_focus;
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn on_art(self, over_art: bool) -> Self {
        self.ground(Ground::from_media(over_art))
    }
}

pub fn select_trigger<S: 'static>(
    spec: SelectTrigger,
    on_toggle: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let SelectTrigger {
        key,
        aria_label,
        display_label,
        leading_icon,
        open,
        disabled,
        gamepad_focus,
        ground,
    } = spec;
    let _ = (gamepad_focus, ground);
    let (enter, exit) = hover_mark_anim();
    let mut trigger = row()
        .key(key)
        .role("combobox")
        .label(aria_label)
        .expanded(open)
        .h(CONTROL_H)
        .px(0.0)
        .gap(INLINE_GAP)
        .center_y()
        .radius(RADIUS_PILL)
        .fill(TRANSPARENT)
        .hit()
        .disabled(disabled)
        .focusable(!disabled)
        .cursor(if disabled {
            Cursor::NotAllowed
        } else {
            Cursor::Pointer
        })
        .motion(MOTION_FAST);

    if !disabled {
        let toggle_press = on_toggle.clone();
        let toggle_key = on_toggle;
        trigger = trigger
            .press_on_down()
            .hover_group_pointer()
            .hover(TRANSPARENT)
            .press(TRANSPARENT)
            .press_color(pressed_ink())
            .hover_motion(enter, exit)
            .press_motion(enter, exit)
            .child(
                el().pin(Some(0.0), None, Some(0.0), Some(2.0))
                    .h(HOVER_MARK_H)
                    .radius(HOVER_MARK_H * 0.5)
                    .fill(FG)
                    .inert()
                    .a11y_hidden()
                    .group_opacity(0.0, 1.0),
            )
            .on_press(move |s: &mut S, tx: &mut Tx| toggle_press(s, tx))
            .on_key(move |s: &mut S, ev, tx| {
                let is_space = matches!(&ev.key, Key::Text(t) if t == " ");
                if ev.mods == rune::Mods::default()
                    && (matches!(ev.key, Key::Down | Key::Up | Key::Enter) || is_space)
                {
                    if !tx.key_repeat() {
                        toggle_key(s, tx);
                    }
                    return true;
                }
                false
            });
        trigger = crate::focus::focus_rings(trigger, RADIUS_PILL);
    } else {
        trigger = trigger.on_hover(|_: &mut S| {});
    }

    let trigger_ink = if disabled { fg_tertiary() } else { FG };
    if let Some(ic) = leading_icon {
        trigger = trigger.child(if disabled { ic.color(trigger_ink) } else { ic });
    }

    trigger
        .child(
            text(display_label)
                .font(type_control())
                .color(trigger_ink)
                .min_w(0.0)
                .truncate(),
        )
        .child(icon_chevron_right(16.0, trigger_ink))
}

pub struct SelectMenuSpec<S: 'static> {
    pub id: String,
    pub trigger_key: String,
    pub selected: String,
    pub options: Vec<SelectOption>,
    pub width: f32,
    pub align: Align,
    pub gamepad_focus: bool,
    pub on_select: SelectPickCb<S>,
    pub on_dismiss: SelectDismissCb<S>,
}

pub fn select_menu_layers<S: 'static>(spec: SelectMenuSpec<S>) -> Vec<El> {
    let SelectMenuSpec {
        id,
        trigger_key,
        selected,
        options,
        width,
        align,
        gamepad_focus,
        on_select,
        on_dismiss,
    } = spec;

    let has_icon_col = options.iter().any(|o| o.icon.is_some());
    let origin = match align {
        Align::End => Vec2::new(1.0, 0.0),
        Align::Center => Vec2::new(0.5, 0.0),
        Align::Start => Vec2::new(0.0, 0.0),
    };

    let _ = gamepad_focus;
    let (enter, exit) = hover_mark_anim();
    let row_radius = RADIUS_PILL;
    let rows: Vec<El> = options
        .into_iter()
        .map(|opt| {
            let is_selected = opt.value == selected;
            let opt_key = format!("{id}-opt-{}", opt.value);
            let value = opt.value;
            let mut item = row()
                .key(opt_key)
                .role("option")
                .label(opt.label.clone())
                .checked(is_selected)
                .focus_selected(is_selected)
                .w_full()
                .min_h(MENU_ROW_H)
                .px(MENU_ROW_PAD_X)
                .gap(MENU_ROW_GAP)
                .center_y()
                .radius(row_radius)
                .hit()
                .disabled(opt.disabled)
                .focusable(!opt.disabled)
                .cursor(if opt.disabled {
                    Cursor::NotAllowed
                } else {
                    Cursor::Pointer
                })
                .fill(TRANSPARENT)
                .motion(MOTION_FAST);

            if !opt.disabled {
                let select_cb = Rc::clone(&on_select);
                let dismiss_cb = Rc::clone(&on_dismiss);
                item = item
                    .press_on_down()
                    .hover_group_pointer()
                    .hover(TRANSPARENT)
                    .press(TRANSPARENT)
                    .press_color(pressed_ink())
                    .hover_motion(enter, exit)
                    .press_motion(enter, exit)
                    .child(
                        el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                            .w(HOVER_MARK_H)
                            .py(SPACE_8)
                            .inert()
                            .a11y_hidden()
                            .group_opacity(0.0, 1.0)
                            .child(el().w_full().h_full().radius(HOVER_MARK_H * 0.5).fill(FG)),
                    )
                    .on_press(move |s: &mut S, tx: &mut Tx| {
                        select_cb(s, &value, tx);
                        dismiss_cb(s, tx);
                    });
                item = crate::focus::focus_rings(item, row_radius);
            } else {
                item = item.on_hover(|_: &mut S| {});
            }

            let opt_ink = if opt.disabled {
                crate::glass::floating_ink(fg_tertiary())
            } else {
                FG
            };
            if has_icon_col {
                let mut slot = el().size(16.0, 16.0).center();
                if let Some(ic) = opt.icon {
                    slot = slot.child(if opt.disabled { ic.color(opt_ink) } else { ic });
                }
                item = item.child(slot);
            }

            item = item.child(
                text(opt.label)
                    .font(type_menu())
                    .color(opt_ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );

            if is_selected {
                item = item.child(icon_check(16.0, FG));
            }
            item
        })
        .collect();

    let dismiss_modal = Rc::clone(&on_dismiss);
    let scroll_list = col()
        .key(format!("{id}-scroll"))
        .w_full()
        .max_h(scaled(380.0))
        .padding(MENU_PAD)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_fade(compact_scroll_fade())
        .children(rows)
        .exo_scroll_bar();
    let panel = apply_popover_motion(
        material(
            col()
                .key(format!("{id}-menu"))
                .role("listbox")
                .focus_group()
                .min_w(width)
                .hit()
                .cursor(Cursor::Default)
                .anchored_fit(trigger_key.clone(), Side::Bottom, align, 4.0)
                .modal_tx(true, move |s: &mut S, tx| dismiss_modal(s, tx))
                .modal_live(["top-bar"])
                .modal_wheel_outside(true)
                .focus_return(trigger_key)
                .child(scroll_list),
            Material::Smoke,
            Ground::Void,
        ),
        origin,
    )
    .raise();

    vec![panel]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    struct SelectDemo {
        open: bool,
        selected: String,
    }

    fn demo_view(s: &SelectDemo, _cx: &mut Cx<SelectDemo>) -> El {
        let mut root = el()
            .w_full()
            .h_full()
            .child(el().absolute(80.0, 80.0).child(select_trigger(
                SelectTrigger::new("demo-sel-trigger", "Choice", s.selected.clone()).open(s.open),
                |st: &mut SelectDemo, _| st.open = !st.open,
            )));
        if s.open {
            root = root.children(select_menu_layers(SelectMenuSpec {
                id: "demo-sel".into(),
                trigger_key: "demo-sel-trigger".into(),
                selected: s.selected.clone(),
                options: vec![
                    SelectOption::new("a", "Alpha"),
                    SelectOption::new("b", "Beta"),
                ],
                width: 180.0,
                align: Align::Start,
                gamepad_focus: false,
                on_select: Rc::new(|st: &mut SelectDemo, val, _| st.selected = val.into()),
                on_dismiss: Rc::new(|st: &mut SelectDemo, _| st.open = false),
            }));
        }
        root
    }

    #[test]
    fn select_menu_dismisses_on_trigger_toggle_outside_click_and_wheel() {
        let mut rt = Runtime::new(
            SelectDemo {
                open: false,
                selected: "a".into(),
            },
            demo_view,
            (900.0, 600.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.settle_all();

        let (tx, ty) = rt.find("demo-sel-trigger").expect("trigger");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);
        rt.settle_all();
        assert!(rt.state.open, "first click opens select menu");
        assert!(rt.presented("demo-sel-menu").is_some());

        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(2.0 / 60.0);
        rt.settle_all();
        assert!(
            !rt.state.open,
            "second click on select trigger must close the menu rather than reopening it"
        );

        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(3.0 / 60.0);
        rt.settle_all();
        assert!(rt.state.open);

        rt.pointer_down(700.0, 450.0);
        rt.pointer_up(700.0, 450.0);
        rt.frame(4.0 / 60.0);
        rt.settle_all();
        assert!(!rt.state.open, "outside click dismisses select menu");

        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(5.0 / 60.0);
        rt.settle_all();
        assert!(rt.state.open);

        rt.wheel(700.0, 450.0, -120.0);
        rt.frame(6.0 / 60.0);
        rt.settle_all();
        assert!(!rt.state.open, "outside scroll dismisses select menu");
    }
}
