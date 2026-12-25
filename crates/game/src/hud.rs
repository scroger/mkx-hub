//! GPU composition of a short replay notification. Never retain a back buffer.
use crate::badge::{Badge, HEIGHT, WIDTH};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{Common::*, IDXGISwapChain};
use windows::core::Interface;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub screen: (u32, u32),
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// Numeric adapter and driver metadata, excluding device strings and serials.
#[derive(Clone, Copy, Debug)]
pub struct Graphics {
    pub vendor: u16,
    pub device: u16,
    pub driver: Option<u64>,
    pub windowed: bool,
}

/// # Safety
/// Caller owns a live swap chain on its presentation thread.
pub unsafe fn graphics(raw: *mut core::ffi::c_void) -> Option<Graphics> {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    // SAFETY: all COM references are borrowed or released inside this call.
    unsafe {
        let chain = IDXGISwapChain::from_raw_borrowed(&raw)?;
        let adapter = chain.GetDevice::<IDXGIDevice>().ok()?.GetAdapter().ok()?;
        let desc = adapter.GetDesc().ok()?;
        let driver = adapter
            .CheckInterfaceSupport(&IDXGIDevice::IID)
            .ok()
            .filter(|v| *v != 0)
            .map(|v| v as u64);
        Some(Graphics {
            vendor: desc.VendorId.try_into().ok()?,
            device: desc.DeviceId.try_into().ok()?,
            driver,
            windowed: chain.GetDesc().ok()?.Windowed.as_bool(),
        })
    }
}

/// Check the actual swap chain before allowing a desktop window to take focus.
///
/// # Safety
/// Caller owns a live swap chain for this call only.
#[cfg(feature = "in-game-overlay")]
pub unsafe fn windowed(raw: *mut core::ffi::c_void) -> Option<bool> {
    // SAFETY: this is the current viewport chain, borrowed only inside Present.
    unsafe {
        let chain = IDXGISwapChain::from_raw_borrowed(&raw)?;
        let mut fullscreen = windows::core::BOOL::default();
        chain.GetFullscreenState(Some(&mut fullscreen), None).ok()?;
        Some(!fullscreen.as_bool())
    }
}

impl Frame {
    fn for_buffer(d: &D3D11_TEXTURE2D_DESC) -> Option<Self> {
        if d.SampleDesc.Count != 1
            || d.Usage != D3D11_USAGE_DEFAULT
            || d.Width < 640
            || d.Height < 360
        {
            return None;
        }
        let divisor = if d.Height >= 1800 { 1 } else { 2 };
        let height = (HEIGHT as u32 / divisor).min(d.Height / 20);
        let width = (height * WIDTH as u32 / HEIGHT as u32) & !1;
        Some(Self {
            screen: (d.Width, d.Height),
            width,
            height,
            // The top of the timer is about 7% down the screen.
            left: (d.Width - width) / 2,
            top: (d.Height / 15).saturating_sub(height) / 2,
        })
    }
}

use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile};
use windows::core::{PCSTR, s};

#[cfg(feature = "in-game-overlay")]
pub mod panel;

const SHADER: &str = r#"
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD; };
Vertex vs(uint id : SV_VertexID) {
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = float4(v.uv * float2(2,-2) + float2(-1,1), 0, 1);
    return v;
}
Texture2D tile : register(t0);
float4 ps(Vertex v) : SV_Target {
    uint w, h;
    tile.GetDimensions(w,h);
    return tile.Load(int3(v.uv * float2(w,h), 0));
}
"#;

#[derive(Debug)]
pub struct Shaders {
    vertex: Vec<u8>,
    pixel: Vec<u8>,
}

fn bytecode(source: &str, entry: PCSTR, target: PCSTR) -> Option<Vec<u8>> {
    let mut blob = None;
    // SAFETY: shader text and NUL-terminated static names live through
    // compilation. Copy the bytecode before releasing the blob.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut blob,
            None,
        )
        .ok()?;
        let blob = blob?;
        Some(
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec(),
        )
    }
}

impl Shaders {
    /// Compile once on the worker thread, outside the presentation callback.
    pub fn compile() -> Option<Self> {
        Some(Self {
            vertex: bytecode(SHADER, s!("vs"), s!("vs_4_0"))?,
            pixel: bytecode(SHADER, s!("ps"), s!("ps_4_0"))?,
        })
    }
}

#[derive(Debug)]
struct Pipeline {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    blend: ID3D11BlendState,
    tile: Option<(u64, u32, ID3D11ShaderResourceView)>,
}

