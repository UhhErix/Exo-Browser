//! The page shares one dual-Kawase diffusion chain. Each floating card captures
//! at its paint position. Keyed cards keep independent chains through layer
//! fades, when Rune cannot supply a new view of the window behind the layer.
use rune::compose::DeviceKey;
use rune::{PaintFrame, wgpu::*};

use super::Look;
use super::compositor::{CARD_LIMIT, Params};
use super::regions::BlurRegions;

const FIELD_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const INITIAL_DRAWS: usize = 64;

pub(super) struct Optics {
    pub key: DeviceKey,
    pub format: TextureFormat,
    pub buffer: Buffer,
    tables: Buffer,
    look: Look,
    sampler: Sampler,
    blur_layout: BindGroupLayout,
    down: RenderPipeline,
    up: RenderPipeline,
    material: RenderPipeline,
    empty_material: BindGroup,
    dummy: TextureView,
    layer: Option<(TextureFormat, RenderPipeline)>,
    // Page, retained card views, then one shared live view for additional cards.
    chains: [Option<Chain>; 2 + CARD_LIMIT],
    source_bind: Option<(TextureView, BindGroup)>,
    material_source: Option<(TextureView, BindGroup)>,
    #[cfg(test)]
    pub before_up: Option<Texture>,
}

struct Chain {
    bucket: [u32; 2],
    half: TextureView,
    quarter: TextureView,
    eighth: TextureView,
    to_quarter: BindGroup,
    to_eighth: BindGroup,
    up_quarter: BindGroup,
    up_half: BindGroup,
    material_quarter: BindGroup,
    material_half: BindGroup,
}

fn pipeline(
    f: &PaintFrame<'_>,
    code: &ShaderModule,
    label: &'static str,
    fragment: &'static str,
    format: TextureFormat,
    layout: Option<&PipelineLayout>,
    blend: bool,
) -> RenderPipeline {
    let pipeline = f.device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout,
        vertex: VertexState {
            module: code,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(FragmentState {
            module: code,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend: blend.then_some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: f.pipeline_cache().as_ref(),
    });
    f.note_pipeline_compiled();
    pipeline
}

fn uniform_buffer(device: &Device, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some("glass parameters"),
        size,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bucket_dim(px: u32) -> u32 {
    px.max(16).div_ceil(16) * 16
}

fn render_target(device: &Device, label: &'static str, [width, height]: [u32; 2]) -> TextureView {
    super::note_blur_texture();
    let mut usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    if cfg!(test) {
        usage |= TextureUsages::COPY_SRC;
    }
    device
        .create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FIELD_FORMAT,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn pass_group(
    device: &Device,
    layout: &BindGroupLayout,
    source: &TextureView,
    sampler: &Sampler,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("glass diffusion pass"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(source),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn material_group(
    device: &Device,
    layout: &BindGroupLayout,
    soft: &TextureView,
    fine: &TextureView,
    buffer: &Buffer,
    tables: &Buffer,
    sampler: &Sampler,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("glass optics"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(soft),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(fine),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer,
                    offset: 0,
                    size: BufferSize::new(size_of::<Params>() as u64),
                }),
            },
            BindGroupEntry {
                binding: 4,
                resource: tables.as_entire_binding(),
            },
        ],
    })
}

fn run_pass(
    encoder: &mut CommandEncoder,
    label: &'static str,
    pipeline: &RenderPipeline,
    group: &BindGroup,
    target: &TextureView,
    scissors: [Option<[u32; 4]>; 2],
) {
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(Color::TRANSPARENT),
                store: StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    super::note_blur_pass();
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    if scissors == [None, None] {
        pass.draw(0..4, 0..1);
        #[cfg(any(test, feature = "test-support"))]
        super::BLUR_DRAWS.set(super::BLUR_DRAWS.get() + 1);
    } else {
        for [x, y, w, h] in scissors.into_iter().flatten() {
            pass.set_scissor_rect(x, y, w, h);
            pass.draw(0..4, 0..1);
            #[cfg(any(test, feature = "test-support"))]
            super::BLUR_DRAWS.set(super::BLUR_DRAWS.get() + 1);
        }
    }
}

