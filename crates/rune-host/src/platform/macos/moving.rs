//! The layer macOS moves a group in ([`rune_present::away`], `RUNE_CA_MOTION=1`).
//!
//! The group's picture is an `IOSurface` shown by a `CALayer`, inside another that clips it as the
//! window did, above the window's `CAMetalLayer`. The layer plays the group's [`Path`] as a sampled
//! animation, so it goes on by itself. It appears in the same `CATransaction` as the window's own
//! picture without the group. That doesn't bring the two to the screen together: what changes about a
//! layer is there a refresh sooner than a drawable, whether the GPU is done with that or not (60 Hz,
//! macOS 27.2). So it goes only once a picture that has the group again has been shown.
//!
//! What to do and when is [`rune_present::away::Away`]'s business, not this module's.

#![allow(unsafe_code)]

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

use rune_motion::{Path, Vec2};
use rune_present::away::Played;
use rune_objc::core_graphics::CGColorSpace;
use rune_objc::foundation::{NSArray, NSNumber};
use rune_objc::io_surface::{IOSurfaceCreate, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth};
use rune_objc::quartz_core::{CAMetalLayer, kCAAnimationLinear, kCAFillModeBoth};
use rune_objc::{AnyObject, CGFloat, CGPoint, NO, NSString, Retained, YES, lookup_class, msg_send};

use super::dot_cycle::{DotCycleLayers, Transaction, cg_rect, new_layer};
use crate::window::shell_hooks::PresentFlag;

unsafe extern "C" {
    fn CGColorSpaceCopyPropertyList(space: *const CGColorSpace) -> *const c_void;
    fn IOSurfaceSetValue(surface: IOSurfaceRef, key: *const c_void, value: *const c_void);
    fn CFRelease(object: *const c_void);
}

/// Above the window's picture (`1.0`), below what is always the system's (spinners, `1.5`).
const Z: CGFloat = 1.25;
/// Points in time a path is sampled at, a second. The system goes straight between them.
const RATE: f64 = 240.0;
/// The longest path worth sampling, in seconds.
pub(crate) const LONGEST: f64 = 8.0;

/// A surface the GPU draws a group into and macOS shows.
struct Surface { raw: *mut AnyObject, texture: rune_gpu::Texture }

impl Drop for Surface {
    // SAFETY: made by `IOSurfaceCreate`, which gave it one count, ours.
    fn drop(&mut self) { unsafe { let (): () = msg_send![self.raw, release]; } }
}

/// A group's picture, and where it belongs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// The part drawn, in the window's pixels at offset zero.
    pub crop: [i32; 4],
    /// The part of the window it is seen in, in pixels.
    pub clip: [f32; 4],
    pub scale: f32,
}

impl Place {
    fn on_pixels(&self, v: Vec2) -> Vec2 { let s = self.scale; Vec2 { x: (v.x * s).round() / s, y: (v.y * s).round() / s } }
}

struct Shown {
    clip: Retained<AnyObject>,
    layer: Retained<AnyObject>,
    _surface: Surface,
    place: Place,
    /// The path as it is played: from and to whole pixels, as the window draws what rests.
    path: Played,
}

/// The layers of one window's moving group.
pub(crate) struct GroupLayers {
    base: DotCycleLayers,
    flag: Rc<Cell<PresentFlag>>,
    drawn: Option<(Surface, Place)>,
    shown: Option<Shown>,
}

/// macOS's clock for what is on the screen.
pub(crate) fn media_now() -> f64 { rune_objc::quartz_core::current_media_time() }

impl GroupLayers {
    pub(crate) fn new(flag: Rc<Cell<PresentFlag>>) -> Self { Self { base: DotCycleLayers::new(flag.clone()), flag, drawn: None, shown: None } }

