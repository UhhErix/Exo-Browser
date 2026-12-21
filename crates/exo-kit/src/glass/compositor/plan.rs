use super::{CAPTURE, DRAWN, GlassCompositor, Look, PAIR, PARTNER, Params, SINGLE, Surface};
use crate::glass;
use crate::glass::regions::BlurRegions;
use rune::PaintFrame;

pub(super) struct FramePlan {
    pub look: Look,
    pub total_surfaces: u32,
    pub has_page: bool,
    pub has_cards: bool,
    pub regions: BlurRegions,
}

impl GlassCompositor {
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn classify_for_proof(&mut self, frame: &PaintFrame<'_>) {
        std::hint::black_box(self.plan(std::hint::black_box(frame)));
    }

    pub(super) fn plan(&mut self, f: &PaintFrame<'_>) -> FramePlan {
        self.uniforms.clear();
        self.surfaces.clear();
        DRAWN.with_borrow_mut(Vec::clear);
        let look = glass::look();
        let scale = f.scale().max(0.01);
        let adaptive = glass::adaptive_enabled();
        let clear = f.clear_color();
        let clear_is_black = clear == [0., 0., 0., 1.];
        let capture_index = if adaptive {
            f.effect_slot(CAPTURE).map(|slot| slot.index)
        } else {
            None
        };
        let instances = f.instances();
        if adaptive {
            let ordinary = f.core.surfaces().is_empty()
                && f.core.element_shaders().is_empty()
                && f.core.layer_drop_shadows().is_empty()
                && f.core.layer_motion_blurs().is_empty()
                && f.core.layer_scroll_fade_blurs().is_empty()
                && f.core.layer_masks().is_empty();
            self.coverage
                .prepare(clear_is_black && ordinary, instances, capture_index);
        }
        let mut has_cards = false;
        let mut has_page = false;
        let mut total_surfaces = 0u32;
        let mut dark_surfaces = 0u32;
        let mut regions = BlurRegions::default();
        {
            let mut slots = f.effect_slots().peekable();
            while let Some(slot) = slots.next() {
                if !matches!(slot.mark, SINGLE | PAIR) || slot.scale <= 0.0 || slot.opacity <= 0.0 {
                    continue;
                }
                total_surfaces += 1;
                let floating = glass::is_floating(slot);
                let mut main = Params::new(slot, f, &mut slots);
                let partner = if slot.mark == PAIR {
                    slots
                        .next_if(|s| s.mark == PARTNER)
                        .map(|p| Params::new(p, f, &mut slots))
                } else {
                    None
                };
                let joined = partner.as_ref().is_some_and(|p| main.join(p));
                let mut card_reach = None;
                if adaptive {
                    let reach = |p: &Params| {
                        let bezel = if joined {
                            main.touch[0].max(main.touch[1])
                        } else {
                            p.touch[0]
                        };
                        glass::adaptive::reach_for_shape(
                            p.first,
                            bezel,
                            main.optics[1],
                            scale,
                            look,
                        )
                    };
                    let mut reaches = [reach(&main), [0.0; 4]];
                    let count = if let Some(p) = &partner {
                        reaches[1] = reach(p);
                        2
                    } else {
                        1
                    };
                    let reaches = &reaches[..count];
                    let destination = partner.as_ref().map_or(main.bounds, |other| {
                        glass::adaptive::union_reach(main.bounds, other.bounds)
                    });
                    if !floating
                        && self.coverage.dark(reaches)
                        && glass::adaptive::destination_is_black(
                            instances,
                            capture_index,
                            slot.index,
                            destination,
                        )
                        && !self
                            .uniforms
                            .iter()
                            .any(|u| glass::adaptive::intersects(u.bounds, destination))
                    {
                        dark_surfaces += 1;
                        continue;
                    }
                    if let Some(bounds) =
                        reaches.iter().copied().reduce(glass::adaptive::union_reach)
                    {
                        if floating {
                            card_reach = Some(bounds);
                        } else {
                            regions.include(bounds, f.size.1);
                        }
                    }
                }
                has_page |= !floating;
                has_cards |= floating;
                DRAWN.with_borrow_mut(|drawn| {
                    drawn.push(main.first);
                    if let Some(p) = &partner {
                        drawn.push(p.first);
                    }
                });
                let start = self.uniforms.len();
                self.uniforms.push(main);
                if let Some(other) = partner
                    && !joined
                {
                    self.uniforms.push(other);
                }
                self.surfaces.push(Surface {
                    index: slot.index,
                    start,
                    end: self.uniforms.len(),
                    card: floating.then(|| {
                        let [_, a, b, c] = slot.data;
                        [a, b, c].map(f32::to_bits)
                    }),
                    chain: 0,
                    reach: card_reach,
                });
            }
        }
        glass::note_surfaces(total_surfaces, dark_surfaces);
        FramePlan {
            look,
            total_surfaces,
            has_page,
            has_cards,
            regions,
        }
    }
}
