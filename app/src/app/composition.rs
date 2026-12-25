//! Windows composes just the background transition. Slint continues to own
//! layout, input, and every control, including overlays and modal dialogs.
#[path = "composition/bridge.rs"]
mod bridge;

use crate::ui::{BackdropArea, BackdropStage, MainWindow, Section};
use slint::{ComponentHandle, GraphicsAPI, Image, PhysicalSize, RenderingState};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{E_FAIL, HWND, POINT},
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Direct3D11::*,
        DirectComposition::*,
        Dxgi::{Common::*, IDXGIDevice, IDXGISurface},
    },
};
use windows::core::{Error, Interface, Result};

fn fail() -> Error {
    Error::from_hresult(E_FAIL)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Region {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bottom: i32,
    about: bool,
    offset: (i32, i32),
}

impl Region {
    fn new(a: &BackdropArea, size: PhysicalSize) -> Option<Self> {
        let (x, y, w, h) = (a.left, a.top, a.width, a.height);
        let width = i32::try_from(size.width).ok()?;
        let height = i32::try_from(size.height).ok()?;
        if x < 0
            || y < 0
            || w <= 0
            || h <= 0
            || w > width - x
            || h > height - y
            || i64::from(w) * i64::from(h) > 16_777_216
        {
            return None;
        }
        Some(Self {
            x,
            y,
            w,
            h,
            bottom: height - y - h,
            about: a.about,
            offset: (a.offset_x, a.offset_y),
        })
    }

    fn scale(self, w: f32, h: f32) -> (f32, f32, f32) {
        let scale = (self.w as f32 / w).max(self.h as f32 / h);
        if self.about {
            (scale, self.offset.0 as f32, self.offset.1 as f32)
        } else {
            (scale, (self.w as f32 - w * scale) * 0.5, 0.)
        }
    }
}

#[derive(Clone)]
struct Motion {
    from: f32,
    to: bool,
    start: Instant,
    seconds: f64,
}
impl Motion {
    fn dark() -> Self {
        Self {
            from: 0.,
            to: false,
            start: Instant::now(),
            seconds: 0.,
        }
    }
    fn at(&self, now: Instant) -> f32 {
        let end = f32::from(self.to);
        if self.seconds <= 0. {
            return end;
        }
        let t =
            (now.saturating_duration_since(self.start).as_secs_f64() / self.seconds).min(1.) as f32;
        self.from + (end - self.from) * t * t * (3. - 2. * t)
    }
    fn redirect(&mut self, lit: bool, duration: Duration, now: Instant) {
        self.from = self.at(now);
        self.start = now;
        self.to = lit;
        self.seconds = duration.as_secs_f64();
    }
}

struct Device {
    hwnd: HWND,
    target: IDCompositionTarget,
    composition: IDCompositionDevice,
    context: ID3D11DeviceContext,
    d3d: ID3D11Device,
}
impl Device {
    fn new(hwnd: HWND) -> Result<Self> {
        let mut d3d = None;
        let mut context = None;
        // SAFETY: An independent hardware device on the UI thread, valid
        // output slots, and the HWND belonging to the current WGL surface.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut context),
            )?;
            let d3d = d3d.ok_or_else(fail)?;
            let context = context.ok_or_else(fail)?;
            let dx: IDXGIDevice = d3d.cast()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dx)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            Ok(Self {
                hwnd,
                target,
                composition,
                context,
                d3d,
            })
        }
    }
    fn surface(&self, w: u32, h: u32, foreground: bool) -> Result<IDCompositionSurface> {
        // SAFETY: DComp creates a surface for the current hardware device.
        unsafe {
            self.composition.CreateSurface(
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                if foreground {
                    DXGI_ALPHA_MODE_PREMULTIPLIED
                } else {
                    DXGI_ALPHA_MODE_IGNORE
                },
            )
        }
    }
    fn fill(&self, surface: &IDCompositionSurface, source: Source<'_>) -> Result<()> {
        let mut offset = POINT::default();
        // SAFETY: Full-surface updates. The atlas offset is supplied by DComp.
        // EndDraw is balanced even if the texture interface is unavailable.
        unsafe {
            let resource: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
            let result = resource.cast::<ID3D11Texture2D>().and_then(|dest| {
                let x = u32::try_from(offset.x).map_err(|_| fail())?;
                let y = u32::try_from(offset.y).map_err(|_| fail())?;
                match source {
                    Source::Pixels(w, h, bytes) => {
                        let bounds = D3D11_BOX {
                            left: x,
                            top: y,
                            right: x + w,
                            bottom: y + h,
                            front: 0,
                            back: 1,
                        };
                        self.context.UpdateSubresource(
                            &dest,
                            0,
                            Some(&bounds),
                            bytes.as_ptr().cast(),
                            w * 4,
                            0,
                        );
                    }
                    Source::Texture(image) => self
                        .context
                        .CopySubresourceRegion(&dest, 0, x, y, 0, image, 0, None),
                }
                Ok(())
            });
            drop(resource);
            surface.EndDraw()?;
            result
        }
    }
    fn upload(&self, image: &Image) -> Result<IDCompositionSurface> {
        let source = image.to_rgb8().ok_or_else(fail)?;
        let (w, h) = (source.width(), source.height());
        let surface = self.surface(w, h, false)?;
        let pixels: Vec<[u8; 4]> = source
            .as_slice()
            .iter()
            .map(|px| [px.b, px.g, px.r, 255])
            .collect();
        self.fill(&surface, Source::Pixels(w, h, pixels.as_flattened()))?;
        Ok(surface)
    }
    fn layer(
        &self,
        surface: &IDCompositionSurface,
        image: &Image,
        region: Region,
    ) -> Result<IDCompositionVisual> {
        let size = image.size();
        let (w, h) = (size.width, size.height);
        let (ratio, left, top) = region.scale(w as f32, h as f32);
        // SAFETY: All visuals, transforms and content share one device.
        unsafe {
            let visual = self.composition.CreateVisual()?;
            visual.SetContent(surface)?;
            let scale = self.composition.CreateScaleTransform()?;
            scale.SetScaleX2(ratio)?;
            scale.SetScaleY2(ratio)?;
            visual.SetTransform(&scale)?;
            visual.SetOffsetX2(left)?;
            visual.SetOffsetY2(top)?;
            visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            Ok(visual)
        }
    }
}

