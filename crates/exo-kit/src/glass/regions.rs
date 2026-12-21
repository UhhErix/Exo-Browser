use super::adaptive::union_reach;

/// Group each control, including both halves of a pair, by its vertical midpoint.
/// Empty bounds request the full capture, as for floating cards and non-adaptive glass.
#[derive(Clone, Copy, Default)]
pub(super) struct BlurRegions([Option<[f32; 4]>; 2]);

pub(super) struct Scissors {
    rects: [Option<[u32; 4]>; 2],
    pub area: f64,
}

impl BlurRegions {
    pub fn include(&mut self, reach: [f32; 4], height: u32) {
        if !reach.iter().all(|v| v.is_finite()) {
            return;
        }
        let band = &mut self.0[usize::from(reach[1] + reach[3] >= height as f32)];
        *band = Some(band.map_or(reach, |bounds| union_reach(bounds, reach)));
    }

    pub fn snap(self, [w, h]: [u32; 2], [cw, ch]: [u32; 2]) -> Scissors {
        if w == 0 || h == 0 || cw == 0 || ch == 0 {
            return Scissors {
                rects: [None, None],
                area: 0.0,
            };
        }
        if self.0 == [None, None] {
            return Scissors {
                rects: [None, None],
                area: f64::from(w) * f64::from(h),
            };
        }
        let sx = cw as f32 / w as f32;
        let sy = ch as f32 / h as f32;
        let mut grid = self.0.map(|band| {
            band.map(|[left, top, right, bottom]| {
                let l = left.clamp(0.0, w as f32);
                let t = top.clamp(0.0, h as f32);
                let r = right.clamp(l, w as f32);
                let b = bottom.clamp(t, h as f32);
                let x = ((l * sx).floor() as u32).min(cw - 1);
                let y = ((t * sy).floor() as u32).min(ch - 1);
                let end_x = ((r * sx).ceil() as u32).clamp(x + 1, cw);
                let end_y = ((b * sy).ceil() as u32).clamp(y + 1, ch);
                [x, y, end_x, end_y]
            })
        });
        // Round outward first. Avoid another draw for a gap of one coarse texel or less.
        if let [Some(a), Some(b)] = grid
            && a[3] + 1 >= b[1]
        {
            grid = [
                Some([
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]),
                None,
            ];
        }
        let mut area = 0.;
        let rects = grid.map(|band| {
            band.map(|[x, y, right, bottom]| {
                let width = right - x;
                let height = bottom - y;
                area += f64::from(width) * f64::from(w) / f64::from(cw)
                    * (f64::from(height) * f64::from(h) / f64::from(ch));
                [x, y, width, height]
            })
        });
        Scissors { rects, area }
    }
}

impl Scissors {
    pub fn scaled(&self, factor: u32) -> [Option<[u32; 4]>; 2] {
        self.rects
            .map(|band| band.map(|rect| rect.map(|v| v * factor)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coarse_grid_decides_whether_a_second_draw_is_worthwhile() {
        let mut regions = BlurRegions::default();
        assert_eq!(regions.snap([127, 121], [16, 16]).area, 127. * 121.);
        regions.include([71., 67., 150., 144.], 121);
        let lower = regions.snap([127, 121], [16, 16]);
        assert_eq!(lower.scaled(1), [None, Some([8, 8, 8, 8])]);
        regions.include([-4., 4., 63., 42.], 121);
        let split = regions.snap([127, 121], [16, 16]);
        assert_eq!(
            split.scaled(2),
            [Some([0, 0, 16, 12]), Some([16, 16, 16, 16])]
        );
        assert_eq!(split.area, 112. * 127. * 121. / 256.);
        for y in [49., 57., 71.] {
            regions.include([8., 8., 40., y], 121);
            let merged = regions.snap([127, 121], [16, 16]);
            assert_eq!(merged.scaled(1), [Some([0, 0, 16, 16]), None]);
            assert_eq!(merged.area, 127. * 121.);
        }
    }

    #[test]
    fn snap_handles_zero_and_non_finite_geometry_without_panicking() {
        let mut regions = BlurRegions::default();
        regions.include([f32::NAN, 0.0, 10.0, 10.0], 100);
        regions.include([f32::NEG_INFINITY, 0.0, f32::INFINITY, 10.0], 100);
        assert_eq!(regions.snap([0, 0], [0, 0]).area, 0.0);
        regions.include([-50.0, -50.0, 5000.0, 5000.0], 100);
        let s = regions.snap([1920, 1080], [240, 136]);
        assert!(s.area <= 1920.0 * 1080.0 + 1.0);
    }

    proptest::proptest! {
        #[test]
        fn prop_blur_regions_snap_stays_within_coarse_bounds(
            w in 1u32..4096,
            h in 1u32..2160,
            cw in 1u32..512,
            ch in 1u32..270,
            rects in proptest::collection::vec(
                (-200.0f32..4200.0, -200.0f32..2300.0, 1.0f32..600.0, 1.0f32..600.0),
                0..6,
            ),
        ) {
            let mut regions = BlurRegions::default();
            for (x, y, rw, rh) in rects {
                regions.include([x, y, x + rw, y + rh], h);
            }
            let s = regions.snap([w, h], [cw, ch]);
            proptest::prop_assert!(s.area.is_finite() && s.area >= 0.0);
            proptest::prop_assert!(s.area <= f64::from(w) * f64::from(h) + 1e-3);
            for rect in s.scaled(1).into_iter().flatten() {
                proptest::prop_assert!(rect[2] > 0 && rect[3] > 0);
                proptest::prop_assert!(rect[0] + rect[2] <= cw);
                proptest::prop_assert!(rect[1] + rect[3] <= ch);
            }
        }
    }
}
