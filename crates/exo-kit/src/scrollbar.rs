use crate::tokens::{
    SCROLLBAR_HOVER_W, SCROLLBAR_MIN_THUMB, SCROLLBAR_W, TOP_BAR_H, scrollbar_thumb_fill,
    scrollbar_thumb_hover_fill,
};
use crate::ui_theme::exo_rune_kit;
use rune::El;
use rune_kit::{ScrollBar, ScrollBarStyle};
use std::sync::LazyLock;

fn build_scroll_bar_style() -> ScrollBarStyle {
    ScrollBarStyle::scroll_view(&exo_rune_kit())
        .thumb(scrollbar_thumb_fill())
        .thumb_hover(scrollbar_thumb_hover_fill())
        .width(SCROLLBAR_W)
        .hover_width(SCROLLBAR_HOVER_W)
        .min_thumb(SCROLLBAR_MIN_THUMB)
}

static SCROLL_BAR_STYLES: LazyLock<[ScrollBarStyle; 3]> = LazyLock::new(|| {
    let base = build_scroll_bar_style();
    let page = base.track_offset(TOP_BAR_H, 2.0);
    let horiz = base.horizontal();
    [base, page, horiz]
});

pub fn exo_scroll_bar_style() -> ScrollBarStyle {
    SCROLL_BAR_STYLES[0]
}

pub fn exo_page_scroll_bar_style() -> ScrollBarStyle {
    SCROLL_BAR_STYLES[1]
}

pub fn exo_horizontal_scroll_bar_style() -> ScrollBarStyle {
    SCROLL_BAR_STYLES[2]
}

pub trait ExoScrollBar {
    #[track_caller]
    fn exo_scroll_bar(self) -> El;

    #[track_caller]
    fn exo_page_scroll_bar(self) -> El;

    #[track_caller]
    fn exo_scroll_bar_horizontal(self) -> El;
}

impl ExoScrollBar for El {
    #[track_caller]
    fn exo_scroll_bar(self) -> El {
        self.scroll_bar_styled(exo_scroll_bar_style())
    }

    #[track_caller]
    fn exo_page_scroll_bar(self) -> El {
        self.scroll_bar_styled(exo_page_scroll_bar_style())
    }

    #[track_caller]
    fn exo_scroll_bar_horizontal(self) -> El {
        self.scroll_bar_styled(exo_horizontal_scroll_bar_style())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::BG;
    use rune::{Cx, Env, Runtime, ScrollSpec, col, el};

    fn scroll_probe_view(row_count: &usize, _: &mut Cx<usize>) -> El {
        let rows: Vec<El> = (0..*row_count)
            .map(|i| el().key(format!("r-{i}")).w_full().h(40.0))
            .collect();
        col().w_full().h_full().fill(BG).child(
            col()
                .key("probe-scroll")
                .w(300.0)
                .h(200.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows)
                .exo_scroll_bar(),
        )
    }

    #[test]
    fn custom_exo_scrollbar_is_hidden_when_content_fits_and_visible_when_overflowing() {
        let mut rt = Runtime::new(
            3usize,
            scroll_probe_view,
            (400.0, 300.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);

        let fit_thumb = rt.presented("probe-scroll-scroll-area/scroll-bar/thumb-slot/thumb");
        if let Some((rect, _)) = fit_thumb {
            assert!(
                rect[3] <= 0.5,
                "scrollbar thumb must be 0px hidden when content fits: {rect:?}"
            );
        }

        rt.update(|n, _| *n = 20);
        rt.frame(2.0 / 60.0);
        rt.settle_all();
        rt.frame(3.0 / 60.0);

        let (vx, vy) = rt.find("probe-scroll").expect("probe-scroll");
        rt.pointer_move(vx, vy);
        rt.frame(4.0 / 60.0);
        rt.settle_all();
        rt.frame(5.0 / 60.0);

        let (overflow_thumb, opacity) = rt
            .presented("probe-scroll-scroll-area/scroll-bar/thumb-slot/thumb")
            .expect("overflowing thumb must be presented");
        assert!(
            overflow_thumb[2] >= SCROLLBAR_W - 0.5 && overflow_thumb[2] <= SCROLLBAR_HOVER_W + 0.5,
            "scrollbar thumb width should match 4px..6px thumb: {overflow_thumb:?}"
        );
        assert!(
            overflow_thumb[3] >= SCROLLBAR_MIN_THUMB - 0.5,
            "overflowing scrollbar thumb must have non-zero length: {overflow_thumb:?}"
        );
        assert!(
            opacity > 0.5,
            "overflowing scrollbar should be visible on hover/scroll: opacity={opacity}"
        );

        let (tx, ty) = (
            overflow_thumb[0] + overflow_thumb[2] * 0.5,
            overflow_thumb[1] + overflow_thumb[3] * 0.5,
        );
        rt.pointer_move(tx, ty);
        rt.frame(6.0 / 60.0);
        rt.settle_all();
        rt.frame(7.0 / 60.0);

        let (hover_thumb, _) = rt
            .presented("probe-scroll-scroll-area/scroll-bar/thumb-slot/thumb")
            .expect("hovered thumb");
        assert!(
            (hover_thumb[2] - SCROLLBAR_HOVER_W).abs() <= 0.5,
            "hovered scrollbar thumb must widen to 6px: {hover_thumb:?}"
        );
    }
}
