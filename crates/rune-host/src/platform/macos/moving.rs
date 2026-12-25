//! The layers macOS moves groups in ([`rune_present::away`], `RUNE_CA_MOTION=1`).
//!
//! A group's picture is an `IOSurface` shown by a `CALayer`, inside another that clips it as the
//! window did, above the window's `CAMetalLayer`. The layer plays the group's [`Path`] as a sampled
//! animation, so it goes on by itself, and the one around it plays the fade of an element that only
//! fades the group. It comes and goes in the same `CATransaction` as the window's
//! own picture without or with the group. That doesn't bring the two to the screen together: what
//! changes about a layer is there a refresh sooner than a drawable, whether the GPU is done with that
//! or not (60 Hz, macOS 27.2). What changes about two layers is there together. So the window's picture
//! comes as a layer too, a *patch* over the window, until the drawable itself has been shown.
//!
//! What to do and when is [`rune_present::away::Away`]'s business, not this module's.

#![allow(unsafe_code)]
#![cfg_attr(not(feature = "metal-backend"), allow(dead_code, unused_imports))]

use std::ffi::c_void;

use rune_motion::{NodeId, Path, Pose, Vec2};
use rune_present::away::{Leg, Played};
use rune_objc::core_graphics::CGColorSpace;
use rune_objc::foundation::{NSArray, NSNumber};
use rune_objc::io_surface::{IOSurfaceCreate, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth};
use rune_objc::quartz_core::{CAMetalLayer, kCAAnimationLinear, kCAFillModeBoth};
use rune_objc::{AnyObject, CGFloat, CGPoint, NO, NSString, Retained, YES, lookup_class, msg_send};

use super::dot_cycle::{DotCycleLayers, Transaction, cg_rect, new_layer};

unsafe extern "C" {
    fn CGColorSpaceCopyPropertyList(space: *const CGColorSpace) -> *const c_void;
    fn IOSurfaceSetValue(surface: IOSurfaceRef, key: *const c_void, value: *const c_void);
    fn CFRelease(object: *const c_void);
}

/// Above the window's picture (`1.0`), below what is always the system's (spinners, `1.5`).
const Z: CGFloat = 1.25;
/// Among our own layers, where the groups' are at 0: a patch it leaves the window under, and one it comes
/// home with.
const Z_UNDER: CGFloat = -1.0;
const Z_OVER: CGFloat = 1.0;
/// Points in time a path is sampled at, a second. The system goes straight between them.
const RATE: f64 = 240.0;
/// The longest path worth sampling, in seconds.
pub(crate) const LONGEST: f64 = 8.0;

/// A surface the GPU draws a group into and macOS shows.
struct Surface { texture: rune_gpu::Texture, raw: Raw }

/// The one count `IOSurfaceCreate` gave us.
struct Raw(*mut AnyObject);

impl Drop for Raw {
    // SAFETY: made by `IOSurfaceCreate`, and given back only here.
    fn drop(&mut self) { unsafe { let (): () = msg_send![self.0, release]; } }
}

/// A group's picture, and where it belongs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// The part its picture covers, in the window's pixels at offset zero.
    pub shown: [i32; 4],
    /// The part of the window it is seen in, in pixels.
    pub clip: [f32; 4],
    pub scale: f32,
    /// What it is scaled about, in the window's pixels at offset zero.
    pub anchor: [f32; 2],
}

impl Place {
    /// As the window rounds what rests: half a pixel goes up.
    fn on_pixels(&self, v: Vec2) -> Vec2 { let s = self.scale; Vec2 { x: (v.x * s + 0.5).floor() / s, y: (v.y * s + 0.5).floor() / s } }
}

/// A group's picture in its layers, which aren't on the screen until they are added to `host`.
struct Drawn {
    id: NodeId,
    /// What fades it from around it.
    veil: Option<NodeId>,
    host: Retained<AnyObject>,
    clip: Retained<AnyObject>,
    layer: Retained<AnyObject>,
    _surface: Surface,
    place: Place,
}

struct Shown {
    group: Drawn,
    /// The path as it is played: from and to whole pixels, as the window draws what rests.
    path: Played,
    /// How its veil fades.
    fade: Option<Played>,
}