    /// Whether the next drawable has to be presented in a transaction, so that it and the layers get
    /// to the screen together. Returns whether one acquired already has to be acquired again.
    pub(crate) fn together(&mut self, on: bool, window: &winit::window::Window, surface: &rune_gpu::Surface<'_>) -> bool {
        if self.base.root_layer.is_none() && on && let Some(view) = super::geometry::rune_content_view(window) {
            view.set_wants_layer(true);
            // SAFETY: a live layer-backed view on the main thread; `layer` is null or live.
            self.base.root_layer = unsafe { let root: *mut AnyObject = msg_send![&*view, layer]; Retained::retain_raw(root) };
        }
        if self.base.metal.is_none() {
            // SAFETY: the layer is live for the closure, and retained by it.
            self.base.metal = crate::gpu::with_layer(surface, |layer| unsafe { Retained::retain_raw(std::ptr::from_ref(layer).cast_mut()) }).flatten();
        }
        match self.set_flag(on) {
            Some(on) => { super::present_with_transaction(surface, on); on }
            None => false,
        }
    }

    fn set_flag(&self, on: bool) -> Option<bool> {
        let mut flag = self.flag.get();
        let out = flag.group(on);
        self.flag.set(flag);
        out
    }

    /// After the present: later ones needn't wait for a transaction.
    pub(crate) fn apart(&self) {
        if let Some(on) = self.set_flag(false) && let Some(metal) = self.base.metal.as_deref() {
            // SAFETY: a live retained `CAMetalLayer` on the main thread.
            unsafe { let (): () = msg_send![metal, setPresentsWithTransaction: rune_objc::objc_bool(on)]; }
        }
    }

    /// Draws scope `sid` of the prepared frame into a surface of its own, ahead of the frame.
    pub(crate) fn draw(&mut self, gpu: &crate::render::Gpu, renderer: &crate::render::Renderer, encoder: &mut rune_gpu::CommandEncoder, sid: u16, place: Place) -> bool {
        let size = ((place.crop[2] - place.crop[0]).max(0) as u32, (place.crop[3] - place.crop[1]).max(0) as u32);
        if self.base.root_layer.is_none() || size.0 == 0 || size.1 == 0 { return false; }
        // SAFETY: a live retained `CAMetalLayer`, read on the main thread.
        let space = self.base.metal.as_deref().and_then(|m| unsafe { &*std::ptr::from_ref(m).cast::<CAMetalLayer>() }.colorspace());
        let Some(surface) = make(gpu, size, renderer.core.format(), space.as_deref()) else { return false };
        let view = surface.texture.create_view(&rune_gpu::TextureViewDescriptor::default());
        if !renderer.core.draw_group(&gpu.device, encoder, &view, sid, place.crop) { return false; }
        self.drawn = Some((surface, place));
        true
    }

    /// Shows what was last drawn, on `path`. In the transaction that is open.
    pub(crate) fn show(&mut self, path: &Path) {
        let Some((surface, place)) = self.drawn.take() else { return };
        self.hide();
        let s = f64::from(place.scale);
        let Some(host) = self.base.ensure_host(s) else { return };
        let path = Played::new(path.between(place.on_pixels(path.at(path.start())), place.on_pixels(path.target())));
        // SAFETY: new layers of our own on the main thread, inside an open transaction. An `IOSurface`
        // is an object a layer takes as its contents.
        let shown = unsafe {
            let (Some(clip), Some(layer)) = (new_layer(s), new_layer(s)) else { return };
            let (): () = msg_send![&*host, setZPosition: Z];
            let r = place.clip.map(|v| f64::from(v) / s);
            // The clip's own space is the window's.
            let window = cg_rect([r[0], r[1], r[2] - r[0], r[3] - r[1]]);
            let (): () = msg_send![&*clip, setMasksToBounds: YES];
            let (): () = msg_send![&*clip, setFrame: window];
            let (): () = msg_send![&*clip, setBounds: window];
            let c = place.crop.map(|v| f64::from(v) / s);
            let (): () = msg_send![&*layer, setAnchorPoint: CGPoint { x: 0.0, y: 0.0 }];
            let (): () = msg_send![&*layer, setBounds: cg_rect([0.0, 0.0, c[2] - c[0], c[3] - c[1]])];
            let (): () = msg_send![&*layer, setContents: surface.raw];
            let (): () = msg_send![&*clip, addSublayer: layer.as_ptr()];
            let (): () = msg_send![&*host, addSublayer: clip.as_ptr()];
            Shown { clip, layer, _surface: surface, place, path }
        };
        play(&shown);
        self.shown = Some(shown);
    }

