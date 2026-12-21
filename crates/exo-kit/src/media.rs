use crate::art::{CoverTile, art_selection};
use crate::button::{hover_mark_in, hover_mark_row};
use crate::components::hover_mark_anim;
use crate::focus::focus_rings;
use crate::icons::icon_pause;
use crate::material::Ground;
use crate::tokens::{
    CONTROL_GAP, FG, HOVER_MARK_W, HOVER_MARK_W_ROW, MOTION_FAST, MUSIC_ITEM_ART_WIDE_MAX,
    RADIUS_COVER, RADIUS_PILL, RADIUS_SMALL, SPACE_2, SPACE_4, TRANSPARENT, cover_veil, fg_on_art,
    fg_quiet, fg_tertiary, hairline, pressed_ink, scaled, selected_dim_pressed, selected_row_fill,
    type_detail, type_display, type_row_title, type_section, type_tabular,
};
use rune::{Color, Cursor, El, TextStyle, col, el, row, text};

pub fn media_tile_caption_height() -> f32 {
    MEDIA_TILE_CAPTION_GAP + type_row_title().line_px() + SPACE_2 + type_detail().line_px()
}

pub const MEDIA_TILE_PLAY: f32 = 36.0;
pub(crate) const MEDIA_TILE_INSET: f32 = 10.0;
pub(crate) const MEDIA_TILE_CAPTION_GAP: f32 = 10.0;
pub const MEDIA_ROW_H: f32 = 48.0;
pub const MEDIA_ROW_TALL_H: f32 = 56.0;
pub const MEDIA_ROW_PAD_X: f32 = 12.0;
pub const MEDIA_ROW_GAP: f32 = 14.0;
pub const MEDIA_THUMB: f32 = 36.0;
pub const MEDIA_THUMB_OPEN: f32 = 44.0;
pub const MEDIA_LEAD_W: f32 = 28.0;
pub const MEDIA_TIME_W: f32 = 48.0;
pub const MEDIA_ACTIONS_W: f32 = 76.0;
pub const MEDIA_COLUMN_MIN_W: f32 = 420.0;
pub const MEDIA_LIST_HEAD_H: f32 = 34.0;
const MEDIA_GLYPH: f32 = 16.0;
const PLAYING_BAR_GAP: f32 = 2.5;
const PLAYING_BAR_PAD_B: f32 = 1.5;

pub fn item_art_size(window_w: f32, window_h: f32) -> f32 {
    (window_w * 0.24)
        .min(window_h * 0.42)
        .clamp(220.0, MUSIC_ITEM_ART_WIDE_MAX)
        .round()
}

pub fn type_item_title(window_w: f32) -> TextStyle {
    let display = type_display();
    let size = scaled((window_w * 0.034).clamp(40.0, 54.0));
    let ratio = size / display.size;
    TextStyle {
        size,
        line_height: size * 1.05,
        tracking: display.tracking * ratio,
        ..display
    }
}

pub fn playing_bars(color: Color) -> El {
    row()
        .size(MEDIA_GLYPH, MEDIA_GLYPH)
        .gap(PLAYING_BAR_GAP)
        .items_end()
        .justify_center()
        .pb(PLAYING_BAR_PAD_B)
        .a11y_hidden()
        .children([7.0, 13.0, 9.0].map(|h| el().w(3.0).h(h).radius(1.5).fill(color)))
}

pub fn section_action(key: impl Into<String>, words: impl Into<String>, name: String) -> El {
    let (enter, exit) = hover_mark_anim();
    let node = row()
        .key(key.into())
        .role("button")
        .label(name)
        .h(28.0)
        .mr(-CONTROL_GAP)
        .px(CONTROL_GAP)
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
        .child(hover_mark_in(HOVER_MARK_W, 2.0, FG));
    focus_rings(node, RADIUS_PILL).child(text(words.into()).font(type_section()).color(FG))
}