/// The window's picture in a layer over the window, once it is added to `host`.
struct Patch { host: Retained<AnyObject>, layer: Retained<AnyObject>, surface: Surface }

impl Patch {
    fn go(self) {
        // SAFETY: our own live layer, on the main thread.
        unsafe { let (): () = msg_send![&*self.layer, removeFromSuperlayer]; }
    }
}

/// The layers of one window's moving groups.
pub(crate) struct GroupLayers {
    base: DotCycleLayers,
    /// For the frame under way.
    drawn: Vec<Drawn>,
    next_patch: Option<Patch>,
    /// In the order they were painted.
    shown: Vec<Shown>,
    /// Each with the time it is seen from, oldest first. One whose time has come covers those before it.
    patches: Vec<(f64, Patch)>,
}

/// macOS's clock for what is on the screen.
pub(crate) fn media_now() -> f64 { rune_objc::quartz_core::current_media_time() }

impl Default for GroupLayers {
    fn default() -> Self { Self { base: DotCycleLayers::new(Default::default()), drawn: Vec::new(), next_patch: None, shown: Vec::new(), patches: Vec::new() } }
}

impl GroupLayers {
    /// Finds the window's own layers, which ours lie over and whose colours they have.
    pub(crate) fn find(&mut self, window: &winit::window::Window, surface: &rune_gpu::Surface<'_>) {
        if self.base.root_layer.is_none() && let Some(view) = super::geometry::rune_content_view(window) {
            view.set_wants_layer(true);
            // SAFETY: a live layer-backed view on the main thread; `layer` is null or live.
            self.base.root_layer = unsafe { let root: *mut AnyObject = msg_send![&*view, layer]; Retained::retain_raw(root) };
        }
        if self.base.metal.is_none() {
            // SAFETY: the layer is live for the closure, and retained by it.
            self.base.metal = crate::gpu::with_layer(surface, |layer| unsafe { Retained::retain_raw(std::ptr::from_ref(layer).cast_mut()) }).flatten();
        }
    }

    /// Draws `crop` of scope `sid` of the prepared frame, that of `id` under a veil, into a surface of its
    /// own, ahead of the frame, and has its layers ready. So nothing can fail once the window has left it out.
    pub(crate) fn draw(
        &mut self, gpu: &crate::render::Gpu, renderer: &crate::render::Renderer, encoder: &mut rune_gpu::CommandEncoder, (id, veil): (NodeId, Option<NodeId>), sid: u16, crop: [i32; 4], place: Place,
    ) -> bool {
        let size = ((crop[2] - crop[0]).max(0) as u32, (crop[3] - crop[1]).max(0) as u32);
        if self.base.root_layer.is_none() || size.0 == 0 || size.1 == 0 { return false; }
        let Some(surface) = self.make(gpu, size, renderer.core.format()) else { return false };
        let view = surface.texture.create_view(&rune_gpu::TextureViewDescriptor::default());
        if !renderer.core.draw_group(&gpu.device, encoder, &view, sid, crop) { return false; }
        let s = f64::from(place.scale);
        let Some(host) = self.host(s) else { return false };
        // SAFETY: new layers of our own on the main thread, in none that is on the screen. An `IOSurface`
        // is an object a layer takes as its contents.
        unsafe {
            let (Some(clip), Some(layer)) = (new_layer(s), new_layer(s)) else { return false };
            let r = place.clip.map(|v| f64::from(v) / s);
            // The clip's own space is the window's.
            let window = cg_rect([r[0], r[1], r[2] - r[0], r[3] - r[1]]);
            let (): () = msg_send![&*clip, setMasksToBounds: YES];
            let (): () = msg_send![&*clip, setFrame: window];
            let (): () = msg_send![&*clip, setBounds: window];
            let c = place.shown.map(|v| f64::from(v) / s);
            let (): () = msg_send![&*layer, setAnchorPoint: CGPoint { x: 0.0, y: 0.0 }];
            let (): () = msg_send![&*layer, setBounds: cg_rect([0.0, 0.0, c[2] - c[0], c[3] - c[1]])];
            let (): () = msg_send![&*layer, setContents: surface.raw.0];
            let (): () = msg_send![&*clip, addSublayer: layer.as_ptr()];
            self.drawn.push(Drawn { id, veil, host, clip, layer, _surface: surface, place });
        }
        true
    }

