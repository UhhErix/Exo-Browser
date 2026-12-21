use crate::layout::{Tone, status_dot};
use crate::tokens::{
    AVATAR_DOT_CUTOUT, BG, FG, PRIMARY_FG, RADIUS_PILL, RADIUS_TAG, SPACE_4, SPACE_8, STATUS_DOT,
    TAG_H, fg_secondary, hairline_strong, type_caption, type_count, type_tag,
};
use rune::{Color, El, Pixels, Shadow, SurfaceFit, el, row, text};

pub(crate) const COUNT_PILL_H: f32 = 19.0;
pub const CUTOUT_W: f32 = 3.0;

pub(crate) fn count_text(count: i64) -> String {
    if count > 99 {
        "99+".into()
    } else {
        count.max(0).to_string()
    }
}

pub fn cutout(node: El, ground: Color) -> El {
    el().padding(CUTOUT_W)
        .radius(RADIUS_PILL)
        .fill(ground)
        .child(node)
}

pub(crate) fn count_pill_words(words: impl Into<String>) -> El {
    el().h(COUNT_PILL_H)
        .min_w(COUNT_PILL_H)
        .px(SPACE_4)
        .radius(RADIUS_PILL)
        .fill(FG)
        .center()
        .child(text(words.into()).font(type_count()).color(PRIMARY_FG))
}

pub struct Tag {
    key: Option<String>,
    label: String,
    icon: Option<El>,
    ink: Option<Color>,
}

impl Tag {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            key: None,
            label: label.into(),
            icon: None,
            ink: None,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn icon(mut self, icon: El) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.ink = Some(match tone {
            Tone::Neutral => fg_secondary(),
            other => other.color(),
        });
        self
    }

    pub fn build(self) -> El {
        let ink = self.ink.unwrap_or_else(fg_secondary);
        let mut node = row()
            .h(TAG_H)
            .px(SPACE_8)
            .gap(SPACE_4)
            .center_y()
            .justify_center()
            .radius(RADIUS_TAG)
            .fill(BG)
            .box_shadow(Shadow {
                spread: 1.0,
                color: hairline_strong(),
                inset: true,
                ..Shadow::default()
            })
            .label(self.label.clone());
        if let Some(key) = self.key {
            node = node.key(key);
        }
        node.children(self.icon)
            .child(text(self.label).font(type_caption()).color(ink))
    }
}

pub fn live_tag() -> El {
    Tag::new("Live").build()
}

pub struct Avatar<'a> {
    key: Option<String>,
    name: String,
    size: f32,
    image: Option<&'a Pixels>,
    status: Option<Tone>,
    ring: bool,
}

impl<'a> Avatar<'a> {
    pub fn new(name: impl Into<String>, size: f32) -> Self {
        Self {
            key: None,
            name: name.into(),
            size,
            image: None,
            status: None,
            ring: true,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn image(mut self, art: Option<&'a Pixels>) -> Self {
        self.image = art;
        self
    }

    pub fn status(mut self, tone: Option<Tone>) -> Self {
        self.status = tone;
        self
    }

    pub fn build(self) -> El {
        let initial: String = self
            .name
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".into());
        let circle = match self.image {
            Some(px) => el()
                .size(self.size, self.size)
                .radius(RADIUS_PILL)
                .clip_rounded(RADIUS_PILL)
                .pixels_fit(px, SurfaceFit::Fill),
            None => {
                let mut base = el()
                    .size(self.size, self.size)
                    .radius(RADIUS_PILL)
                    .fill(BG)
                    .center()
                    .child(text(initial).font(type_tag()).color(FG));
                if self.ring {
                    base = base.box_shadow(Shadow {
                        spread: 1.0,
                        color: hairline_strong(),
                        inset: true,
                        ..Shadow::default()
                    });
                }
                base
            }
        };
        let mut root = el()
            .size(self.size, self.size)
            .label(self.name)
            .child(circle);
        if let Some(key) = self.key {
            root = root.key(key);
        }
        if let Some(tone) = self.status {
            let dot = el()
                .padding(AVATAR_DOT_CUTOUT)
                .radius(RADIUS_PILL)
                .fill(BG)
                .child(status_dot(tone, STATUS_DOT, None));
            root = root.child(
                el().pin(
                    None,
                    None,
                    Some(-AVATAR_DOT_CUTOUT),
                    Some(-AVATAR_DOT_CUTOUT),
                )
                .a11y_hidden()
                .child(dot),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::BG;
    use rune::{Cx, Env, Runtime, col, row};

    #[test]
    fn counts_cap_at_ninety_nine() {
        assert_eq!(count_text(0), "0");
        assert_eq!(count_text(7), "7");
        assert_eq!(count_text(99), "99");
        assert_eq!(count_text(100), "99+");
        assert_eq!(count_text(-3), "0");
    }

    fn probe(_: &bool, _: &mut Cx<bool>) -> El {
        col()
            .w_full()
            .h_full()
            .fill(BG)
            .padding(40.0)
            .gap(20.0)
            .child(
                row()
                    .gap(12.0)
                    .center_y()
                    .child(count_pill_words(count_text(3)).key("pill"))
                    .child(live_tag().key("live")),
            )
    }

    #[test]
    fn badges_are_round_and_never_under_twelve_px() {
        let mut rt = Runtime::new(false, probe, (600.0, 300.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let (pill, _) = rt.presented("pill").expect("count pill");
        assert_eq!(pill[3], COUNT_PILL_H);
        assert!(pill[2] >= COUNT_PILL_H);
        assert!(
            rt.instances
                .iter()
                .all(|i| i.params[1] != rune::render::KIND_RECT
                    || i.params[0] <= 0.0
                    || i.border[3] <= 0.0),
            "badges draw no borders"
        );
        let (live, _) = rt.presented("live").expect("live tag");
        assert_eq!(live[3], TAG_H);
        assert!(type_count().size >= 12.0 && type_tag().size >= 12.0);
    }
}