pub struct MediaTile {
    key: String,
    title: String,
    art: El,
    width: f32,
    round: bool,
    selected: bool,
    meta: Option<String>,
    meta_strong: bool,
    badge: Option<El>,
    play: Option<El>,
    more: Option<El>,
}

impl MediaTile {
    pub fn new(key: impl Into<String>, title: impl Into<String>, art: El, width: f32) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            art,
            width,
            round: false,
            selected: false,
            meta: None,
            meta_strong: false,
            badge: None,
            play: None,
            more: None,
        }
    }

    pub fn round(mut self, round: bool) -> Self {
        self.round = round;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn meta(mut self, meta: impl Into<String>) -> Self {
        let meta = meta.into();
        self.meta = (!meta.is_empty()).then_some(meta);
        self
    }

    pub fn meta_strong(mut self, strong: bool) -> Self {
        self.meta_strong = strong;
        self
    }

    pub fn badge(mut self, badge: Option<El>) -> Self {
        self.badge = badge;
        self
    }

    pub fn play(mut self, play: El) -> Self {
        self.play = Some(play);
        self
    }

    pub fn more(mut self, more: Option<El>) -> Self {
        self.more = more;
        self
    }

    pub fn build_with(
        self,
        art_wire: impl FnOnce(El) -> El,
        caption_wire: impl FnOnce(El) -> El,
    ) -> El {
        let w = self.width;
        let key = format!("{}-media", self.key);
        let (cover, caption) = self.parts_with(art_wire, caption_wire);
        col().key(key).w(w).child(cover).child(caption)
    }

    pub fn parts_with(
        self,
        art_wire: impl FnOnce(El) -> El,
        caption_wire: impl FnOnce(El) -> El,
    ) -> (El, El) {
        let w = self.width;
        let radius = if self.round {
            RADIUS_PILL
        } else {
            RADIUS_COVER
        };
        let mut tile = if self.round {
            let surface = el()
                .key(self.key.clone())
                .role("button")
                .label(self.title.clone())
                .w_full()
                .h_full()
                .radius(radius)
                .hit()
                .focusable(true)
                .cursor(Cursor::Pointer)
                .child(self.art.w_full().h_full());
            let (enter, exit) = hover_mark_anim();
            let node = el()
                .key(format!("{}-tile", self.key))
                .role("group")
                .label(self.title.clone())
                .size(w, w)
                .radius(radius)
                .hover_group_pointer()
                .hover_motion(enter, exit)
                .child(focus_rings(art_wire(surface), radius));
            art_selection(node, self.selected)
        } else {
            CoverTile::new(self.key.clone(), self.title.clone(), self.art)
                .width(w)
                .ratio(1.0)
                .veil(false)
                .selected(self.selected)
                .build_with(art_wire)
        };
        if let Some(badge) = self.badge {
            tile = tile.child(
                el().pin(Some(MEDIA_TILE_INSET), None, None, Some(MEDIA_TILE_INSET))
                    .inert()
                    .a11y_hidden()
                    .child(badge),
            );
        }
        if let Some(play) = self.play {
            tile = tile.child(
                el().pin(None, None, Some(MEDIA_TILE_INSET), Some(MEDIA_TILE_INSET))
                    .group_opacity(0.0, 1.0)
                    .child(play),
            );
        }
        if let Some(more) = self.more {
            tile = tile.child(
                el().pin(None, Some(MEDIA_TILE_INSET), Some(MEDIA_TILE_INSET), None)
                    .group_opacity(0.0, 1.0)
                    .child(more),
            );
        }
        let quiet = if Ground::current().is_art() {
            fg_on_art()
        } else {
            fg_tertiary()
        };
        let round = self.round;
        let fitted = |line: El| {
            if round {
                line.max_w(w).truncate()
            } else {
                line.w_full().truncate()
            }
        };
        let mut caption = col()
            .key(format!("{}-caption", self.key))
            .a11y_hidden()
            .w(w)
            .min_w(0.0)
            .mt(MEDIA_TILE_CAPTION_GAP)
            .gap(SPACE_2)
            .child(fitted(text(self.title).font(type_row_title()).color(FG)));
        if round {
            caption = caption.items_center();
        }
        caption = caption.children(self.meta.map(|meta| {
            fitted(
                text(meta)
                    .font(type_detail())
                    .color(if self.meta_strong { FG } else { quiet }),
            )
        }));
        (tile, caption_wire(caption))
    }
}