    /// The layer ours are in, above the window's picture.
    fn host(&mut self, scale: f64) -> Option<Retained<AnyObject>> {
        let host = self.base.ensure_host(scale)?;
        // SAFETY: our own live layer, on the main thread.
        unsafe { let (): () = msg_send![&*host, setZPosition: Z]; }
        Some(host)
    }

    /// A surface in the window's colours.
    fn make(&self, gpu: &crate::render::Gpu, size: (u32, u32), format: rune_gpu::TextureFormat) -> Option<Surface> {
        // SAFETY: a live retained `CAMetalLayer`, read on the main thread.
        let space = self.base.metal.as_deref().and_then(|m| unsafe { &*std::ptr::from_ref(m).cast::<CAMetalLayer>() }.colorspace());
        make(gpu, size, format, space.as_deref())
    }

    /// Has a layer ready for the window's picture, `size` pixels large. Returns whether it could be had.
    pub(crate) fn make_patch(&mut self, gpu: &crate::render::Gpu, renderer: &crate::render::Renderer, size: (u32, u32), scale: f64) -> bool {
        self.next_patch = None;
        let Some(surface) = self.make(gpu, size, renderer.core.format()) else { return false };
        let Some(host) = self.host(scale) else { return false };
        // SAFETY: a new layer of our own on the main thread, in none. An `IOSurface` is an object a layer
        // takes as its contents.
        unsafe {
            let Some(layer) = new_layer(scale) else { return false };
            let (): () = msg_send![&*layer, setOpaque: YES];
            let (): () = msg_send![&*layer, setFrame: cg_rect([0.0, 0.0, f64::from(size.0) / scale, f64::from(size.1) / scale])];
            let (): () = msg_send![&*layer, setContents: surface.raw.0];
            self.next_patch = Some(Patch { host, layer, surface });
        }
        true
    }

    /// Draws the window's picture into it, as it was just drawn for the window.
    pub(crate) fn draw_patch(&self, renderer: &crate::render::Renderer, encoder: &mut rune_gpu::CommandEncoder, clear: [f32; 4]) {
        let Some(patch) = &self.next_patch else { return };
        renderer.draw_timed(encoder, &patch.surface.texture.create_view(&rune_gpu::TextureViewDescriptor::default()), clear, None);
    }

    /// Lays the picture last drawn over the window: under the group and at once, in place of every
    /// earlier one, or over everything and seen `from` that time on, however busy the app is then. In
    /// the transaction that is open.
    pub(crate) fn cover(&mut self, from: Option<f64>) {
        let now = media_now();
        if from.is_none() { self.bare(); }
        // Those that nobody has seen since the next one's time came.
        while self.patches.get(1).is_some_and(|(at, _)| *at <= now) { let (_, patch) = self.patches.remove(0); patch.go(); }
        let Some(patch) = self.next_patch.take() else { return };
        // SAFETY: live layers of our own and new objects on the main thread, inside an open transaction.
        unsafe {
            let z = if from.is_some() { Z_OVER } else { Z_UNDER };
            let (): () = msg_send![&*patch.layer, setZPosition: z];
            if let Some(from) = from.filter(|at| *at > now) && let Some(class) = lookup_class(c"CABasicAnimation")
                && let Some(anim) = Retained::<AnyObject>::retain_raw(msg_send![class, animationWithKeyPath: NSString::from_str("opacity").as_objc_ptr()])
            {
                // Not to be seen until then.
                let none = NSNumber::new_f64(0.0);
                let (): () = msg_send![&*anim, setFromValue: none.as_ptr()];
                let (): () = msg_send![&*anim, setToValue: none.as_ptr()];
                let (): () = msg_send![&*anim, setBeginTime: now - 1.0];
                let (): () = msg_send![&*anim, setDuration: from - now + 1.0];
                let (): () = msg_send![&*patch.layer, addAnimation: anim.as_ptr(), forKey: NSString::from_str("from").as_objc_ptr()];
            }
            let (): () = msg_send![&*patch.host, addSublayer: patch.layer.as_ptr()];
        }
        self.patches.push((from.unwrap_or(now), patch));
    }

