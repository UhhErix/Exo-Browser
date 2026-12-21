use std::cell::RefCell;
use std::rc::Rc;

use super::GlassCompositor;
use crate::glass::{self, Look};
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig};
use rune::wgpu::*;
use rune::{App, AppSpec, Cx, EffectCompositor, El, PaintFrame, el};

struct Shared(Rc<RefCell<GlassCompositor>>);
impl EffectCompositor for Shared {
    fn render(&mut self, frame: &mut PaintFrame<'_>) {
        self.0.borrow_mut().render(frame);
    }
}

fn stepper<S: 'static>(app: App<S>, size: (f32, f32)) -> HeadlessStepper<S> {
    app.headless_stepper(HeadlessStepperConfig {
        size: Some(size),
        scale: 1.,
        gpu_timestamps: false,
        ..Default::default()
    })
    .unwrap()
}

fn scene(bright: &bool, _: &mut Cx<bool>) -> El {
    glass::begin_frame();
    let pill = el().absolute(192., 136.).size(128., 48.).radius(24.);
    el().w_full()
        .h_full()
        .fill(if *bright { crate::FG } else { crate::BG })
        .child(glass::frame_capture())
        .child(glass::rounded_surface(pill, false))
}

fn read_pixels(device: &Device, queue: &Queue, texture: &Texture) -> Vec<u8> {
    let row = texture.width() * texture.format().block_copy_size(None).unwrap();
    assert_eq!(row % 256, 0);
    let read = device.create_buffer(&BufferDescriptor {
        label: Some("glass coverage"),
        size: u64::from(row) * u64::from(texture.height()),
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &read,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(texture.height()),
            },
        },
        Extent3d {
            width: texture.width(),
            height: texture.height(),
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = read.slice(..);
    let (send, receive) = std::sync::mpsc::channel();
    slice.map_async(MapMode::Read, move |result| send.send(result).unwrap());
    device.poll(PollType::wait_indefinitely()).unwrap();
    receive.recv().unwrap().unwrap();
    let pixels = slice.get_mapped_range().unwrap().to_vec();
    read.unmap();
    pixels
}

struct Probe {
    #[cfg(windows)]
    _exclusive: std::sync::MutexGuard<'static, ()>,
}

impl Probe {
    fn begin() -> Self {
        Self {
            #[cfg(windows)]
            _exclusive: crate::proof::gpu_test_guard(),
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        glass::set_diffusion_override(None);
        glass::set_adaptive_override(None);
        glass::set_look(Look::default());
        glass::uninstall();
    }
}
#[test]
fn a_skipped_capture_leaves_the_actual_backdrop_untouched() {
    let _probe = Probe::begin();
    glass::set_look(Look::Bold);
    let size = (512., 320.);
    let app = App::new(AppSpec::new("Backdrop reuse", size, || true, scene))
        .effect_compositor(glass::compositor());
    let mut step = stepper(app, size);
    let mut capture = |bright, adaptive| {
        glass::set_adaptive_override(Some(adaptive));
        *step.state_mut() = bright;
        step.runtime_mut().invalidate();
        step.renderer().reset_frame_draw_stats();
        step.step_frame().unwrap();
        let passes = step.renderer().take_frame_draw_stats().render_passes;
        let gpu = step.gpu();
        let backdrop = &step.renderer().core.backdrops[0].view;
        let raw = read_pixels(&gpu.device, &gpu.queue, backdrop.texture());
        eprintln!(
            "backdrop bright={bright} adaptive={adaptive} passes={passes} first_byte={}",
            raw[0]
        );
        (passes, raw)
    };
    let (first, white) = capture(true, false);
    let (skipped, held) = capture(false, true);
    let (restored, black) = capture(false, false);
    let (active, lit) = capture(true, true);
    assert_eq!((first, skipped, restored, active), (2, 1, 2, 2));
    assert!(
        white == held && white == lit,
        "dark frame overwrote the last capture"
    );
    assert!(
        white != black,
        "a full frame must update the actual texture"
    );
}

fn snapshot_downsample<S: 'static>(
    renderer: &RefCell<GlassCompositor>,
    step: &HeadlessStepper<S>,
    look: Look,
) -> usize {
    let overwritten = look.blur_levels() - 2;
    {
        let mut fields = renderer.borrow_mut();
        let optics = fields.gpu.as_mut().unwrap();
        let down = optics.page_textures()[overwritten];
        optics.before_up = Some(step.gpu().device.create_texture(&TextureDescriptor {
            label: Some("downsample before upsampling"),
            size: down.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: down.format(),
            usage: TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
            view_formats: &[],
        }));
    }
    overwritten
}

#[test]
fn separated_bars_leave_the_centre_of_each_diffusion_level_untouched() {
    fn bars(&(near, height): &(bool, f32), _: &mut Cx<(bool, f32)>) -> El {
        glass::begin_frame();
        let y = if near { height * 0.5 - 48.25 } else { 7.25 };
        let bottom = height - y - 40.;
        let pill =
            |x, y| glass::rounded_surface(el().absolute(x, y).size(156.5, 40.).radius(20.), false);
        el().w_full()
            .h_full()
            .fill(crate::FG)
            .child(el().absolute(64., y + 2.).size(32., 45.).fill(crate::BG))
            .child(el().absolute(392., bottom).size(17., 37.).fill(crate::BG))
            .child(glass::frame_capture())
            .child(pill(331.25, bottom))
            .child(pill(9.75, y))
            .child(pill(183.5, y))
    }
    let _probe = Probe::begin();
    let size = (512., 512.);
    let renderer = Rc::new(RefCell::new(glass::compositor()));
    let make = |renderer| {
        let spec = AppSpec::new("Separated controls", size, || (false, 512.), bars);
        stepper(App::new(spec).effect_compositor(Shared(renderer)), size)
    };
    let mut adaptive = make(renderer.clone());
    let mut full = make(Rc::new(RefCell::new(glass::compositor())));
    for look in [Look::Bold, Look::CalmClear] {
        glass::set_look(look);
        for (w, h) in [size, (509., 501.)] {
            for step in [&mut adaptive, &mut full] {
                step.resize((w, h), 1.).unwrap();
            }
            glass::set_adaptive_override(Some(true));
            adaptive.runtime_mut().invalidate();
            adaptive.step_frame().unwrap();
            let overwritten = snapshot_downsample(&renderer, &adaptive, look);
            glass::reset_blur_texture_allocations();
            for near in [false, true, false] {
                let render = |step: &mut HeadlessStepper<(bool, f32)>, enabled| {
                    glass::set_adaptive_override(Some(enabled));
                    *step.state_mut() = (near, h);
                    step.runtime_mut().invalidate();
                    step.renderer().reset_frame_draw_stats();
                    step.step_frame().unwrap();
                    let passes = step.renderer().take_frame_draw_stats().render_passes;
                    assert_eq!((glass::surfaces_active_last_frame(), passes), (3, 2));
                    assert_eq!(glass::backdrop_captures_last_frame(), 1);
                    assert_eq!(
                        glass::blur_passes_last_frame(),
                        look.blur_levels() as u32 + 1
                    );
                    let draws = if enabled && !near { 2 } else { 1 };
                    assert_eq!(
                        glass::blur_draws_last_frame(),
                        draws * glass::blur_passes_last_frame()
                    );
                    assert_eq!(glass::fallback_draws_last_frame(), 0);
                    step.read_rgba_buffer().unwrap()
                };
                let allocations = glass::blur_texture_allocations();
                let frame = render(&mut adaptive, true);
                let area = glass::blurred_area_pixels_last_frame();
                assert_eq!(glass::blur_texture_allocations(), allocations);
                let reference = render(&mut full, false);
                assert!(
                    frame.bytes == reference.bytes,
                    "{look:?} {w}x{h} near={near}"
                );
                let fields = renderer.borrow();
                let optics = fields.gpu.as_ref().unwrap();
                let gpu = adaptive.gpu();
                let levels = optics.page_textures().into_iter().take(look.blur_levels());
                let mut downsample = None;
                let mut upsample = None;
                for (index, target) in levels
                    .chain([optics.before_up.as_ref().unwrap()])
                    .enumerate()
                {
                    let pixels = read_pixels(&gpu.device, &gpu.queue, target);
                    let width = target.width() as usize;
                    let rows = target.height() as usize;
                    if !near && w == 512. && (index == overwritten || index == look.blur_levels()) {
                        // Just inside the black stripe: the downsample taps see only black,
                        // while the larger upsample footprint also reaches its white neighbour.
                        let div = 512 / width;
                        let at = 8 * ((28 / div) * width + 64 / div + 1);
                        let red = u16::from_le_bytes([pixels[at], pixels[at + 1]]);
                        if index == overwritten {
                            upsample = Some(red);
                        } else {
                            downsample = Some(red);
                        }
                    }
                    let written = |i: usize| pixels[8 * i + 6..8 * i + 8] == [0, 0x3c];
                    let middle = width * (rows / 2);
                    let ink = (middle..middle + width).any(written);
                    assert_eq!(
                        ink, near,
                        "centre row: {look:?} {w}x{h}, level width={width}"
                    );
                    if !near {
                        assert!(written(width / 5));
                        assert!(written((rows - 1) * width + 4 * width / 5));
                        assert!(area < f64::from(w * h) / 2.);
                    }
                    let count = (0..width * rows).filter(|&i| written(i)).count();
                    let measured = count as f64 * f64::from(w * h) / (width * rows) as f64;
                    assert!((area - measured).abs() < 0.01);
                }
                if !near && w == 512. {
                    assert_eq!(
                        downsample,
                        Some(0),
                        "{look:?}: snapshot taken after upsampling"
                    );
                    assert!(upsample.is_some_and(|v| v > 0 && v < 0x3c00));
                }
            }
            renderer.borrow_mut().gpu.as_mut().unwrap().before_up = None;
        }
    }
}

#[test]
fn diffusion_scissors_limit_actual_gpu_writes() {
    let _probe = Probe::begin();
    let size = (512., 320.);
    let renderer = Rc::new(RefCell::new(glass::compositor()));
    let spec = AppSpec::new("Scissor coverage", size, || true, scene);
    let app = App::new(spec).effect_compositor(Shared(renderer.clone()));
    let mut step = stepper(app, size);
    for look in [Look::Bold, Look::CalmClear] {
        glass::set_look(look);
        step.runtime_mut().invalidate();
        step.step_frame().unwrap();
        let overwritten = snapshot_downsample(&renderer, &step, look);
        for adaptive in [false, true, false] {
            glass::set_adaptive_override(Some(adaptive));
            step.runtime_mut().invalidate();
            step.step_frame().unwrap();
            let fields = renderer.borrow();
            let gpu = step.gpu();
            let optics = fields.gpu.as_ref().unwrap();
            let down = optics.before_up.as_ref().unwrap();
            let targets = optics
                .page_textures()
                .into_iter()
                .take(look.blur_levels())
                .enumerate();
            for (pass, (i, field)) in targets.chain([(overwritten, down)]).enumerate() {
                // Diffusion writes alpha 1 over a transparent clear on Rgba16Float targets.
                let actual = read_pixels(&gpu.device, &gpu.queue, field)
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .filter(|rgba| rgba[6..8] == [0, 0x3c])
                    .count() as u32;
                let total = field.width() * field.height();
                assert!(actual > 0);
                assert_eq!(
                    actual < total,
                    adaptive,
                    "GPU scissor missing: {look:?} level {i} readback {pass} {actual}/{total}"
                );
                let factor = 2u32 << i;
                assert_eq!(
                    f64::from(actual * factor * factor),
                    glass::blurred_area_pixels_last_frame()
                );
            }
        }
        renderer.borrow_mut().gpu.as_mut().unwrap().before_up = None;
    }
}

#[test]
fn card_only_frames_leave_no_unused_window_capture_or_card_chain() {
    fn cards(&(page, count): &(bool, usize), _: &mut Cx<(bool, usize)>) -> El {
        glass::begin_frame();
        let mut root = el()
            .w_full()
            .h_full()
            .fill(crate::FG)
            .child(glass::frame_capture());
        if page {
            let pill = el().absolute(50., 108.).size(128., 44.).radius(22.);
            root = root.child(glass::rounded_surface(pill, false));
        }
        for (i, key) in ["drawer", "dialog"].into_iter().take(count).enumerate() {
            let el = el()
                .key(key)
                .absolute(20. + i as f32 * 128., 20.)
                .size(112., 80.);
            root = root.child(glass::floating_surface(el));
        }
        root
    }
    let _probe = Probe::begin();
    glass::set_look(Look::Bold);
    glass::set_adaptive_override(Some(false));
    let size = (320., 160.);
    let renderer = Rc::new(RefCell::new(glass::compositor()));
    let spec = AppSpec::new("Opening and closing cards", size, || (true, 0), cards);
    let app = App::new(spec).effect_compositor(Shared(renderer.clone()));
    let mut step = stepper(app, size);
    for (direct, page, count) in [
        (false, true, 0),
        (false, true, 2),
        (false, false, 2),
        (false, false, 1),
        (false, false, 0),
        (false, true, 1),
        (true, true, 1),
        (true, false, 1),
        (true, false, 0),
        (false, true, 0),
        (false, false, 0),
    ] {
        glass::set_diffusion_override(direct.then_some(0.));
        *step.state_mut() = (page, count);
        step.runtime_mut().invalidate();
        step.renderer().reset_frame_draw_stats();
        step.step_frame().unwrap();
        let passes = step.renderer().take_frame_draw_stats().render_passes;
        let resources = renderer.borrow().gpu.as_ref().unwrap().resident_resources();
        let captures = count + usize::from(page);
        let live = captures > 0;
        assert_eq!(
            resources,
            (
                page && !direct,
                if direct { 0 } else { count },
                live && !direct,
                live && direct
            ),
            "unexpected resources for page={page} cards={count} direct={direct}"
        );
        assert_eq!(
            passes,
            captures as u8 + 1,
            "only visible surfaces need captures"
        );
        assert_eq!(glass::backdrop_captures_last_frame(), captures as u32);
        let expected_area = if direct {
            0.
        } else {
            captures as f64 * 320. * 160.
        };
        assert_eq!(glass::blurred_area_pixels_last_frame(), expected_area);
    }
    glass::set_adaptive_override(Some(true));
    let mut render = |count| {
        *step.state_mut() = (true, count);
        step.runtime_mut().invalidate();
        step.step_frame().unwrap();
        glass::blurred_area_pixels_last_frame()
    };
    let page = render(0);
    let window = 320. * 160.;
    assert!(page > 0. && page < window);
    let with_cards = render(2);
    assert!(with_cards > page && with_cards < page + 2. * window);
}