/// A control over cover art sits on the playing badge's dark disc, so its white glyph reads on a
/// white cover and a black one alike.
pub fn art_disc(size: f32, control: El) -> El {
    el().size(size, size)
        .radius(RADIUS_PILL)
        .fill(cover_veil())
        .center()
        .child(control)
}

pub fn playing_badge() -> El {
    el().size(MEDIA_TILE_PLAY - 2.0, MEDIA_TILE_PLAY - 2.0)
        .radius(RADIUS_PILL)
        .fill(cover_veil())
        .center()
        .child(playing_bars(FG))
}

pub struct MediaRow {
    key: String,
    label: String,
    lead: Option<El>,
    playing_lead: Option<bool>,
    title: String,
    tag: Option<El>,
    aside: Option<El>,
    sub: Option<El>,
    sub_words: Option<String>,
    title_max_w: Option<f32>,
    columns: Vec<El>,
    trailing: Vec<El>,
    duration: Option<String>,
    height: f32,
    selected: bool,
    divider: bool,
    disabled: bool,
    checked: Option<bool>,
}

impl MediaRow {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> Self {
        let title = title.into();
        Self {
            key: key.into(),
            label: title.clone(),
            lead: None,
            playing_lead: None,
            title,
            tag: None,
            aside: None,
            sub: None,
            sub_words: None,
            title_max_w: None,
            columns: Vec::new(),
            trailing: Vec::new(),
            duration: None,
            height: MEDIA_ROW_TALL_H,
            selected: false,
            divider: true,
            disabled: false,
            checked: None,
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn lead(mut self, lead: El) -> Self {
        self.lead = Some(lead);
        self.playing_lead = None;
        self
    }

    pub fn playing_lead(mut self, playing: bool) -> Self {
        self.lead = None;
        self.playing_lead = Some(playing);
        self
    }

    pub fn duration(mut self, words: impl Into<String>) -> Self {
        let words = words.into();
        self.duration = (!words.is_empty()).then_some(words);
        self
    }

    pub fn tag(mut self, tag: Option<El>) -> Self {
        self.tag = tag;
        self
    }

    pub fn aside(mut self, aside: Option<El>) -> Self {
        self.aside = aside;
        self
    }

    pub fn second_line(mut self, sub: Option<El>) -> Self {
        self.sub = sub;
        self.sub_words = None;
        self
    }

    pub fn sub_text(mut self, words: impl Into<String>) -> Self {
        let words = words.into();
        self.sub = None;
        self.sub_words = (!words.is_empty()).then_some(words);
        self
    }

    pub fn title_max_w(mut self, width: f32) -> Self {
        self.title_max_w = Some(width);
        self
    }

    pub fn column(mut self, column: El) -> Self {
        self.columns.push(column);
        self
    }

    pub fn trailing(mut self, node: El) -> Self {
        self.trailing.push(node);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn divider(mut self, divider: bool) -> Self {
        self.divider = divider;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn passive(self) -> El {
        self.assemble(None::<fn(El) -> El>)
    }

    pub fn build_with(self, wire: impl FnOnce(El) -> El) -> El {
        self.assemble(Some(wire))
    }

    fn assemble(self, wire: Option<impl FnOnce(El) -> El>) -> El {
        let height = scaled(self.height).max(self.height);
        let (enter, exit) = hover_mark_anim();
        let title_ink = if self.disabled { fg_tertiary() } else { FG };
        let mut title = row().w_full().min_w(0.0).gap(CONTROL_GAP).center_y().child(
            text(self.title)
                .font(type_row_title())
                .color(title_ink)
                .min_w(0.0)
                .truncate(),
        );
        let aside = self
            .aside
            .map(|line| row().w(0.0).grow(1.0).min_w(0.0).child(line));
        title = title.children(self.tag).children(aside);
        let sub_el = self.sub.or_else(|| {
            self.sub_words.map(|words| {
                if self.selected && !self.disabled {
                    text(words)
                        .font(type_detail())
                        .color(fg_quiet())
                        .w_full()
                        .truncate()
                } else {
                    media_detail(words)
                }
            })
        });
        let mut words = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(SPACE_2)
            .child(title)
            .children(sub_el);
        if let Some(cap) = self.title_max_w {
            words = words.max_w(cap);
        }
        let mut node = row()
            .key(self.key)
            .w_full()
            .h(height)
            .px(MEDIA_ROW_PAD_X)
            .gap(MEDIA_ROW_GAP)
            .center_y()
            .radius(RADIUS_PILL)
            .hover_group_pointer()
            .hover_motion(enter, exit);
        if self.selected && !self.disabled {
            node = node.fill(selected_row_fill());
        } else {
            node = node.fill(TRANSPARENT);
        }
        if let Some(on) = self.checked {
            node = node.checked(on);
        }
        if let Some(wire) = wire {
            node = node.role("button").label(self.label);
            if self.disabled {
                node = node
                    .disabled(true)
                    .focusable(false)
                    .cursor(Cursor::NotAllowed);
            } else {
                let mut interactive = node
                    .focusable(true)
                    .hit()
                    .cursor(Cursor::Pointer)
                    .press_on_down()
                    .hover(TRANSPARENT)
                    .press(if self.selected {
                        selected_dim_pressed()
                    } else {
                        TRANSPARENT
                    })
                    .press_motion(enter, exit)
                    .motion(MOTION_FAST);
                if !self.selected {
                    interactive = interactive.press_color(pressed_ink()).child(hover_mark_row(
                        HOVER_MARK_W_ROW,
                        2.0,
                        FG,
                    ));
                }
                node = focus_rings(wire(interactive), RADIUS_PILL);
            }
        }
        if self.divider && !self.selected {
            node = node.child(
                el().pin(
                    Some(MEDIA_ROW_PAD_X),
                    None,
                    Some(MEDIA_ROW_PAD_X),
                    Some(0.0),
                )
                .h(1.0)
                .fill(hairline())
                .group_opacity(1.0, 0.0)
                .a11y_hidden(),
            );
        }
        let lead_el = self.lead.or_else(|| {
            self.playing_lead.map(|playing| {
                el().size(MEDIA_LEAD_W, MEDIA_LEAD_W)
                    .center()
                    .role("img")
                    .label(if playing { "Playing" } else { "Paused" })
                    .child(if playing {
                        playing_bars(title_ink)
                    } else {
                        icon_pause(16.0, title_ink)
                    })
            })
        });
        let dur_el = self.duration.map(|words| {
            let ink = if self.disabled {
                fg_tertiary()
            } else if self.selected {
                fg_quiet()
            } else if Ground::current().is_art() {
                fg_on_art()
            } else {
                fg_tertiary()
            };
            row()
                .w(MEDIA_TIME_W)
                .justify_end()
                .center_y()
                .child(text(words).font(type_tabular(type_detail())).color(ink))
        });
        node.children(lead_el)
            .child(words)
            .children(self.columns)
            .children(self.trailing)
            .children(dur_el)
    }
}

pub fn media_detail(words: impl Into<String>) -> El {
    let ink = if Ground::current().is_art() {
        fg_on_art()
    } else {
        fg_tertiary()
    };
    text(words.into())
        .font(type_detail())
        .color(ink)
        .w_full()
        .truncate()
}

pub fn media_link(
    key: impl Into<String>,
    words: impl Into<String>,
    name: impl Into<String>,
    style: TextStyle,
    ink: Color,
) -> El {
    let (enter, exit) = hover_mark_anim();
    let node = row()
        .key(key.into())
        .role("link")
        .label(name.into())
        .min_w(0.0)
        .min_h(24.0)
        .mx(-SPACE_4)
        .px(SPACE_4)
        .radius(RADIUS_SMALL)
        .center_y()
        .hit()
        .focusable(true)
        .cursor(Cursor::Pointer)
        .press_on_down()
        .press_color(pressed_ink())
        .hover_group_pointer()
        .hover(TRANSPARENT)
        .hover_alone()
        .press(TRANSPARENT)
        .hover_motion(enter, exit)
        .press_motion(enter, exit)
        .motion(MOTION_FAST)
        .child(hover_mark_in(HOVER_MARK_W, 1.0, FG));
    focus_rings(node, RADIUS_SMALL).child(text(words.into()).font(style).color(ink).truncate())
}

pub fn media_list_head_capped(first: &str, title_max_w: Option<f32>, columns: Vec<El>) -> El {
    let ink = if Ground::current().is_art() {
        fg_on_art()
    } else {
        fg_tertiary()
    };
    let font = TextStyle {
        weight: 600.0,
        ..type_detail()
    };
    let mut title_cell = el()
        .grow(1.0)
        .min_w(0.0)
        .child(text("Title").font(font).color(ink));
    if let Some(cap) = title_max_w {
        title_cell = title_cell.max_w(cap);
    }
    col()
        .w_full()
        .child(
            row()
                .w_full()
                .h(MEDIA_LIST_HEAD_H)
                .px(MEDIA_ROW_PAD_X)
                .gap(MEDIA_ROW_GAP)
                .center_y()
                .child(
                    el().w(MEDIA_LEAD_W)
                        .center()
                        .child(text(first.to_owned()).font(font).color(ink)),
                )
                .child(title_cell)
                .children(columns),
        )
        .child(crate::layout::divider_strong())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{BG, placeholder_fill, type_control};
    use rune::{Cx, Env, Runtime};

    fn view(_: &u32, _: &mut Cx<u32>) -> El {
        let placeholder = || {
            el().w_full()
                .h_full()
                .radius(RADIUS_SMALL)
                .fill(placeholder_fill())
        };
        let tile = MediaTile::new("g-media-tile", "Underworld Sessions", placeholder(), 148.0)
            .meta("Ember Foundry")
            .badge(Some(playing_badge()))
            .build_with(|art| art, |caption| caption);
        let round = MediaTile::new("g-media-round", "Ember Foundry", placeholder(), 148.0)
            .round(true)
            .meta("Artist")
            .build_with(|art| art, |caption| caption);
        let song = |key: &'static str, title: &'static str, selected: bool| {
            MediaRow::new(key, title)
                .height(MEDIA_ROW_H)
                .selected(selected)
                .lead(el().w(MEDIA_LEAD_W).center().child(if selected {
                    playing_bars(FG)
                } else {
                    text("3").font(type_control()).color(fg_tertiary())
                }))
                .trailing(
                    row()
                        .w(MEDIA_TIME_W)
                        .justify_end()
                        .child(text("3:58").font(type_detail()).color(fg_tertiary())),
                )
                .build_with(|row| row.on_press(|_: &mut u32| {}))
        };
        el().w_full().h_full().fill(BG).padding(40.0).child(
            col()
                .w(520.0)
                .gap(CONTROL_GAP * 2.0)
                .child(crate::layout::section_head(
                    "Media",
                    Some(section_action(
                        "g-media-all",
                        "See all",
                        "See all media".into(),
                    )),
                ))
                .child(
                    row()
                        .gap(crate::tokens::SPACE_24)
                        .items_start()
                        .child(tile)
                        .child(round),
                )
                .child(
                    col()
                        .w_full()
                        .child(media_list_head_capped("#", None, Vec::new()))
                        .child(song("g-media-row", "Moonlit Erebus", false))
                        .child(song("g-media-row-playing", "Silver Path", true)),
                ),
        )
    }

    #[test]
    fn media_rows_are_open_and_the_playing_row_is_filled() {
        let mut rt = Runtime::new(0, view, (700.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        let resting = rt.presented("g-media-row").expect("row").0;
        let playing = rt.presented("g-media-row-playing").expect("playing row").0;
        assert_eq!(resting[3], MEDIA_ROW_H);
        assert!((playing[1] - (resting[1] + resting[3])).abs() < 0.5);
        for key in [
            "g-media-tile",
            "g-media-round",
            "g-media-row",
            "g-media-all",
        ] {
            let info = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(
                info.label.as_deref().is_some_and(|l| !l.is_empty()),
                "{key}"
            );
        }
        let art = rt.presented("g-media-tile-tile").expect("square tile").0;
        assert_eq!((art[2], art[3]), (148.0, 148.0));
    }

    fn white_covers(_: &u32, _: &mut Cx<u32>) -> El {
        let white = || el().w_full().h_full().fill(FG);
        let play = art_disc(
            MEDIA_TILE_PLAY,
            crate::button::IconBtn::plain(
                "g-white-play",
                "Play White",
                crate::icons::icon_play(16.0, FG),
            )
            .ground(Ground::Art)
            .size_px(MEDIA_TILE_PLAY)
            .on_press(|_: &mut u32| {}),
        );
        el().w_full().h_full().fill(BG).padding(40.0).child(
            row()
                .gap(44.0)
                .items_start()
                .child(
                    MediaTile::new("g-white", "White", white(), 148.0)
                        .play(play)
                        .build_with(|art| art, |caption| caption),
                )
                .child(
                    MediaTile::new("g-white-round", "White Artist", white(), 148.0)
                        .round(true)
                        .build_with(|art| art, |caption| caption),
                ),
        )
    }

    #[test]
    fn a_hovered_cover_draws_nothing_around_it_and_its_play_reads_on_white() {
        let (w, h) = (520u32, 280u32);
        let mut rt = crate::proof::Proof::runtime(0, white_covers, (w as f32, h as f32), 1.0);
        crate::proof::settle(&mut rt);
        let mut proof = crate::proof::Proof::new();
        for key in ["g-white-round-tile", "g-white-tile"] {
            let r = rt.presented(key).expect(key).0;
            rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.25);
            crate::proof::settle(&mut rt);
            let px = proof.render(&mut rt, (w, h));
            let y = (r[1] + r[3] * 0.5) as u32;
            for x in [r[0] - 4.0, r[0] + r[2] + 4.0] {
                let [ink, ..] = crate::proof::pixel(&px, w, x as u32, y);
                assert!(
                    ink < 40,
                    "{key}: a mark beside the hovered cover at x {x}: {ink}"
                );
            }
        }
        let disc = rt.presented("g-white-play").expect("play").0;
        let px = proof.render(&mut rt, (w, h));
        let mid = (disc[1] + disc[3] * 0.5) as u32;
        let [ground, ..] = crate::proof::pixel(&px, w, (disc[0] + 5.0) as u32, mid);
        let [glyph, ..] = crate::proof::pixel(&px, w, (disc[0] + disc[2] * 0.5) as u32, mid);
        assert!(ground < 90, "the disc is dark over a white cover: {ground}");
        assert!(glyph > 200, "the play glyph is white: {glyph}");
    }

    #[test]
    fn item_art_follows_the_smaller_window_axis() {
        assert_eq!(item_art_size(1280.0, 800.0), 307.0);
        assert_eq!(item_art_size(1920.0, 1080.0), 454.0);
        assert_eq!(item_art_size(800.0, 500.0), 220.0);
        assert!(type_item_title(1280.0).size >= 40.0);
        assert!(type_item_title(4000.0).size <= type_display().size);
    }
}