    /// Takes every patch away. In the transaction that is open, or at once.
    pub(crate) fn bare(&mut self) { for (_, patch) in self.patches.drain(..) { patch.go(); } }

    /// Shows what was last drawn, each group on its path. In the transaction that is open.
    pub(crate) fn show(&mut self, legs: &[Leg]) {
        self.hide();
        let path = |id: NodeId| legs.iter().find(|leg| leg.id == id).map(|leg| leg.path);
        for group in self.drawn.drain(..) {
            let Some(own) = path(group.id) else { continue };
            let on = |v| group.place.on_pixels(v);
            let own = Played::new(own.between(on(own.at(own.start())), on(own.target())));
            // SAFETY: live layers of our own on the main thread, inside an open transaction.
            unsafe { let (): () = msg_send![&*group.host, addSublayer: group.clip.as_ptr()]; }
            let shown = Shown { path: own, fade: group.veil.and_then(path).map(Played::new), group };
            shown.play();
            shown.play_fade();
            self.shown.push(shown);
        }
    }

    /// What was drawn and isn't shown never will be.
    pub(crate) fn drop_drawn(&mut self) { self.drawn.clear();
        self.next_patch = None; }

    /// Has these go on along their paths from `at` on.
    pub(crate) fn turn(&mut self, legs: &[Leg], at: f64) {
        let mut tx = Transaction::begin();
        for shown in &mut self.shown {
            for Leg { id, path: to, .. } in legs {
                if *id == shown.group.id {
                    shown.path.turn(to.between(shown.path.pose(at).offset, shown.group.place.on_pixels(to.target())), at);
                    shown.play();
                }
                if Some(*id) == shown.group.veil && let Some(fade) = &mut shown.fade {
                    fade.turn(*to, at);
                    shown.play_fade();
                }
            }
        }
        tx.commit();
        // Before the app does anything else, which may take long.
        super::flush_present_transaction();
    }

    /// Takes the groups' layers away. In the transaction that is open, or at once.
    pub(crate) fn hide(&mut self) {
        // SAFETY: our own live layers, on the main thread.
        for shown in self.shown.drain(..) { unsafe { let (): () = msg_send![&*shown.group.clip, removeFromSuperlayer]; } }
    }

    /// The window or what drew it is gone.
    pub(crate) fn drop_all(&mut self) {
        self.drop_drawn();
        let mut tx = Transaction::begin();
        self.hide();
        self.bare();
        tx.commit();
        self.base.detach_all();
    }

    pub(crate) fn transaction() -> Transaction { Transaction::begin() }
}

/// Without Metal nothing can be drawn into one.
#[cfg(not(feature = "metal-backend"))]
fn make(_: &crate::render::Gpu, _: (u32, u32), _: rune_gpu::TextureFormat, _: Option<&CGColorSpace>) -> Option<Surface> { None }

#[cfg(feature = "metal-backend")]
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
    // From here on it is given back whatever fails.
    let owned = Raw(raw.cast_mut().cast());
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
        dimension: rune_gpu::TextureDimension::D2, format, // A frosted pane reads what is drawn under it.
        usage: rune_gpu::TextureUsages::RENDER_ATTACHMENT | rune_gpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    };
    // SAFETY: a live surface just made for this descriptor; the texture retains it.
    let texture = unsafe { gpu.device.texture_from_iosurface(raw.cast_mut().cast::<c_void>(), 0, metal, &desc, std::sync::Arc::new(())) };
    Some(Surface { texture: texture.ok()?, raw: owned })
}

/// The most points in time a path is sampled at.
const MOST: f64 = (LONGEST + 1.0) * RATE;

/// Looks of a layer at even steps from a time on, the last of them at rest.
struct Sampled<const N: usize> { begin: f64, looks: Vec<[f64; N]> }

/// A path, and until its last turn the one before, so it makes no difference which refresh the change
/// reaches the screen in.
fn sample<const N: usize>(played: &Played, looks: impl Fn(Pose) -> [f64; N]) -> Sampled<N> {
    let path = played.path();
    // From a little ago: the first refresh to see this may be earlier than the clock says now.
    let begin = media_now().min(path.start()) - 2.0 / RATE;
    let steps = ((path.end() - begin) * RATE).ceil().clamp(1.0, MOST) as usize;
    Sampled { begin, looks: (0..=steps).map(|k| looks(if k == steps { path.rest() } else { played.pose(begin + k as f64 / RATE) })).collect() }
}

