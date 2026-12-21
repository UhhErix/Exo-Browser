use crate::tokens::icon_stroke;
use rune::{Color, El, Icon};

fn stroke_scale(view: f32, size: f32) -> f32 {
    if size == view || !size.is_finite() || size <= 0.0 {
        return 1.0;
    }
    (icon_stroke(size) / size) * (view / icon_stroke(view))
}

#[rustfmt::skip]
mod marks;
pub use marks::{BROWSER_PAGE, BROWSER_SIDEBAR};

fn mark_at(variants: &'static [Icon; marks::CUTS.len()], size: f32) -> &'static Icon {
    let target = size.round() as u32;
    let index = marks::CUTS.partition_point(|&cut| cut < target);
    let index = index.min(marks::CUTS.len() - 1);
    let previous = index.saturating_sub(1);
    if target.abs_diff(marks::CUTS[previous]) < target.abs_diff(marks::CUTS[index]) {
        &variants[previous]
    } else {
        &variants[index]
    }
}

fn app_tile(size: f32, mark: El) -> El {
    rune::el()
        .size(size, size)
        .radius(size * 0.3)
        .continuous_corners()
        .fill(crate::tokens::app_icon_fill())
        .border(1.0, crate::hairline_strong())
        .center()
        .child(mark)
}

pub fn exo_mark(size: f32, color: Color) -> El {
    rune::icon(mark_at(&marks::LAUNCHER, size), size).color(color)
}

pub fn exo_app_icon(size: f32) -> El {
    app_tile(size, exo_mark(size, Color::WHITE))
}

pub fn exo_browser_mark(size: f32, color: Color) -> El {
    rune::icon(mark_at(&marks::BROWSER, size), size).color(color)
}

pub fn exo_browser_app_icon(size: f32) -> El {
    app_tile(size, exo_browser_mark(size, Color::WHITE))
}

pub fn exo_cinema_mark(size: f32, color: Color) -> El {
    rune::icon(mark_at(&marks::CINEMA, size), size).color(color)
}

pub fn exo_cinema_app_icon(size: f32) -> El {
    app_tile(size, exo_cinema_mark(size, Color::WHITE))
}

macro_rules! glyph {
    ($name:ident, $glyph:expr, $view:expr, $body:expr) => {
        const $name: Icon = Icon {
            name: $glyph,
            view: $view,
            body: $body,
        };
    };
}

macro_rules! icon_fn {
    ($name:ident, $small:ident, $large:ident) => {
        pub fn $name(size: f32, color: Color) -> El {
            let glyph = if size <= 16.0 { &$small } else { &$large };
            icon(glyph, size)
                .icon_stroke_scale(stroke_scale(glyph.view, size))
                .color(color)
        }
    };
}

#[rustfmt::skip]
mod generated;
#[cfg(test)]
#[rustfmt::skip]
mod sources;

pub use generated::*;

pub fn emoji_category_icon(category: &str, size: f32, color: Color) -> El {
    match category {
        "Frequently used" | "Recent" => icon_clock(size, color),
        "Favorites" => icon_star(size, color),
        "Smileys and people" => icon_smile(size, color),
        "Animals and nature" => icon_sparkles(size, color),
        "Food and drink" => icon_heart_outline(size, color),
        "Travel and places" => icon_compass(size, color),
        "Activities" => icon_trophy(size, color),
        "Objects" => icon_tag(size, color),
        "Symbols" => icon_hash(size, color),
        "Flags" => icon_flag(size, color),
        _ => icon_smile(size, color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_scaling_is_continuous_at_the_cut_and_bounded_at_extremes() {
        for view in [16.0, 20.0] {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
                assert_eq!(stroke_scale(view, bad), 1.0);
            }
            for i in 1..=5120 {
                let size = i as f32 / 8.0;
                let scale = stroke_scale(view, size);
                let measured = icon_stroke(view) * size / view * scale;
                assert!((measured - icon_stroke(size)).abs() < 0.00001);
                assert!((0.65..=1.21).contains(&scale));
            }
        }
    }

    #[test]
    fn app_marks_have_clear_edges_and_distinct_silhouettes() {
        for size in [
            12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 56, 60, 64, 72, 80, 96, 120, 128, 144, 160,
            192, 256,
        ] {
            let masks = [&marks::LAUNCHER, &marks::BROWSER, &marks::CINEMA].map(|cuts| {
                let mark = mark_at(cuts, size as f32);
                let mask = rune::text::icon_coverage(mark, size);
                let ink: usize = mask.iter().map(|&a| usize::from(a)).sum();
                let coverage = ink as f32 / (255 * size * size) as f32;
                assert!(
                    (0.17..0.33).contains(&coverage),
                    "{} {size} {coverage}",
                    mark.name
                );
                for line in mask.chunks_exact(size as usize) {
                    assert_eq!(
                        (line[0], line[line.len() - 1]),
                        (0, 0),
                        "{} {size}",
                        mark.name
                    );
                }
                mask
            });
            for (a, b) in [(0, 1), (0, 2), (1, 2)] {
                let diff: u32 = masks[a]
                    .iter()
                    .zip(&masks[b])
                    .map(|(&x, &y)| u32::from(x.abs_diff(y)))
                    .sum();
                assert!(diff > 20 * size * size, "{a} {b} at {size}");
            }
        }
    }

    fn fnv(text: &str) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for c in text.chars().filter(|c| *c != '\r') {
            h ^= c as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    }

    const SOLID_NAMES: [&str; 21] = [
        "icon_bookmark_filled",
        "icon_chat_filled",
        "icon_grid_filled",
        "icon_heart",
        "icon_library_filled",
        "icon_more_horiz",
        "icon_mouse_filled",
        "icon_music_filled",
        "icon_pause",
        "icon_pause_filled",
        "icon_play",
        "icon_skip_back",
        "icon_skip_back_filled",
        "icon_skip_forward",
        "icon_skip_forward_filled",
        "icon_record_dot",
        "icon_settings_filled",
        "icon_sparkles_filled",
        "icon_star_filled",
        "icon_stop",
        "icon_store_filled",
    ];

    struct Knockout {
        glyph: &'static str,
        holes: [&'static [[f32; 2]]; 2],
        outside: [[f32; 2]; 2],
    }

    const KNOCKOUTS: &[Knockout] = &[
        Knockout {
            glyph: "lock-fill",
            holes: [&[[8.0, 10.5]], &[[10.0, 13.0]]],
            outside: [[1.5, 10.5], [2.5, 13.0]],
        },
        Knockout {
            glyph: "keyboard-fill",
            holes: [
                &[[5.0, 6.5], [8.0, 6.5], [11.0, 6.5], [8.0, 9.5]],
                &[[6.0, 8.0], [10.0, 8.0], [14.0, 8.0], [10.0, 12.0]],
            ],
            outside: [[0.6, 8.0], [1.4, 10.0]],
        },
        Knockout {
            glyph: "info-fill",
            holes: [&[[8.0, 5.0], [8.0, 9.5]], &[[10.0, 6.5], [10.0, 12.0]]],
            outside: [[8.0, 0.6], [10.0, 0.9]],
        },
        Knockout {
            glyph: "zoom-in-fill",
            holes: [
                &[[7.0, 7.0], [7.0, 5.5], [5.5, 7.0]],
                &[[9.0, 9.0], [9.0, 7.5], [7.5, 9.0]],
            ],
            outside: [[7.0, 0.8], [9.0, 1.7]],
        },
        Knockout {
            glyph: "eye-fill",
            holes: [&[[8.0, 8.0]], &[[10.0, 10.0]]],
            outside: [[8.0, 2.6], [10.0, 4.0]],
        },
        Knockout {
            glyph: "settings-fill",
            holes: [&[[8.0, 8.0]], &[[10.0, 10.0]]],
            outside: [[8.0, 0.6], [10.0, 1.2]],
        },
        Knockout {
            glyph: "home-fill",
            holes: [&[[8.0, 12.5]], &[[10.0, 15.0]]],
            outside: [[1.1, 10.0], [1.5, 12.0]],
        },
        Knockout {
            glyph: "globe-fill",
            holes: [&[[8.0, 8.0], [5.0, 8.0]], &[[10.0, 10.0], [5.0, 10.0]]],
            outside: [[8.0, 0.6], [10.0, 1.0]],
        },
    ];

    fn glyph(name: &str, index: usize) -> &'static Icon {
        let (_, small, large) = generated::GLYPHS
            .iter()
            .find(|(n, _, _)| *n == name)
            .unwrap_or_else(|| panic!("no icon {name}"));
        [*small, *large][index]
    }

    fn bounds(icon: &Icon, px: u32) -> [usize; 4] {
        let cov = rune::text::icon_coverage(icon, px);
        let side = px as usize;
        let lit: Vec<(usize, usize)> = (0..side * side)
            .filter(|&i| cov[i] > 0)
            .map(|i| (i % side, i / side))
            .collect();
        [
            lit.iter().map(|p| p.0).min().unwrap(),
            lit.iter().map(|p| p.1).min().unwrap(),
            lit.iter().map(|p| p.0).max().unwrap(),
            lit.iter().map(|p| p.1).max().unwrap(),
        ]
    }

    #[test]
    fn knockouts_are_real_holes_and_nothing_paints_outside() {
        const ZOOM: u32 = 8;
        for knockout in KNOCKOUTS {
            for (index, view) in [(0, 16u32), (1, 20u32)] {
                let side = view * ZOOM;
                let cov = rune::text::icon_coverage(glyph(knockout.glyph, index), side);
                let at = |[x, y]: [f32; 2]| {
                    cov[(y * ZOOM as f32) as usize * side as usize + (x * ZOOM as f32) as usize]
                };
                for &hole in knockout.holes[index] {
                    assert_eq!(at(hole), 0, "{} {view}: hole {hole:?}", knockout.glyph);
                }
                let outside = knockout.outside[index];
                assert_eq!(
                    at(outside),
                    0,
                    "{} {view}: paint outside at {outside:?}",
                    knockout.glyph
                );
            }
        }
    }

    #[test]
    fn filled_twins_keep_their_outline_bounds() {
        for (name, _, _) in generated::GLYPHS {
            let Some(outline) = name.strip_suffix("-fill") else {
                continue;
            };
            for (index, px) in [(0, 16u32), (1, 20u32)] {
                let filled = bounds(glyph(name, index), px);
                let stroked = bounds(glyph(outline, index), px);
                assert!(
                    filled.iter().zip(stroked).all(|(a, b)| a.abs_diff(b) <= 1),
                    "{name} {px}: filled {filled:?} outline {stroked:?}"
                );
            }
        }
    }

    #[test]
    fn solid_names_draw_the_filled_twin_and_the_rest_stay_outline() {
        let mut solid = 0;
        for line in include_str!("icons/generated.rs").lines() {
            let Some(args) = line.strip_prefix("icon_fn!(") else {
                continue;
            };
            let args: Vec<&str> = args.trim_end_matches(");").split(", ").collect();
            let (name, glyphs) = (args[0], &args[1..]);
            let filled = glyphs.iter().all(|g| g.contains("_FILL_"));
            if SOLID_NAMES.contains(&name) {
                solid += 1;
                assert!(filled || name == "icon_more_horiz", "{name} must be solid");
            } else if !name.ends_with("_filled") {
                assert!(
                    glyphs.iter().all(|g| !g.contains("_FILL_")),
                    "{name} must stay an outline"
                );
            }
        }
        assert_eq!(solid, SOLID_NAMES.len());
        for index in [0, 1] {
            assert!(
                std::ptr::eq(glyph("more-fill", index), glyph("more", index)),
                "icon_more_horiz draws the dots, which are solid in both twins"
            );
        }
    }

    #[test]
    fn native_sizes_and_filled_glyphs_are_not_reweighted() {
        for (name, small, large) in generated::GLYPHS {
            for (glyph, px) in [(*small, 12_u32), (*large, 32)] {
                assert_eq!(stroke_scale(glyph.view, glyph.view), 1.0);
                if !glyph.body.contains("stroke-width=") {
                    assert_eq!(
                        coverage(glyph, px),
                        rune::text::icon_coverage(glyph, px),
                        "{name} {px}"
                    );
                }
            }
        }
    }

    fn coverage(glyph: &Icon, px: u32) -> Vec<u8> {
        rune::text::icon_coverage_scaled(glyph, px, stroke_scale(glyph.view, px as f32))
    }

    #[test]
    fn every_svg_on_disk_is_part_of_the_generated_set() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
        for folder in ["", "16/"] {
            for entry in std::fs::read_dir(root.join(folder)).unwrap() {
                let file = entry.unwrap().file_name().into_string().unwrap();
                if !file.ends_with(".svg") {
                    continue;
                }
                let name = format!("{folder}{file}");
                assert!(
                    sources::SOURCES.iter().any(|(known, _, _)| *known == name),
                    "{name} is not generated; run tools/gen-icons.mjs"
                );
            }
        }
    }

    #[test]
    fn generated_rust_matches_the_svg_sources() {
        assert_eq!(
            fnv(include_str!("icons/generated.rs")),
            sources::GENERATED_FNV,
            "generated.rs was edited without running tools/gen-icons.mjs"
        );
        for (name, text, hash) in sources::SOURCES {
            assert_eq!(
                fnv(text),
                *hash,
                "source {name} changed; regenerate the icons"
            );
        }
    }

    #[test]
    fn every_icon_rasterises_at_16_and_20() {
        for (name, small, large) in generated::GLYPHS {
            for (glyph, px) in [(*small, 16u32), (*large, 20u32)] {
                let cov = rune::text::icon_coverage(glyph, px);
                let lit = cov.iter().filter(|&&a| a > 0).count();
                assert!(lit > 0, "icon {name} rendered empty coverage at {px}px");
            }
        }
    }

    #[test]
    fn every_icon_rasterises_at_the_scaled_sizes() {
        for (name, small, large) in generated::GLYPHS {
            for px in [
                10u32, 12, 13, 14, 15, 17, 18, 19, 22, 24, 28, 32, 40, 48, 64,
            ] {
                let base = if px <= 16 { *small } else { *large };
                let cov = coverage(base, px);
                let lit = cov.iter().filter(|&&a| a > 0).count();
                assert!(lit > 0, "icon {name} rendered empty coverage at {px}px");
            }
        }
    }

    #[test]
    fn glyph_sheet() {
        let Some(dir) = std::env::var_os("EXO_ICON_PROOFS") else {
            return;
        };
        let root = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&root).unwrap();
        let cols = 16;
        for px in [12_u32, 16, 20, 32, 48] {
            let cell = px as usize + 12;
            let w = cell * cols;
            let h = cell * generated::GLYPHS.len().div_ceil(cols);
            let mut pixels = [0, 0, 0, 255].repeat(w * h);
            for (i, &(_, small, large)) in generated::GLYPHS.iter().enumerate() {
                let base = if px <= 16 { small } else { large };
                let mask = coverage(base, px);
                let x = i % cols * cell + 6;
                let y = i / cols * cell + 6;
                for (j, v) in mask.into_iter().enumerate() {
                    let p = (y + j / px as usize) * w + x + j % px as usize;
                    pixels[p * 4..p * 4 + 3].fill(v);
                }
            }
            rune::render::write_png(
                &root.join(format!("glyphs-{px}.png")),
                w as u32,
                h as u32,
                &pixels,
            )
            .unwrap();
        }
    }
}