    /// What was drawn and isn't shown never will be.
    pub(crate) fn drop_drawn(&mut self) { self.drawn = None; }

    /// Goes on along `to` from `at` on.
    pub(crate) fn turn(&mut self, to: &Path, at: f64) {
        let Some(shown) = self.shown.as_mut() else { return };
        shown.path.turn(to.between(shown.path.at(at), shown.place.on_pixels(to.target())), at);
        let mut tx = Transaction::begin();
        play(shown);
        tx.commit();
    }

    /// Has the layer go by itself at `at`, however busy the app is then.
    pub(crate) fn until(&mut self, at: f64) {
        let Some(shown) = &self.shown else { return };
        let mut tx = Transaction::begin();
        // SAFETY: our own live layer and a new object on the main thread, inside an open transaction.
        unsafe {
            let Some(class) = lookup_class(c"CABasicAnimation") else { return };
            let Some(anim) = Retained::<AnyObject>::retain_raw(msg_send![class, animationWithKeyPath: NSString::from_str("opacity").as_objc_ptr()]) else { return };
            let gone = NSNumber::new_f64(0.0);
            let (): () = msg_send![&*anim, setFromValue: gone.as_ptr()];
            let (): () = msg_send![&*anim, setToValue: gone.as_ptr()];
            let (): () = msg_send![&*anim, setBeginTime: at];
            // As good as for ever: it is taken away as soon as the app gets to it.
            let (): () = msg_send![&*anim, setDuration: 86_400.0_f64];
            let (): () = msg_send![&*shown.clip, addAnimation: anim.as_ptr(), forKey: NSString::from_str("until").as_objc_ptr()];
        }
        tx.commit();
    }

    /// Takes the layer away. In the transaction that is open, or at once.
    pub(crate) fn hide(&mut self) {
        // SAFETY: our own live layer, on the main thread.
        if let Some(shown) = self.shown.take() { unsafe { let (): () = msg_send![&*shown.clip, removeFromSuperlayer]; } }
    }

    /// The window or what drew it is gone.
    pub(crate) fn drop_all(&mut self) {
        self.drawn = None;
        let mut tx = Transaction::begin();
        self.hide();
        tx.commit();
        self.base.detach_all();
        self.apart();
    }

    pub(crate) fn transaction(&self) -> Transaction { Transaction::begin() }
}

fn make(gpu: &crate::render::Gpu, size: (u32, u32), format: rune_gpu::TextureFormat, space: Option<&CGColorSpace>) -> Option<Surface> {
    use rune_objc::metal::MTLPixelFormat;
    let metal = match format {
        rune_gpu::TextureFormat::Bgra8Unorm => MTLPixelFormat::BGRA8Unorm,
        rune_gpu::TextureFormat::Bgra8UnormSrgb => MTLPixelFormat::BGRA8Unorm_sRGB,
        _ => return None,
    };
    let values = [size.0, size.1, 4, u32::from_be_bytes(*b"BGRA")].map(NSNumber::new_u32);
    // SAFETY: constant keys and live numbers; the dictionary bridges to `CFDictionary`.
    let raw: IOSurfaceRef = unsafe {
        let keys = [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat].map(|k| k.cast::<AnyObject>());
        let vals = values.each_ref().map(|v| v.as_ptr().cast_const().cast::<AnyObject>());
        IOSurfaceCreate(rune_objc::foundation::NSDictionary::from_pairs(&keys, &vals).as_ptr().cast_const().cast())
    };
    if raw.is_null() { return None; }
    if let Some(space) = space {
        // The window's colours are in this space, so the group's are too.
        // SAFETY: a live surface and colour space; the property list comes with one count, given back here.
        unsafe {
            let list = CGColorSpaceCopyPropertyList(std::ptr::from_ref(space));
            if !list.is_null() {
                let key = NSString::from_str("IOSurfaceColorSpace");
                IOSurfaceSetValue(raw, key.as_objc_ptr().cast(), list);
                CFRelease(list);
            }
        }
    }
    let desc = rune_gpu::TextureDescriptor {
        label: Some("moving group"), size: rune_gpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
        dimension: rune_gpu::TextureDimension::D2, format, usage: rune_gpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[],
    };
    // SAFETY: a live surface just made for this descriptor; the texture retains it.
    let texture = unsafe { gpu.device.texture_from_iosurface(raw.cast_mut().cast::<c_void>(), 0, metal, &desc, std::sync::Arc::new(())) };
    let surface = Surface { raw: raw.cast_mut().cast(), texture: texture.ok()? };
    Some(surface)
}

