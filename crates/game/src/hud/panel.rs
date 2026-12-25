//! Build immutable draw packets on the UI worker. The render thread only
//! uploads changes and issues the visible batches on a deferred context.
use super::*;
pub use imgui;
use imgui::{DrawCmd, DrawVert, FontConfig, FontSource, ImColor32};
use std::ops::Range;
use std::sync::Arc;
use windows::Win32::Foundation::RECT;

#[allow(dead_code)]
pub mod theme {
    include!(concat!(env!("OUT_DIR"), "/theme.rs"));
}

impl Frame {
    /// Map normalized client coordinates into the draw packet. Keep positions
    /// outside the panel outside, even if a button touches its edge.
    pub fn panel_position(self, [x, y]: [f32; 2], [w, h]: [u32; 2]) -> [f32; 2] {
        [
            (x * self.screen.0 as f32 - self.left as f32) * w as f32 / self.width as f32,
            (y * self.screen.1 as f32 - self.top as f32) * h as f32 / self.height as f32,
        ]
    }
}

const WIDTH: u32 = 600;
const HEIGHT: u32 = 88;
const CELL: u32 = WIDTH / 5;
const SHADER: &str = r#"
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD; float4 color : COLOR; };
Vertex vs(float2 pos : POSITION, float2 uv : TEXCOORD, float4 color : COLOR) {
    Vertex v;
    v.position = float4(pos,0,1);
    v.uv = uv;
    v.color = color;
    return v;
}
Texture2D<float> atlas : register(t0);
float4 ps(Vertex v) : SV_Target {
    uint w, h;
    atlas.GetDimensions(w,h);
    float2 uv = v.uv * float2(w,h);
    // The font has 3x horizontal oversampling. Use the vertical footprint
    // to select the 1x path. Sample the centers of the four 2x pixels.
    if (abs(ddy(uv.y)) > 1.5) {
        int3 p = int3(uv - float2(1.5,0.5), 0);
        float coverage = atlas.Load(p) + atlas.Load(p + int3(3,0,0))
            + atlas.Load(p + int3(0,1,0)) + atlas.Load(p + int3(3,1,0));
        return float4(v.color.rgb, v.color.a * coverage * 0.25);
    }
    return float4(v.color.rgb, v.color.a * atlas.Load(int3(uv,0)));
}
"#;

const IMAGE_SHADER: &str = r#"
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD; float4 color : COLOR; };
Texture2D<float4> image : register(t0);
float4 ps(Vertex v) : SV_Target {
    uint w, h;
    image.GetDimensions(w,h);
    return v.color * image.Load(int3(clamp(v.uv * float2(w,h), 0, float2(w-1,h-1)), 0));
}
"#;

#[derive(Debug)]
struct Assets {
    shaders: Shaders,
    image_shader: Vec<u8>,
    mask: Vec<u8>,
    size: (u32, u32),
}

/// Unpremultiplied RGBA8. Texture IDs are one-based indices in the packet.
#[derive(Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
struct Batch {
    clip: [f32; 4],
    texture: usize,
    vertices: Range<u32>,
}

#[derive(Debug)]
pub struct Panel {
    assets: Arc<Assets>,
    extent: [u32; 2],
    pictures: Vec<Arc<Picture>>,
    vertices: Arc<Vec<DrawVert>>,
    batches: Vec<Batch>,
    ranges: Vec<Range<usize>>,
}

/// Keep the context on its creator thread, including destruction.
pub struct Composer {
    ctx: imgui::Context,
    assets: Arc<Assets>,
}

impl std::fmt::Debug for Composer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Composer")
            .field("atlas_size", &self.assets.size)
            .finish_non_exhaustive()
    }
}