enum Source<'a> {
    Pixels(u32, u32, &'a [u8]),
    Texture(&'a ID3D11Texture2D),
}

struct Scene {
    region: Region,
    images: [Image; 2],
    layers: [IDCompositionSurface; 2],
    effect: IDCompositionEffectGroup,
    front: IDCompositionSurface,
    bridge: bridge::Bridge,
    motion: Motion,
}
impl Scene {
    fn new(
        dev: &Device,
        resolve: bridge::Resolver<'_>,
        region: Region,
        images: [Image; 2],
        previous: Option<&Self>,
    ) -> Result<Self> {
        let bridge = bridge::Bridge::new(resolve, &dev.d3d, region)?;
        // A resize changes the transforms and foreground dimensions only.
        // Reuse both uploaded textures and the animation running in DWM.
        let previous = previous.filter(|s| s.region.about == region.about);
        let layers = if let Some(old) = previous.filter(|s| s.images == images) {
            old.layers.clone()
        } else {
            [dev.upload(&images[0])?, dev.upload(&images[1])?]
        };
        let base = dev.layer(&layers[0], &images[0], region)?;
        let overlay = dev.layer(&layers[1], &images[1], region)?;
        let front = dev.surface(region.w as u32, region.h as u32, true)?;
        // SAFETY: Visuals are attached only after all three layers exist.
        // Commit is deferred until the first live UI frame has been copied.
        unsafe {
            let root = dev.composition.CreateVisual()?;
            root.SetOffsetX2(region.x as f32)?;
            root.SetOffsetY2(region.y as f32)?;
            let clip = dev.composition.CreateRectangleClip()?;
            clip.SetLeft2(0.)?;
            clip.SetTop2(0.)?;
            clip.SetRight2(region.w as f32)?;
            clip.SetBottom2(region.h as f32)?;
            root.SetClip(&clip)?;
            let (effect, motion) = if let Some(old) = previous {
                (old.effect.clone(), old.motion.clone())
            } else {
                let effect = dev.composition.CreateEffectGroup()?;
                effect.SetOpacity2(0.)?;
                (effect, Motion::dark())
            };
            overlay.SetEffect(&effect)?;
            let controls = dev.composition.CreateVisual()?;
            controls.SetContent(&front)?;
            root.AddVisual(&base, false, None)?;
            root.AddVisual(&overlay, true, &base)?;
            root.AddVisual(&controls, true, &overlay)?;
            dev.target.SetRoot(&root)?;
            Ok(Self {
                region,
                images,
                effect,
                front,
                bridge,
                motion,
                layers,
            })
        }
    }
    fn animate(&mut self, dev: &Device, lit: bool, duration: Duration) -> Result<()> {
        if lit == self.motion.to {
            return Ok(());
        }
        self.motion.redirect(lit, duration, Instant::now());
        let secs = self.motion.seconds;
        let delta = f32::from(lit) - self.motion.from;
        // SAFETY: A cubic segment with zero endpoint slopes, followed by a
        // constant. The composition engine samples it without a UI timer.
        unsafe {
            if delta.abs() < 0.001 || secs <= 0. {
                return self.effect.SetOpacity2(f32::from(lit));
            }
            let anim = dev.composition.CreateAnimation()?;
            anim.AddCubic(
                0.,
                self.motion.from,
                0.,
                (3. * f64::from(delta) / (secs * secs)) as f32,
                (-2. * f64::from(delta) / (secs * secs * secs)) as f32,
            )?;
            anim.End(secs, f32::from(lit))?;
            self.effect.SetOpacity(&anim)
        }
    }
}

#[derive(Default)]
struct Presenter {
    scene: Option<Scene>,
    device: Option<Device>,
    failed: bool,
}
impl Presenter {
    fn hide(&mut self) {
        if self.scene.take().is_some()
            && let Some(dev) = &self.device
        {
            // SAFETY: Clear only the target created by this presenter.
            unsafe {
                let _ = dev.target.SetRoot(None);
                let _ = dev.composition.Commit();
            }
        }
    }
    fn before(&mut self, ui: &MainWindow, resolve: bridge::Resolver<'_>) -> Result<()> {
        let stage = ui.global::<BackdropStage>();
        let a = stage.get_area();
        let pair = match ui.get_section() {
            Section::Game if !a.about && ui.get_home_light() => {
                Some([ui.get_dark_backdrop(), ui.get_backdrop()])
            }
            Section::About if a.about && ui.get_living_color() => {
                Some([ui.get_about_sky(), ui.get_about_color()])
            }
            _ => None,
        };
        let Some((r, images)) = Region::new(&a, ui.window().size())
            .zip(pair)
            .filter(|(_, pair)| ui.get_animations() && pair.iter().all(|i| i.size().width > 0))
        else {
            self.hide();
            if !ui.get_animations() || !ui.get_home_light() && !ui.get_living_color() {
                self.device = None;
            }
            if stage.get_native() {
                stage.set_native(false);
            }
            return Ok(());
        };
        let hwnd = bridge::window().ok_or_else(fail)?;
        if self.device.as_ref().is_none_or(|dev| dev.hwnd != hwnd) {
            self.hide();
            self.device = Some(Device::new(hwnd)?);
        }
        let dev = self.device.as_ref().ok_or_else(fail)?;
        // SAFETY: Device validity must be checked on paint after display changes.
        if !unsafe { dev.composition.CheckDeviceState()? }.as_bool() {
            return Err(fail());
        }
        if self
            .scene
            .as_ref()
            .is_none_or(|s| s.region != r || s.images != images)
        {
            self.scene = Some(Scene::new(dev, resolve, r, images, self.scene.as_ref())?);
            mkx_log::log!("composition ready {}x{}", r.w, r.h);
        }
        let scene = self.scene.as_mut().ok_or_else(fail)?;
        let ms = if a.lit {
            stage.get_light_in()
        } else {
            stage.get_light_out()
        };
        scene.animate(dev, a.lit, Duration::from_millis(ms.max(0) as u64))?;
        scene.bridge.clear(r)?;
        if !stage.get_native() {
            stage.set_native(true);
        }
        Ok(())
    }
    fn after(&self) -> Result<()> {
        if let (Some(scene), Some(dev)) = (&self.scene, &self.device) {
            let texture = scene.bridge.copy(scene.region)?;
            dev.fill(&scene.front, Source::Texture(texture))?;
            // SAFETY: The texture is unlocked and EndDraw completed.
            unsafe {
                dev.composition.Commit()?;
            }
        }
        Ok(())
    }
}

pub(super) fn install(ui: &MainWindow, gpu: bool) {
    if !gpu {
        return;
    }
    let weak = ui.as_weak();
    ui.global::<BackdropStage>().on_invalidate(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().request_redraw();
        }
    });
    let weak = ui.as_weak();
    let mut surface = Presenter::default();
    let mut clock = None;
    let result = ui.window().set_rendering_notifier(move |state, api| {
        let GraphicsAPI::NativeOpenGL { get_proc_address } = api else {
            return;
        };
        match state {
            RenderingState::RenderingSetup => {
                clock = bridge::FrameClock::new(*get_proc_address).ok();
                mkx_log::log!("window compositor pacing={}", clock.is_some());
                return;
            }
            RenderingState::BeforeRendering
                if clock.as_ref().is_some_and(|c| c.wait().is_err()) =>
            {
                clock = None;
            }
            RenderingState::RenderingTeardown => clock = None,
            _ => {}
        }
        let Some(ui) = weak.upgrade() else { return };
        if matches!(state, RenderingState::RenderingTeardown) {
            surface.hide();
            surface.device = None;
            ui.global::<BackdropStage>().set_native(false);
            return;
        }
        if surface.failed {
            return;
        }
        let status = match state {
            RenderingState::BeforeRendering => surface.before(&ui, *get_proc_address),
            RenderingState::AfterRendering => surface.after(),
            _ => return,
        };
        if let Err(e) = status {
            mkx_log::log!("composition unavailable {state:?} code={:?}", e.code());
            surface.failed = true;
            surface.hide();
            surface.device = None;
            ui.global::<BackdropStage>().set_native(false);
            ui.window().request_redraw();
        }
    });
    ui.set_hardware_window(result.is_ok());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_compose_inside_the_current_framebuffer() {
        let size = PhysicalSize::new(1920, 1080);
        let mut area = BackdropArea {
            left: 16,
            top: 32,
            width: 1800,
            height: 1000,
            ..Default::default()
        };
        let r = Region::new(&area, size).unwrap();
        assert_eq!(r.bottom, 48);
        assert_eq!(r.scale(2000., 1000.), (1., -100., 0.));
        area.about = true;
        area.offset_x = -150;
        assert_eq!(
            Region::new(&area, size).unwrap().scale(2000., 1000.),
            (1., -150., 0.)
        );
        for (x, y, w, h) in [
            (-1, 0, 20, 20),
            (1, 1, 1920, 1080),
            (0, 0, 0, 10),
            (0, i32::MAX, 1, 10),
            (0, 0, i32::MAX, i32::MAX),
        ] {
            let invalid = BackdropArea {
                left: x,
                top: y,
                width: w,
                height: h,
                ..Default::default()
            };
            assert!(Region::new(&invalid, size).is_none());
        }
        let huge = BackdropArea {
            width: 8192,
            height: 8192,
            ..Default::default()
        };
        assert!(Region::new(&huge, PhysicalSize::new(8192, 8192)).is_none());
    }
    #[test]
    fn reversing_motion_keeps_the_current_brightness() {
        let mut motion = Motion::dark();
        let start = Instant::now();
        let half = Duration::from_millis(500);
        motion.redirect(true, half * 2, start);
        assert_eq!(motion.at(start), 0.);
        assert_eq!(motion.at(start + half * 3), 1.);
        let mid = start + half;
        assert_eq!(motion.at(mid), 0.5);
        motion.redirect(false, half, mid);
        assert_eq!(motion.at(mid), 0.5);
        assert_eq!(motion.at(mid + half / 2), 0.25);
        assert_eq!(motion.at(mid + half), 0.);
        motion.redirect(true, Duration::ZERO, mid + half);
        assert_eq!(motion.at(mid + half), 1.);
    }
}