impl<const N: usize> Sampled<N> {
    fn last(&self) -> [f64; N] { self.looks[self.looks.len() - 1] }

    /// Has `layer` take these looks, what `keys` names of it. It is as in the last already.
    ///
    /// # Safety
    /// A live layer of our own, on the main thread, inside an open transaction.
    unsafe fn play(&self, layer: &AnyObject, keys: [&str; N]) {
        for (axis, key) in keys.into_iter().enumerate() {
            let key = NSString::from_str(key);
            // SAFETY: as the caller says, and new objects.
            unsafe {
                if self.looks.iter().all(|p| p[axis] == self.last()[axis]) { let (): () = msg_send![layer, removeAnimationForKey: key.as_objc_ptr()]; continue; }
                let values: Vec<Retained<NSNumber>> = self.looks.iter().map(|p| NSNumber::new_f64(p[axis])).collect();
                let values: Vec<*const AnyObject> = values.iter().map(|n| n.as_ptr().cast_const().cast()).collect::<Vec<_>>();
                let Some(class) = lookup_class(c"CAKeyframeAnimation") else { return };
                let Some(anim) = Retained::retain_raw(msg_send![class, animationWithKeyPath: key.as_objc_ptr()]) else { return };
                let anim: Retained<AnyObject> = anim;
                let (): () = msg_send![&*anim, setValues: NSArray::from_ptrs(&values).as_ptr()];
                let (): () = msg_send![&*anim, setDuration: (self.looks.len() - 1) as f64 / RATE];
                let (): () = msg_send![&*anim, setBeginTime: self.begin];
                let (): () = msg_send![&*anim, setRemovedOnCompletion: NO];
                if !kCAAnimationLinear.is_null() { let (): () = msg_send![&*anim, setCalculationMode: kCAAnimationLinear]; }
                if !kCAFillModeBoth.is_null() { let (): () = msg_send![&*anim, setFillMode: kCAFillModeBoth]; }
                let range = crate::platform::promotion::FrameRateRange { minimum: 60.0, maximum: 240.0, preferred: 120.0 };
                let (): () = msg_send![&*anim, setPreferredFrameRateRange: range];
                let (): () = msg_send![layer, addAnimation: anim.as_ptr(), forKey: key.as_objc_ptr()];
            }
        }
    }
}

impl Shown {
    /// Has the layer go along its path.
    fn play(&self) {
        let place = &self.group.place;
        let (c, about) = (place.shown.map(|v| f64::from(v) / f64::from(place.scale)), place.anchor.map(|v| f64::from(v) / f64::from(place.scale)));
        // Where its upper left corner is, how much of it shows, and how large it is.
        let all = sample(&self.path, |p| {
            let k = f64::from(p.scale);
            [about[0] + (c[0] - about[0]) * k + f64::from(p.offset.x), about[1] + (c[1] - about[1]) * k + f64::from(p.offset.y), f64::from(p.opacity), k]
        });
        let [x, y, opacity, scale] = all.last();
        // SAFETY: our own live layer and a new object on the main thread, inside an open transaction.
        unsafe {
            let (): () = msg_send![&*self.group.layer, setPosition: CGPoint { x, y }];
            let (): () = msg_send![&*self.group.layer, setOpacity: opacity as f32];
            let (): () = msg_send![&*self.group.layer, setValue: NSNumber::new_f64(scale).as_ptr(), forKeyPath: NSString::from_str("transform.scale").as_objc_ptr()];
            all.play(&self.group.layer, ["position.x", "position.y", "opacity", "transform.scale"]);
        }
    }

    /// Has the layer around it fade as its veil does.
    fn play_fade(&self) {
        let Some(fade) = &self.fade else { return };
        let all = sample(fade, |p| [f64::from(p.opacity)]);
        // SAFETY: our own live layer, on the main thread, inside an open transaction.
        unsafe {
            let (): () = msg_send![&*self.group.clip, setOpacity: all.last()[0] as f32];
            all.play(&self.group.clip, ["opacity"]);
        }
    }
}