impl Composer {
    pub fn new() -> Option<Self> {
        let shaders = Shaders {
            vertex: bytecode(SHADER, s!("vs"), s!("vs_4_0"))?,
            pixel: bytecode(SHADER, s!("ps"), s!("ps_4_0"))?,
        };
        let mut ctx = imgui::Context::create();
        ctx.set_ini_filename(None);
        ctx.set_log_filename(None);
        ctx.io_mut().display_size = [WIDTH as f32, HEIGHT as f32];
        let semi = include_bytes!("../../../ui/fonts/IBMPlexSans-SemiBold.ttf").as_slice();
        let normal = include_bytes!("../../../ui/fonts/IBMPlexSans-Regular.ttf").as_slice();
        let bold = include_bytes!("../../../ui/fonts/IBMPlexSans-Bold.ttf").as_slice();
        for (data, size) in [
            (semi, theme::BODY_SIZE),
            (normal, theme::BODY_SIZE),
            (normal, theme::CAPTION_SIZE),
            (bold, theme::SCORE_SIZE),
        ] {
            ctx.fonts().add_font(&[FontSource::TtfData {
                data,
                size_pixels: 2.5 * size as f32,
                config: Some(FontConfig {
                    oversample_h: 3,
                    oversample_v: 1,
                    glyph_ranges: imgui::FontGlyphRanges::from_slice(&[
                        0x20, 0xff, 0x400, 0x52f, 0x2000, 0x206f, 0x2116, 0x2116, 0,
                    ]),
                    ..Default::default()
                }),
            }]);
        }
        // Summary numbers use a larger weight and a small glyph set.
        ctx.fonts().add_font(&[FontSource::TtfData {
            data: bold,
            size_pixels: 2.5 * theme::STAT_SIZE as f32,
            config: Some(FontConfig {
                oversample_h: 2,
                oversample_v: 1,
                glyph_ranges: imgui::FontGlyphRanges::from_slice(&[0x20, 0x3a, 0x2013, 0x2014, 0]),
                ..Default::default()
            }),
        }]);
        // Headings include localized names, unlike the numeric summary face.
        ctx.fonts().add_font(&[FontSource::TtfData {
            data: semi,
            size_pixels: 2.5 * theme::PROFILE_NAME_SIZE as f32,
            config: Some(FontConfig {
                oversample_h: 2,
                oversample_v: 1,
                glyph_ranges: imgui::FontGlyphRanges::from_slice(&[
                    0x20, 0xff, 0x400, 0x52f, 0x2000, 0x206f, 0x2116, 0x2116, 0,
                ]),
                ..Default::default()
            }),
        }]);
        let atlas = ctx.fonts().build_alpha8_texture();
        let size = (atlas.width, atlas.height);
        let mask = atlas.data.to_vec();
        let image_shader = bytecode(IMAGE_SHADER, s!("ps"), s!("ps_4_0"))?;
        Some(Self {
            ctx,
            assets: Arc::new(Assets {
                shaders,
                image_shader,
                size,
                mask,
            }),
        })
    }

    pub fn compose(
        &mut self,
        extent: [u32; 2],
        pictures: Vec<Arc<Picture>>,
        draw: impl FnOnce(&imgui::Ui),
    ) -> Option<Panel> {
        let mut panel = self.empty(extent, pictures)?;
        self.append(&mut panel, draw)?;
        Some(panel)
    }

    fn empty(&self, extent: [u32; 2], pictures: Vec<Arc<Picture>>) -> Option<Panel> {
        if extent.iter().any(|d| !(1..=8192).contains(d)) {
            return None;
        }
        Some(Panel {
            assets: self.assets.clone(),
            extent,
            pictures,
            vertices: Arc::default(),
            batches: vec![],
            ranges: vec![],
        })
    }

    fn append(&mut self, panel: &mut Panel, draw: impl FnOnce(&imgui::Ui)) -> Option<()> {
        let [w, h] = panel.extent.map(|d| d as f32);
        self.ctx.io_mut().display_size = [w, h];
        draw(self.ctx.frame());
        let first = panel.batches.len();
        let vertices = Arc::get_mut(&mut panel.vertices)?;
        for list in self.ctx.render().draw_lists() {
            for cmd in list.commands() {
                let DrawCmd::Elements {
                    count,
                    cmd_params: p,
                } = cmd
                else {
                    return None;
                };
                if count == 0 {
                    continue;
                }
                let texture = p.texture_id.id();
                if texture > panel.pictures.len() || vertices.len().checked_add(count)? > 1_000_000
                {
                    return None;
                }
                let start = vertices.len() as u32;
                for &index in list
                    .idx_buffer()
                    .get(p.idx_offset..p.idx_offset.checked_add(count)?)?
                {
                    let mut v = *list
                        .vtx_buffer()
                        .get(p.vtx_offset.checked_add(index as usize)?)?;
                    v.pos = [v.pos[0] * 2. / w - 1., 1. - v.pos[1] * 2. / h];
                    vertices.push(v);
                }
                panel.batches.push(Batch {
                    clip: p.clip_rect,
                    texture,
                    vertices: start..vertices.len() as u32,
                });
            }
        }
        if first == panel.batches.len() {
            return None;
        }
        panel.ranges.push(first..panel.batches.len());
        Some(())
    }
}