/// Has the layer go along its path, and until the last turns along those before. So it makes no
/// difference which refresh the change reaches the screen in.
fn play(shown: &Shown) {
    let path = shown.path.path();
    // From a little ago: the first refresh to see this may be earlier than the clock says now.
    let begin = media_now().min(path.start()) - 2.0 / RATE;
    let steps = ((path.end() - begin) * RATE).ceil().clamp(1.0, (LONGEST + 1.0) * RATE) as usize;
    let c = shown.place.crop.map(|v| f64::from(v) / f64::from(shown.place.scale));
    let at = |k: usize| {
        let t = begin + k as f64 / RATE;
        let v = if k == steps { path.target() } else { shown.path.at(t) };
        [c[0] + f64::from(v.x), c[1] + f64::from(v.y)]
    };
    let places: Vec<[f64; 2]> = (0..=steps).map(at).collect();
    let last = places[steps];
    // SAFETY: our own live layer and new objects on the main thread, inside an open transaction.
    unsafe {
        let (): () = msg_send![&*shown.layer, setPosition: CGPoint { x: last[0], y: last[1] }];
        for (axis, key) in [(0, "position.x"), (1, "position.y")] {
            let key = NSString::from_str(key);
            if places.iter().all(|p| p[axis] == last[axis]) { let (): () = msg_send![&*shown.layer, removeAnimationForKey: key.as_objc_ptr()]; continue; }
            let values: Vec<Retained<NSNumber>> = places.iter().map(|p| NSNumber::new_f64(p[axis])).collect();
            let values: Vec<*const AnyObject> = values.iter().map(|n| n.as_ptr().cast_const().cast()).collect::<Vec<_>>();
            let Some(class) = lookup_class(c"CAKeyframeAnimation") else { return };
            let Some(anim) = Retained::retain_raw(msg_send![class, animationWithKeyPath: key.as_objc_ptr()]) else { return };
            let anim: Retained<AnyObject> = anim;
            let (): () = msg_send![&*anim, setValues: NSArray::from_ptrs(&values).as_ptr()];
            let (): () = msg_send![&*anim, setDuration: steps as f64 / RATE];
            let (): () = msg_send![&*anim, setBeginTime: begin];
            let (): () = msg_send![&*anim, setRemovedOnCompletion: NO];
            if !kCAAnimationLinear.is_null() { let (): () = msg_send![&*anim, setCalculationMode: kCAAnimationLinear]; }
            if !kCAFillModeBoth.is_null() { let (): () = msg_send![&*anim, setFillMode: kCAFillModeBoth]; }
            let range = crate::platform::promotion::FrameRateRange { minimum: 60.0, maximum: 240.0, preferred: 120.0 };
            let (): () = msg_send![&*anim, setPreferredFrameRateRange: range];
            let (): () = msg_send![&*shown.layer, addAnimation: anim.as_ptr(), forKey: key.as_objc_ptr()];
        }
    }
}