impl Pipeline {
    fn new(device: ID3D11Device, shaders: &Shaders) -> Option<Self> {
        let mut desc = D3D11_BLEND_DESC::default();
        desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_BLEND_FACTOR,
            DestBlend: D3D11_BLEND_INV_BLEND_FACTOR,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: 7,
        };
        let (mut context, mut vs, mut ps, mut blend) = (None, None, None, None);
        // SAFETY: all descriptors, compiled bytecode and outputs are valid for these calls.
        unsafe {
            device.CreateDeferredContext(0, Some(&mut context)).ok()?;
            device
                .CreateVertexShader(&shaders.vertex, None, Some(&mut vs))
                .ok()?;
            device
                .CreatePixelShader(&shaders.pixel, None, Some(&mut ps))
                .ok()?;
            device.CreateBlendState(&desc, Some(&mut blend)).ok()?;
        }
        Some(Self {
            device,
            context: context?,
            vs: vs?,
            ps: ps?,
            blend: blend?,
            tile: None,
        })
    }

    fn upload(&mut self, key: u64, badge: &Badge, width: u32) -> Option<()> {
        if matches!(self.tile,Some((s,w,_)) if s==key && w==width) {
            return Some(());
        }
        let (pixels, divisor) = if width == WIDTH as u32 {
            (badge.rgba(), 1)
        } else {
            (badge.half_rgba(), 2)
        };
        let spec = D3D11_TEXTURE2D_DESC {
            Width: WIDTH as u32 / divisor,
            Height: HEIGHT as u32 / divisor,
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
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: spec.Width * 4,
            SysMemSlicePitch: 0,
        };
        let (mut texture, mut view) = (None, None);
        // SAFETY: Badge owns exactly width * height RGBA pixels for this size.
        unsafe {
            self.device
                .CreateTexture2D(&spec, Some(&data), Some(&mut texture))
                .ok()?;
            self.device
                .CreateShaderResourceView(&texture?, None, Some(&mut view))
                .ok()?;
        }
        self.tile = Some((key, width, view?));
        Some(())
    }
}

#[derive(Default, Debug)]
pub struct Renderer(Option<Pipeline>);

impl Renderer {
    /// # Safety
    /// The caller must own the immediate context and a live IDXGISwapChain
    /// on the rendering thread until this call returns.
    pub unsafe fn paint(
        &mut self,
        raw: *mut core::ffi::c_void,
        shaders: &Shaders,
        badge: &Badge,
        key: u64,
        opacity: f32,
    ) -> Option<Frame> {
        if !(0.0..=1.0).contains(&opacity) || opacity == 0. {
            return None;
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: borrow the supplied chain for this frame only.
        let (back, device) = unsafe {
            let chain = IDXGISwapChain::from_raw_borrowed(&raw)?;
            let back: ID3D11Texture2D = chain.GetBuffer(0).ok()?;
            back.GetDesc(&mut desc);
            let device = back.GetDevice().ok()?;
            (back, device)
        };
        let frame = Frame::for_buffer(&desc)?;
        if !matches!(
            desc.Format,
            DXGI_FORMAT_R8G8B8A8_UNORM
                | DXGI_FORMAT_B8G8R8A8_UNORM
                | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
                | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        ) {
            return None;
        }
        if self.0.as_ref().is_none_or(|p| p.device != device) {
            self.0 = Pipeline::new(device, shaders);
        }
        let pipeline = self.0.as_mut()?;
        pipeline.upload(key, badge, frame.width)?;
        let ctx = &pipeline.context;
        let view = &pipeline.tile.as_ref()?.2;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: frame.left as f32,
            TopLeftY: frame.top as f32,
            Width: frame.width as f32,
            Height: frame.height as f32,
            MinDepth: 0.,
            MaxDepth: 1.,
        };
        let (mut target, mut commands) = (None, None);
        // SAFETY: record on a dedicated context with no game bindings.
        // Finish(false) clears references; Execute(true) restores the game's state.
        unsafe {
            let immediate = pipeline.device.GetImmediateContext().ok()?;
            pipeline
                .device
                .CreateRenderTargetView(&back, None, Some(&mut target))
                .ok()?;
            ctx.OMSetRenderTargets(Some(&[target]), None);
            ctx.OMSetBlendState(&pipeline.blend, Some(&[opacity; 4]), u32::MAX);
            ctx.RSSetViewports(Some(&[viewport]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&pipeline.vs, None);
            ctx.PSSetShader(&pipeline.ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(view.clone())]));
            ctx.Draw(3, 0);
            if ctx.FinishCommandList(false, Some(&mut commands)).is_err() {
                self.0 = None;
                return None;
            }
            immediate.ExecuteCommandList(&commands?, true);
        }
        Some(frame)
    }
}