fn rgb([r, g, b]: [u8; 3]) -> ImColor32 {
    ImColor32::from_rgb(r, g, b)
}

impl Panel {
    /// Called once by the plugin worker, before installing the preview.
    pub fn prepare() -> Option<Self> {
        let mut composer = Composer::new()?;
        let mut panel = composer.empty([WIDTH, HEIGHT], vec![])?;
        for selected in 0..5 {
            composer.append(&mut panel, |ui| {
                let list = ui.get_background_draw_list();
                for (i, label) in crate::badge::SPEEDS.iter().enumerate() {
                    let x = (i as u32 * CELL) as f32;
                    let active = i == selected;
                    let end = x + CELL as f32;
                    list.add_rect(
                        [x, 0.],
                        [end, HEIGHT as f32],
                        rgb(if active {
                            theme::SELECTED_CONTROL
                        } else {
                            theme::PANEL
                        }),
                    )
                    .filled(true)
                    .build();
                    if active {
                        list.add_rect(
                            [x, (HEIGHT - 2 * theme::SELECTION_WIDTH as u32) as f32],
                            [end, HEIGHT as f32],
                            rgb(theme::GOLD),
                        )
                        .filled(true)
                        .build();
                    }
                    let [w, h] = ui.calc_text_size(label);
                    list.add_text(
                        [x + (CELL as f32 - w) * 0.5, (HEIGHT as f32 - h) * 0.5],
                        rgb(if active { theme::GOLD } else { theme::TEXT }),
                        label,
                    );
                }
            })?;
        }
        Some(panel)
    }
}

#[derive(Debug)]
struct Resources {
    assets: Arc<Assets>,
    geometry: std::sync::Weak<Vec<DrawVert>>,
    capacity: usize,
    pictures: Vec<(std::sync::Weak<Picture>, ID3D11ShaderResourceView)>,
    image_ps: ID3D11PixelShader,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    vertices: ID3D11Buffer,
    atlas: ID3D11ShaderResourceView,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
}

