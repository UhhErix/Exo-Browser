use crate::tokens::{
    BG, FG, PRIMARY_FG, bad, control_fill, fg_secondary, fg_tertiary, good, hairline,
    hairline_strong, hover_fill, pressed_fill, raised, scrim_fill, selected_fill, type_body,
    type_control, type_detail, warn,
};
use rune_kit::Kit;

pub fn exo_rune_kit() -> Kit {
    let mut k = Kit::neutral(true);
    k.c.page = BG;
    k.c.bg_base = BG;
    k.c.bg_deep = raised();
    k.c.layer_01 = BG;
    k.c.layer_02 = raised();
    k.c.bg_inverse = FG;
    k.c.bg_contrast = FG;
    k.c.bg_button_neutral = control_fill();
    k.c.bg_accent = FG;
    k.c.submit_fg = PRIMARY_FG;
    k.c.submit_icon = PRIMARY_FG;
    k.c.text_base = FG;
    k.c.text_muted = fg_secondary();
    k.c.text_faint = fg_tertiary();
    k.c.text_inverse = PRIMARY_FG;
    k.c.text_accent = FG;
    k.c.icon_base = FG;
    k.c.icon_muted = fg_secondary();
    k.c.icon_faint = fg_tertiary();
    k.c.icon_inverse = PRIMARY_FG;
    k.c.border_muted = hairline();
    k.c.border_base = hairline();
    k.c.border_strong = hairline_strong();
    k.c.border_focus = selected_fill();
    k.c.hover = hover_fill();
    k.c.pressed = pressed_fill();
    k.c.scrim = scrim_fill();
    k.c.surface_base = BG;
    k.c.surface_raised = raised();
    k.c.surface_hover = hover_fill();
    k.c.knob = FG;
    k.c.knob_on = PRIMARY_FG;
    k.c.success.icon = good();
    k.c.success.fg = good();
    k.c.warning.icon = warn();
    k.c.warning.fg = warn();
    k.c.danger.icon = bad();
    k.c.danger.fg = bad();
    k.ty.ui = type_body();
    k.ty.ui_medium = type_control();
    k.ty.ui_compact = type_body();
    k.ty.small = type_detail();
    k.ty.small_medium = type_detail();
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rune_kit_palette_is_the_stage_palette() {
        let k = exo_rune_kit();
        assert_eq!(k.c.page, BG);
        assert_eq!(k.c.surface_raised, raised());
        assert_eq!(k.c.text_faint, fg_tertiary());
    }
}
