use exo_kit::{Ground, Material, scaled, set_text_scale, slider_stepped, text_scale};

/// Fixed CX-18a: set_text_scale rejects non-finite scales (NaN, +-Inf) by defaulting to 1.0,
/// preserving finite TEXT_SCALE in [0.75, 1.5] and finite scaled(px) outputs.
#[test]
fn fixed_cx18a_set_text_scale_rejects_non_finite_inputs() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        set_text_scale(bad);
        assert_eq!(text_scale(), 1.0);
        assert_eq!(scaled(14.0), 14.0);
    }
    set_text_scale(0.5);
    assert_eq!(text_scale(), 0.75);
    set_text_scale(3.0);
    assert_eq!(text_scale(), 1.5);
    set_text_scale(1.0);
}

/// Fixed CX-18b: slider_stepped never panics and always returns a finite value within bounds,
/// even when value, min, max, or step is NaN or infinite.
#[test]
fn fixed_cx18b_slider_stepped_total_finite_without_panic() {
    let vals = [
        f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
        -10.0,
        0.0,
        0.5,
        1.0,
        10.0,
    ];
    for &v in &vals {
        for &lo in &vals {
            for &hi in &vals {
                for &st in &[f64::NAN, f64::INFINITY, 0.0, 0.1] {
                    for delta in [-1, 0, 1] {
                        let out = slider_stepped(v, lo, hi, st, delta);
                        assert!(
                            out.is_finite(),
                            "non-finite output {out} for ({v}, {lo}, {hi}, {st}, {delta})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn exhaustive_shell09_material_ground_phoenix_blur_matrix() {
    let materials = [
        Material::Smoke,
        Material::Dialog,
        Material::Raised,
        Material::Panel,
        Material::Control,
        Material::Bar,
        Material::Header,
    ];
    let grounds = [Ground::Void, Ground::Raised, Ground::Art, Ground::Glass];
    for m in materials {
        for g in grounds {
            assert!(!m.blurs(g), "pure AMOLED must not blur ({m:?}, {g:?})");
        }
    }
}