impl Resources {
    fn upload(&mut self, panel: &Panel) -> Option<()> {
        if self.geometry.ptr_eq(&Arc::downgrade(&panel.vertices)) {
            return Some(());
        }
        let mut pictures = Vec::with_capacity(panel.pictures.len());
        for image in &panel.pictures {
            let key = Arc::downgrade(image);
            if let Some((_, view)) = self.pictures.iter().find(|(k, _)| k.ptr_eq(&key)) {
                pictures.push((key, view.clone()));
                continue;
            }
            if !(1..=2048).contains(&image.width)
                || !(1..=2048).contains(&image.height)
                || image.rgba.len() != (4 * image.width * image.height) as usize
            {
                return None;
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: image.width,
                Height: image.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let pixels = D3D11_SUBRESOURCE_DATA {
                pSysMem: image.rgba.as_ptr().cast(),
                SysMemPitch: image.width * 4,
                ..Default::default()
            };
            let (mut resource, mut view) = (None, None);
            // SAFETY: size and pitch were checked above. D3D copies the bytes during creation.
            unsafe {
                self.device
                    .CreateTexture2D(&desc, Some(&pixels), Some(&mut resource))
                    .ok()?;
                self.device
                    .CreateShaderResourceView(&resource?, None, Some(&mut view))
                    .ok()?;
            }
            pictures.push((key, view?));
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the dynamic buffer holds at least this many vertices. No
        // buffer reference survives Unmap. Complete the upload on the immediate
        // context before submitting the draw list, including on cached frames.
        unsafe {
            let immediate = self.device.GetImmediateContext().ok()?;
            immediate
                .Map(
                    &self.vertices,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )
                .ok()?;
            std::ptr::copy_nonoverlapping(
                panel.vertices.as_ptr(),
                mapped.pData.cast(),
                panel.vertices.len(),
            );
            immediate.Unmap(&self.vertices, 0);
        }
        self.geometry = Arc::downgrade(&panel.vertices);
        self.pictures = pictures;
        Some(())
    }

    fn new(device: ID3D11Device, panel: &Panel) -> Option<Self> {
        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: 7,
        };
        let raster_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ScissorEnable: true.into(),
            ..Default::default()
        };
        let element = |name, format, offset: usize| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: offset as u32,
            ..Default::default()
        };
        let elements = [
            element(
                s!("POSITION"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(DrawVert, pos),
            ),
            element(
                s!("TEXCOORD"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(DrawVert, uv),
            ),
            element(
                s!("COLOR"),
                DXGI_FORMAT_R8G8B8A8_UNORM,
                std::mem::offset_of!(DrawVert, col),
            ),
        ];
        let mut image_ps = None;
        let capacity = panel.vertices.len().next_power_of_two();
        let buffer = D3D11_BUFFER_DESC {
            ByteWidth: (capacity * size_of::<DrawVert>()).try_into().ok()?,
            Usage: D3D11_USAGE_DYNAMIC,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let (width, height) = panel.assets.size;
        if panel.assets.mask.len() != width as usize * height as usize {
            return None;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let pixels = D3D11_SUBRESOURCE_DATA {
            pSysMem: panel.assets.mask.as_ptr().cast(),
            SysMemPitch: width,
            ..Default::default()
        };
        let (
            mut context,
            mut vs,
            mut ps,
            mut layout,
            mut vertices,
            mut texture,
            mut atlas,
            mut blend,
            mut raster,
        ) = Default::default();
        // SAFETY: immutable initial data stays alive for creation. Offsets refer to
        // the C-layout DrawVert and all descriptors and shader inputs match it.
        unsafe {
            device.CreateDeferredContext(0, Some(&mut context)).ok()?;
            device
                .CreateVertexShader(&panel.assets.shaders.vertex, None, Some(&mut vs))
                .ok()?;
            device
                .CreatePixelShader(&panel.assets.shaders.pixel, None, Some(&mut ps))
                .ok()?;
            device
                .CreatePixelShader(&panel.assets.image_shader, None, Some(&mut image_ps))
                .ok()?;
            device
                .CreateInputLayout(&elements, &panel.assets.shaders.vertex, Some(&mut layout))
                .ok()?;
            device
                .CreateBuffer(&buffer, None, Some(&mut vertices))
                .ok()?;
            device
                .CreateTexture2D(&desc, Some(&pixels), Some(&mut texture))
                .ok()?;
            device
                .CreateShaderResourceView(&texture?, None, Some(&mut atlas))
                .ok()?;
            device
                .CreateBlendState(&blend_desc, Some(&mut blend))
                .ok()?;
            device
                .CreateRasterizerState(&raster_desc, Some(&mut raster))
                .ok()?;
        }
        Some(Self {
            device,
            assets: panel.assets.clone(),
            geometry: Default::default(),
            capacity,
            pictures: vec![],
            image_ps: image_ps?,
            context: context?,
            vs: vs?,
            ps: ps?,
            layout: layout?,
            vertices: vertices?,
            atlas: atlas?,
            blend: blend?,
            raster: raster?,
        })
    }
}

#[derive(Default, Debug)]
pub struct PanelRenderer(Option<Resources>);
impl PanelRenderer {
    /// # Safety
    /// The caller owns a live swap chain and its immediate context for this call.
    pub unsafe fn paint(
        &mut self,
        raw: *mut core::ffi::c_void,
        panel: &Panel,
        selection: u8,
    ) -> Option<Frame> {
        let range = panel.ranges.get(selection as usize)?;
        // SAFETY: borrow only until the end of the current frame.
        let (back, device, desc) = unsafe {
            let chain = IDXGISwapChain::from_raw_borrowed(&raw)?;
            let back: ID3D11Texture2D = chain.GetBuffer(0).ok()?;
            let mut desc = Default::default();
            back.GetDesc(&mut desc);
            let device = back.GetDevice().ok()?;
            (back, device, desc)
        };
        Frame::for_buffer(&desc)?;
        if !matches!(
            desc.Format,
            DXGI_FORMAT_R8G8B8A8_UNORM
                | DXGI_FORMAT_B8G8R8A8_UNORM
                | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
                | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        ) {
            return None;
        }
        if self.0.as_ref().is_none_or(|r| {
            r.device != device
                || !Arc::ptr_eq(&r.assets, &panel.assets)
                || r.capacity < panel.vertices.len()
        }) {
            self.0 = Resources::new(device, panel);
        }
        let r = self.0.as_mut()?;
        r.upload(panel)?;
        let [w, h] = panel.extent;
        let scale = (if desc.Height >= 1800 { 1.0_f32 } else { 0.5 })
            .min(desc.Width as f32 / w as f32)
            .min(desc.Height as f32 / h as f32);
        let width = ((w as f32 * scale).round() as u32).clamp(1, desc.Width);
        let height = ((h as f32 * scale).round() as u32).clamp(1, desc.Height);
        let frame = Frame {
            screen: (desc.Width, desc.Height),
            width,
            height,
            left: (desc.Width - width) / 2,
            top: (desc.Height - height) / 2,
        };
        let viewport = D3D11_VIEWPORT {
            TopLeftX: frame.left as f32,
            TopLeftY: frame.top as f32,
            Width: width as f32,
            Height: height as f32,
            MaxDepth: 1.,
            ..Default::default()
        };
        let ctx = &r.context;
        let (mut target, mut commands) = (None, None);
        // SAFETY: only the dedicated deferred context is modified. Finish clears
        // its bindings and Execute restores the game's immediate state.
        unsafe {
            let immediate = r.device.GetImmediateContext().ok()?;
            r.device
                .CreateRenderTargetView(&back, None, Some(&mut target))
                .ok()?;
            ctx.OMSetRenderTargets(Some(&[target]), None);
            ctx.OMSetBlendState(&r.blend, None, u32::MAX);
            ctx.RSSetState(&r.raster);
            ctx.RSSetViewports(Some(&[viewport]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(&r.layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(r.vertices.clone())),
                Some(&(size_of::<DrawVert>() as u32)),
                Some(&0),
            );
            ctx.VSSetShader(&r.vs, None);
            let mut last = None;
            for batch in &panel.batches[range.clone()] {
                let [x, y, right, bottom] = batch.clip;
                let horizontal = |v: f32| {
                    (frame.left as f32 + v.clamp(0., w as f32) * width as f32 / w as f32).round()
                        as i32
                };
                let vertical = |v: f32| {
                    (frame.top as f32 + v.clamp(0., h as f32) * height as f32 / h as f32).round()
                        as i32
                };
                let clip = RECT {
                    left: horizontal(x),
                    top: vertical(y),
                    right: horizontal(right),
                    bottom: vertical(bottom),
                };
                if clip.right <= clip.left || clip.bottom <= clip.top {
                    continue;
                }
                ctx.RSSetScissorRects(Some(&[clip]));
                if last != Some(batch.texture) {
                    let (shader, view) = if batch.texture == 0 {
                        (&r.ps, &r.atlas)
                    } else {
                        (&r.image_ps, &r.pictures[batch.texture - 1].1)
                    };
                    ctx.PSSetShader(shader, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(view.clone())]));
                    last = Some(batch.texture);
                }
                ctx.Draw(
                    batch.vertices.end - batch.vertices.start,
                    batch.vertices.start,
                );
            }
            if ctx.FinishCommandList(false, Some(&mut commands)).is_err() {
                self.0 = None;
                return None;
            }
            immediate.ExecuteCommandList(&commands?, true);
        }
        Some(frame)
    }
}