impl Optics {
    pub fn new(f: &PaintFrame<'_>) -> Self {
        let d = f.device;
        let texture = |binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let blur_layout = d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("glass diffusion"),
            entries: &[
                texture(0),
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bindings = d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("glass"),
            entries: &[
                texture(0),
                texture(1),
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: BufferSize::new(size_of::<Params>() as u64),
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let blur_pipeline_layout = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("glass diffusion"),
            bind_group_layouts: &[Some(&blur_layout)],
            immediate_size: 0,
        });
        let layout = d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("glass"),
            bind_group_layouts: &[Some(&bindings)],
            immediate_size: 0,
        });
        let filter = d.create_shader_module(ShaderModuleDescriptor {
            label: Some("glass diffusion"),
            source: ShaderSource::Wgsl(include_str!("diffuse.wgsl").into()),
        });
        let code = d.create_shader_module(ShaderModuleDescriptor {
            label: Some("glass optics"),
            source: ShaderSource::Wgsl(
                [rune::render::CLIP_WGSL, include_str!("glass.wgsl")]
                    .concat()
                    .into(),
            ),
        });
        let down = pipeline(
            f,
            &filter,
            "glass diffusion down",
            "downsample",
            FIELD_FORMAT,
            Some(&blur_pipeline_layout),
            false,
        );
        let up = pipeline(
            f,
            &filter,
            "glass diffusion up",
            "upsample",
            FIELD_FORMAT,
            Some(&blur_pipeline_layout),
            false,
        );
        let material = |format| {
            pipeline(
                f,
                &code,
                "glass optics",
                "fragment",
                format,
                Some(&layout),
                true,
            )
        };
        let layer_format = f.ui.layer_format();
        let look = super::look();
        let samples = look.tables();
        let tables = uniform_buffer(d, size_of_val(&samples) as u64);
        f.queue
            .write_buffer(&tables, 0, bytemuck::cast_slice(&samples));
        let buffer = uniform_buffer(d, (INITIAL_DRAWS * size_of::<Params>()) as u64);
        let sampler = d.create_sampler(&SamplerDescriptor {
            label: Some("glass"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let material_main = material(f.format);
        let dummy = d
            .create_texture(&TextureDescriptor {
                label: Some("glass empty field"),
                size: Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: FIELD_FORMAT,
                usage: TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let empty_material = material_group(
            d,
            &material_main.get_bind_group_layout(0),
            &dummy,
            &dummy,
            &buffer,
            &tables,
            &sampler,
        );
        Self {
            key: f.device_key(),
            tables,
            look,
            format: f.format,
            buffer,
            sampler,
            blur_layout,
            down,
            up,
            material: material_main,
            empty_material,
            dummy,
            layer: (f.format != layer_format).then(|| (layer_format, material(layer_format))),
            chains: Default::default(),
            source_bind: None,
            material_source: None,
            #[cfg(test)]
            before_up: None,
        }
    }

    fn make_empty(&self, device: &Device) -> BindGroup {
        material_group(
            device,
            &self.material.get_bind_group_layout(0),
            &self.dummy,
            &self.dummy,
            &self.buffer,
            &self.tables,
            &self.sampler,
        )
    }

    pub fn select(&mut self, queue: &Queue, look: Look) {
        if self.look != look {
            self.look = look;
            queue.write_buffer(&self.tables, 0, bytemuck::cast_slice(&look.tables()));
        }
    }

    #[cfg(test)]
    pub fn resident_resources(&self) -> (bool, usize, bool, bool) {
        (
            self.chains[0].is_some(),
            self.chains[1..].iter().flatten().count(),
            self.source_bind.is_some(),
            self.material_source.is_some(),
        )
    }

    #[cfg(test)]
    pub fn page_textures(&self) -> [&Texture; 3] {
        let chain = self.chains[0].as_ref().unwrap();
        [
            chain.half.texture(),
            chain.quarter.texture(),
            chain.eighth.texture(),
        ]
    }

    pub fn release_sources(&mut self) {
        self.source_bind = None;
        self.material_source = None;
    }

    pub fn release_unused_chains(&mut self, active: [bool; CARD_LIMIT + 2]) {
        for (chain, active) in self.chains.iter_mut().zip(active) {
            if !active {
                *chain = None;
            }
        }
    }

    pub fn reserve(&mut self, device: &Device, bytes: usize) {
        if bytes as u64 > self.buffer.size() {
            self.buffer = uniform_buffer(device, bytes.next_power_of_two() as u64);
            let material_layout = self.material.get_bind_group_layout(0);
            for chain in self.chains.iter_mut().flatten() {
                chain.material_quarter = material_group(
                    device,
                    &material_layout,
                    &chain.quarter,
                    &chain.half,
                    &self.buffer,
                    &self.tables,
                    &self.sampler,
                );
                chain.material_half = material_group(
                    device,
                    &material_layout,
                    &chain.half,
                    &chain.half,
                    &self.buffer,
                    &self.tables,
                    &self.sampler,
                );
            }
            self.release_sources();
            self.empty_material = self.make_empty(device);
        }
    }

    fn create_chain(&self, device: &Device, bucket: [u32; 2]) -> Chain {
        let half_size = [bucket[0] / 2, bucket[1] / 2];
        let quarter_size = [bucket[0] / 4, bucket[1] / 4];
        let eighth_size = [bucket[0] / 8, bucket[1] / 8];
        let half = render_target(device, "glass diffusion 1/2", half_size);
        let quarter = render_target(device, "glass diffusion 1/4", quarter_size);
        let eighth = render_target(device, "glass diffusion 1/8", eighth_size);
        let material_layout = self.material.get_bind_group_layout(0);
        Chain {
            bucket,
            to_quarter: pass_group(device, &self.blur_layout, &half, &self.sampler),
            to_eighth: pass_group(device, &self.blur_layout, &quarter, &self.sampler),
            up_quarter: pass_group(device, &self.blur_layout, &eighth, &self.sampler),
            up_half: pass_group(device, &self.blur_layout, &quarter, &self.sampler),
            material_quarter: material_group(
                device,
                &material_layout,
                &quarter,
                &half,
                &self.buffer,
                &self.tables,
                &self.sampler,
            ),
            material_half: material_group(
                device,
                &material_layout,
                &half,
                &half,
                &self.buffer,
                &self.tables,
                &self.sampler,
            ),
            half,
            quarter,
            eighth,
        }
    }

    pub fn diffuse(
        &mut self,
        device: &Device,
        encoder: &mut CommandEncoder,
        source: &TextureView,
        regions: BlurRegions,
        w: usize,
    ) -> f64 {
        if super::optics::direct_sampling() {
            self.source_bind = None;
            let rebound = self
                .material_source
                .as_ref()
                .is_none_or(|(view, _)| view != source);
            if rebound {
                let group = material_group(
                    device,
                    &self.material.get_bind_group_layout(0),
                    source,
                    source,
                    &self.buffer,
                    &self.tables,
                    &self.sampler,
                );
                self.material_source = Some((source.clone(), group));
            }
            return 0.0;
        }
        self.material_source = None;
        let tex = source.texture();
        let (src_w, src_h) = (tex.width(), tex.height());
        let bucket = [bucket_dim(src_w), bucket_dim(src_h)];
        if self.chains[w]
            .as_ref()
            .is_none_or(|chain| chain.bucket != bucket)
        {
            self.chains[w] = Some(self.create_chain(device, bucket));
            self.source_bind = None;
        }
        let rebound = self
            .source_bind
            .as_ref()
            .is_none_or(|(view, _)| view != source);
        if rebound {
            let group = pass_group(device, &self.blur_layout, source, &self.sampler);
            self.source_bind = Some((source.clone(), group));
        }
        let chain = self.chains[w].as_ref().unwrap();
        let source_group = &self.source_bind.as_ref().unwrap().1;
        let levels = self.look.blur_levels();
        let coarsest_div = if levels == 2 { 4 } else { 8 };
        let cw = bucket[0] / coarsest_div;
        let ch = bucket[1] / coarsest_div;
        let scissors = regions.snap([src_w, src_h], [cw, ch]);
        let s_half = scissors.scaled(coarsest_div / 2);
        let s_quarter = scissors.scaled(coarsest_div / 4);
        run_pass(
            encoder,
            "glass down 1/2",
            &self.down,
            source_group,
            &chain.half,
            s_half,
        );
        run_pass(
            encoder,
            "glass down 1/4",
            &self.down,
            &chain.to_quarter,
            &chain.quarter,
            s_quarter,
        );
        #[cfg(test)]
        if w == 0
            && let Some(before) = &self.before_up
        {
            let down = if levels == 2 {
                &chain.half
            } else {
                &chain.quarter
            }
            .texture();
            encoder.copy_texture_to_texture(
                down.as_image_copy(),
                before.as_image_copy(),
                down.size(),
            );
        }
        if levels == 2 {
            run_pass(
                encoder,
                "glass up 1/2",
                &self.up,
                &chain.up_half,
                &chain.half,
                s_half,
            );
        } else {
            run_pass(
                encoder,
                "glass down 1/8",
                &self.down,
                &chain.to_eighth,
                &chain.eighth,
                scissors.scaled(1),
            );
            run_pass(
                encoder,
                "glass up 1/4",
                &self.up,
                &chain.up_quarter,
                &chain.quarter,
                s_quarter,
            );
        }
        scissors.area
    }

    /// Draws a surface from the page or its own floating capture.
    pub fn draw(
        &self,
        pass: &mut RenderPass<'_>,
        format: TextureFormat,
        index: usize,
        chain: usize,
    ) {
        let pipe = match &self.layer {
            Some((fmt, layer)) if *fmt == format => layer,
            _ => &self.material,
        };
        let bind_group = if super::optics::direct_sampling() {
            self.material_source
                .as_ref()
                .map_or(&self.empty_material, |(_, group)| group)
        } else {
            match &self.chains[chain] {
                Some(chain) if self.look.blur_levels() == 2 => &chain.material_half,
                Some(chain) => &chain.material_quarter,
                None => &self.empty_material,
            }
        };
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, bind_group, &[(index * size_of::<Params>()) as u32]);
        pass.draw(0..4, 0..1);
    }
}
