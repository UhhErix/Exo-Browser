use crate::{MOTION_FAST, MOTION_REDUCED, bad, good, icon_check, motion_reduced, spinner};
use rune::{Color, El, LiveRegion, Sequence, SpringPair, Transition, Tx, WakeKey, el};
use std::collections::HashMap;

pub const ANSWER_DONE_SECS: f64 = 1.6;
pub const ANSWER_FAILED_SECS: f64 = 4.0;
const WAKE: WakeKey = WakeKey::new(0x414e_5357_4552);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum Answer {
    Done(String),
    Failed {
        words: String,
        reason: Option<String>,
    },
}

impl Answer {
    pub fn done(words: impl Into<String>) -> Self {
        Self::Done(words.into())
    }

    pub fn failed(words: &str, reason: impl Into<String>) -> Self {
        Self::Failed {
            words: words.chars().take(24).collect(),
            reason: Some(reason.into()).filter(|s| !s.is_empty()),
        }
    }

    pub fn words(&self) -> &str {
        match self {
            Self::Done(words) | Self::Failed { words, .. } => words,
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Done(_) => None,
            Self::Failed { reason, .. } => reason.as_deref(),
        }
    }

    fn announce(&self, now: f64, tx: &mut Tx) -> f64 {
        let (priority, duration) = match self {
            Self::Done(_) => (LiveRegion::Polite, ANSWER_DONE_SECS),
            Self::Failed { .. } => (LiveRegion::Assertive, ANSWER_FAILED_SECS),
        };
        tx.announce(self.words(), priority);
        now + duration
    }
}

#[derive(Clone, Debug, Default)]
pub struct Answers {
    entries: HashMap<String, (Answer, Option<f64>)>,
    wake: Option<f64>,
}

impl Answers {
    pub fn set(&mut self, key: impl Into<String>, answer: Answer, now: f64, tx: &mut Tx) {
        let until = answer.announce(now, tx);
        self.entries.insert(key.into(), (answer, Some(until)));
        self.tick(now, tx);
        tx.animated();
    }

    pub fn stage(&mut self, key: impl Into<String>, answer: Answer) {
        self.entries.insert(key.into(), (answer, None));
    }

    pub fn get(&self, key: &str) -> Option<&Answer> {
        self.entries.get(key).map(|e| &e.0)
    }

    pub fn get_scoped(&self, scope: &str, id: &str) -> Option<&Answer> {
        if self.entries.is_empty() {
            return None;
        }
        self.get(&format!("{scope}:{id}"))
    }

    pub fn clear(&mut self, key: &str) {
        self.entries.remove(key);
    }

    pub fn tick(&mut self, now: f64, tx: &mut Tx) -> bool {
        if self.entries.is_empty() && self.wake.is_none() {
            return false;
        }
        let mut changed = false;
        let mut next = f64::INFINITY;
        self.entries.retain(|_, (answer, until)| {
            let due = *until.get_or_insert_with(|| {
                changed = true;
                answer.announce(now, tx)
            });
            if now >= due {
                changed = true;
                return false;
            }
            next = next.min(due);
            true
        });
        let next = next.is_finite().then_some(next);
        crate::sync_motion_wake(tx, WAKE, &mut self.wake, next);
        if changed {
            tx.animated();
        }
        changed
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum DotTone {
    Accent,
    Bad,
    Saving,
}

pub fn answer_transition(scale: bool) -> Transition {
    let mut transition = Transition::opacity();
    let motion = if motion_reduced() {
        MOTION_REDUCED
    } else {
        if scale {
            transition = transition.combined(Transition::scale(0.6));
        }
        MOTION_FAST
    };
    transition.springs(SpringPair::new(motion, motion))
}

pub trait AnswerControl {
    fn dot(self, key: &str, height: f32, tone: Option<DotTone>) -> El;
    fn answer_icon(
        self,
        key: &str,
        glyph: El,
        size: f32,
        ink: Color,
        answer: Option<&Answer>,
    ) -> El;
    fn answer_feedback(self, answer: &Answer) -> El;
}

impl AnswerControl for El {
    fn dot(self, key: &str, height: f32, tone: Option<DotTone>) -> El {
        let Some(tone) = tone else { return self };
        let size = height * 0.18;
        let inset = height * 0.07;
        let indicator = if tone == DotTone::Saving {
            spinner(format!("{key}-saving"), height - 2.0 * inset, good()).absolute(inset, inset)
        } else {
            el().key(format!("{key}-dot"))
                .pin(None, Some(inset), Some(inset), None)
                .size(size, size)
                .radius(size)
                .fill(if tone == DotTone::Bad { bad() } else { good() })
                .transition(answer_transition(true))
        };
        self.child(indicator)
    }

    fn answer_icon(
        self,
        key: &str,
        glyph: El,
        size: f32,
        ink: Color,
        answer: Option<&Answer>,
    ) -> El {
        let Some(answer) = answer else {
            return self.child(glyph.transition(answer_transition(false)));
        };
        let (icon, kind, scale) = match answer {
            Answer::Done(_) => (icon_check(size, ink), "check", true),
            Answer::Failed { .. } => (glyph.color(bad()), "failed", false),
        };
        self.answer_feedback(answer)
            .help(answer.reason().map_or_else(
                || answer.words().to_owned(),
                |why| format!("{}: {why}", answer.words()),
            ))
            .child(
                icon.key(format!("{key}-{kind}"))
                    .transition(answer_transition(scale)),
            )
    }

    fn answer_feedback(self, answer: &Answer) -> El {
        let mut node = self.label(answer.words());
        if let Some(why) = answer.reason() {
            node = node.help(why);
        }
        if matches!(answer, Answer::Failed { .. }) && !motion_reduced() {
            node = node.sequence(Sequence::new(crate::tokens::ANSWER_SHAKE));
        }
        node
    }
}
