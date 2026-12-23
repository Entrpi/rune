//! Subtrees moved by their own offset: one spatial scope against ordinary paint, frame by frame.

#![forbid(unsafe_code)]

use rune_runtime::runtime::paint::spatial::{OffsetScopes, rigid::TEST_OFFSET_SCOPES};

use super::cpu_boot::{self, Scene, Target};
use crate::runtime::paint::PaintSlotExt as _;
use crate::{Color, Cx, El, Env, FontSmoothing, Live, Runtime, Spring, TextStyle, col, el, text};

const SPRING: Spring = Spring::new(0.35, 0.0);
const SIZE: (f32, f32) = (320.0, 200.0);

static TURN: crate::Icon = crate::Icon { name: "offset-undo", view: 256.0, body: r#"<path d="M232,144a64.07,64.07,0,0,1-64,64H80a8,8,0,0,1,0-16h88a48,48,0,0,0,0-96H51.31l34.35,34.34a8,8,0,0,1-11.32,11.32l-48-48a8,8,0,0,1,0-11.32l48-48A8,8,0,0,1,85.66,45.66L51.31,80H168A64.07,64.07,0,0,1,232,144Z" fill="currentColor"/>"# };

struct State { x: Live<[f32; 2]>, scene: &'static str, drag: bool, rows: Vec<usize>, note: bool }

fn rgb(r: f32, g: f32, b: f32) -> Color { Color { r, g, b, a: 1.0 } }

fn view(s: &State, _: &mut Cx<State>) -> El {
    let back = || el().w_full().h_full().fill(rgb(0.05, 0.06, 0.08));
    let moved = |e: El| if s.drag { e.live_offset(&s.x) } else { e.live_offset(s.x.smooth(SPRING)) };
    let words = ["signal harbor violet", "copper meadow lantern", "granite thistle orbit", "quarry saddle ember"];
    match s.scene {
        "text rows" => {
            let list = (0..12).fold(col().w_full(), |c, i| {
                c.child(el().key(format!("r{i}")).w_full().h(17.3).child(text(words[i % 4]).font(TextStyle::new(12.0, 400.0))))
            });
            back().child(el().clip_y().absolute(11.4, 9.7).size(280.0, 160.0).key("port").child(moved(list.key("moved"))))
        }
        "many sizes" => {
            let list = (0..14).fold(col().w_full(), |c, i| c.child(el().key(format!("r{i}")).w_full().h(15.3).child(text(words[i % 4]).font(TextStyle::new(8.0 + i as f32 * 0.7, 400.0)))));
            back().child(el().absolute(41.1, 40.1).size(280.0, 90.0).key("port").child(moved(list.key("moved"))))
        }
        // 40 sizes of 26 letters, each at 16 phases.
        "too many" => {
            let list = (0..40).fold(col().w_full(), |c, i| c.child(el().key(format!("r{i}")).w_full().h(4.0).child(text("abcdefghijklmnopqrstuvwxyz").font(TextStyle::new(8.0 + i as f32 * 0.13, 400.0)))));
            back().child(el().absolute(41.1, 20.1).size(280.0, 160.0).key("port").child(moved(list.key("moved"))))
        }
        "one icon" => back().child(moved(el().absolute(41.4, 60.7).size(60.0, 40.0).key("moved").child(el().absolute(3.3, 2.2).child(crate::icon(&TURN, 14.0).color(rgb(1.0, 1.0, 1.0)))).child(el().absolute(25.3, 2.2).size(1.0, 1.0)))),
        "icons" => {
            let list = (0..8).fold(col().w_full(), |c, i| {
                c.child(el().key(format!("r{i}")).w_full().h(19.3).child(el().absolute(3.3, 2.2).child(crate::icon(&TURN, [14.0, 11.5][i % 2]).color(rgb(0.4, 0.8, 1.0))))
                    .child(el().absolute(24.4, 1.1).child(text(words[i % 4]).font(TextStyle::new(12.0, 400.0)))))
            });
            back().child(el().absolute(41.4, 60.7).size(280.0, 160.0).key("port").child(moved(list.key("moved"))))
        }
        "boxes" => {
            let list = (0..10).fold(col().w_full().gap(3.1), |c, i| {
                let k = (i % 5) as f32;
                c.child(el().key(format!("b{i}")).w(200.6).h(15.7).fill(rgb(0.2 + 0.1 * k, 0.8 - 0.1 * k, 0.4)).child(el().absolute(5.3, 4.2).size(20.9, 7.3).fill(rgb(0.9, 0.9, 1.0))))
            });
            back().child(el().clip_y().absolute(11.4, 9.7).size(280.0, 160.0).key("port").child(moved(list.key("moved"))))
        }
        "all in view" => {
            let list = (0..5).fold(col().w_full().gap(3.0), |c, i| {
                let k = (i % 5) as f32;
                c.child(el().key(format!("b{i}")).w(200.0).h(12.0).fill(rgb(0.2 + 0.1 * k, 0.8 - 0.1 * k, 0.4)).child(el().absolute(5.1, 3.1).size(20.2, 6.1).fill(rgb(0.9, 0.9, 1.0))))
            });
            back().child(el().absolute(11.1, 90.1).size(280.0, 90.0).key("port").child(moved(list.key("moved"))))
        }
        "text in view" => {
            let list = (0..5).fold(col().w_full(), |c, i| c.child(el().key(format!("r{i}")).w_full().h(17.3).child(text(words[i % 4]).font(TextStyle::new(12.0, 400.0)))));
            back().child(el().absolute(11.1, 90.1).size(280.0, 90.0).key("port").child(moved(list.key("moved"))))
        }
        "grid" => {
            let rows = ["signal harbor violet", "copper meadow", "granite thistle orbit", "quarry saddle"].map(|t| std::rc::Rc::new(crate::el::GridRow::new(t, Vec::new(), TextStyle::new(12.0, 400.0)))).to_vec();
            back().child(el().absolute(11.4, 90.7).size(280.0, 90.0).key("port").child(moved(el().key("moved").w(192.0).h(72.0).child(crate::el::grid(24, 8.0, 18.0, rows).w(192.0).h(72.0)))))
        }
        "edits" => {
            let list = s.rows.iter().fold(col().w_full().gap(3.0), |c, &i| {
                let k = (i % 5) as f32;
                c.child(el().key(format!("b{i}")).w(200.0).h(12.0).fill(rgb(0.2 + 0.1 * k, 0.8 - 0.1 * k, 0.4)).child(el().absolute(5.1 + i as f32, 3.1).size(20.2, 6.1).fill(rgb(0.9, 0.9, 1.0))))
            });
            let note = s.note.then(|| el().absolute(11.1, 2.1).size(30.0, 5.0).key("note").fill(rgb(1.0, 0.4, 0.4)).child(el().absolute(2.0, 1.0).size(3.0, 3.0).fill(rgb(1.0, 1.0, 1.0))));
            back().children(note).child(el().absolute(11.1, 50.1).size(280.0, 130.0).key("port").child(moved(list.key("moved"))))
        }
        "hovers" => {
            let list = (0..6).fold(col().w_full().gap(3.0), |c, i| c.child(el().key(format!("h{i}")).w(200.0).h(12.0).fill(rgb(0.2, 0.3, 0.4)).hover(rgb(1.0, 1.0, 1.0)).hover_motion(crate::Anim::INSTANT, crate::Anim::INSTANT)));
            back().child(el().absolute(11.1, 50.1).size(280.0, 130.0).key("port").child(moved(list.key("moved"))))
        }
        "buttons" => {
            let list = (0..5).fold(col().w_full().gap(1.7), |c, i| {
                c.child(el().key(format!("b{i}")).w(200.0).h(14.3).fill(rgb(0.3, 0.4, 0.5)).on_press(|_: &mut State, _: &mut crate::Tx| {})
                    .child(el().absolute(6.1, 3.7).key(format!("inner{i}")).size(40.3, 6.9).fill(rgb(0.9, 0.9, 1.0)).on_press(|_: &mut State, _: &mut crate::Tx| {})))
            });
            back().child(el().absolute(11.1, 90.1).size(280.0, 90.0).key("port").child(moved(list.key("moved"))))
        }
        "card" => back().child(
            moved(el().absolute(30.7, 80.3).key("moved").size(151.3, 61.7).radius(8.0).fill(rgb(0.2, 0.25, 0.3)).border(0.5, rgb(0.6, 0.6, 0.7)))
                .child(el().absolute(9.3, 11.9).size(1.0, 33.1).fill(rgb(1.0, 0.5, 0.2)))
                .child(col().absolute(17.7, 9.1).size(120.3, 44.9).center().gap(2.7).children((0..3).map(|i| {
                    el().size(90.1 - 7.3 * i as f32, 9.7).fill(rgb(0.3, 0.5 + 0.1 * i as f32, 0.7)).child(el().absolute(2.4, 2.4).size(5.1, 4.9).fill(rgb(1.0, 1.0, 1.0)))
                }))),
        ),
        // As a switch is drawn: the knob is centred in its track.
        "switch" => back().child(
            el().absolute(20.3, 30.6).size(120.0, 20.0).fill(rgb(0.3, 0.4, 0.5)).child(
                moved(el().absolute(2.0, 2.0).key("moved").size(16.0, 16.0).fill(rgb(1.0, 1.0, 1.0)))
                    .child(el().absolute(4.0, 4.0).size(8.0, 8.0).fill(rgb(0.8, 0.2, 0.2))),
            ),
        ),
        _ => unreachable!(),
    }
}

fn new(scene: &'static str, drag: bool, scale: f32, mode: OffsetScopes, smoothing: FontSmoothing) -> Runtime<State> {
    set(mode);
    let mut rt = Runtime::new(State { x: Live::new([0.0, 0.0]), scene, drag, rows: (0..5).collect(), note: false }, view, SIZE, Env::new(true, scale));
    rt.set_font_smoothing(smoothing);
    rt.core_mut().text.atlas.outlines.set_support(crate::text::outline::Support::Drawn);
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn set(mode: OffsetScopes) { TEST_OFFSET_SCOPES.with(|c| c.set(Some(mode))); }

/// Steps both runtimes one frame, `now` and then as painted today, after `f` changed each.
fn step<R>(now: &mut Runtime<State>, today: &mut Runtime<State>, mode: OffsetScopes, f: impl Fn(&mut Runtime<State>) -> R) {
    for (m, rt) in [(mode, now), (OffsetScopes::Off, today)] { set(m); f(rt); rt.frame(1.0 / 60.0); }
}

fn window(scale: f32) -> (u32, u32) { ((SIZE.0 * scale).ceil() as u32, (SIZE.1 * scale).ceil() as u32) }

/// `None` for text drawn from outlines, which only a GPU draws: such scenes compare by place alone.
fn pixels(rt: &Runtime<State>) -> Option<Vec<u8>> {
    let core = rt.core();
    let (w, h) = window(core.env.scale);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut scene = Scene::new(&core.instances, &core.text.atlas, &core.images, (w, h), [0.05, 0.06, 0.08, 1.0])
        .srgb_blend(core.srgb_blend())
        .fade_stops(core.fade_stops());
    if !core.spatial_nodes().is_empty() { scene = scene.spatial_nodes(core.spatial_nodes()); }
    cpu_boot::paint(&scene, &mut Target::new(&mut px, w, h), 1).ok()?;
    Some(px)
}

/// The window rect `[x, y, w, h]` (device px) of every instance that shows inside its clip.
fn placed(rt: &Runtime<State>) -> Vec<[f32; 4]> {
    let (core, nodes) = (rt.core(), rt.spatial_nodes());
    let s = rt.core().env.scale;
    core.instances.iter().filter_map(|i| {
        let (o, nc) = nodes.get(usize::from(i.spatial_id())).map_or(([0.0; 2], crate::render::NO_CLIP), |n| (n.offset, n.clip));
        let r = [i.rect[0] + o[0], i.rect[1] + o[1], i.rect[2], i.rect[3]];
        let c: [f32; 4] = core::array::from_fn(|k| { let e = i.clip[k] + if i.clip[k].abs() < 1e5 { o[k % 2] } else { 0.0 }; if k < 2 { e.max(nc[k]).max(0.0) } else { e.min(nc[k]).min([SIZE.0, SIZE.1][k - 2] * s) } });
        (r[0] + r[2] > c[0] + 0.5 && r[1] + r[3] > c[1] + 0.5 && r[0] < c[2] - 0.5 && r[1] < c[3] - 0.5).then_some(r)
    }).collect()
}

/// Each box's place against the first moved box, and its size: constant when the group keeps its shape.
fn shape(rt: &Runtime<State>) -> Vec<[f32; 4]> {
    let all = placed(rt);
    let first = all[if rt.state.scene == "switch" { 2 } else { 1 }];
    all.iter().skip(if rt.state.scene == "switch" { 2 } else { 1 }).map(|r| [r[0] - first[0], r[1] - first[1], r[2], r[3]]).collect()
}

fn bend(now: &[[f32; 4]], still: &[[f32; 4]]) -> f32 {
    if now.len() != still.len() { return 0.0; }
    now.iter().zip(still).flat_map(|(a, b)| (0..4).map(move |k| (a[k] - b[k]).abs())).fold(0.0, f32::max)
}

fn scoped(rt: &Runtime<State>) -> bool { rt.core().paint.spatial.entries.iter().any(|e| e.by_offset) }

/// The frames of one run against the same frames painted today.
#[derive(Default)]
struct Tally { frames: usize, scoped: usize, painted: usize, shifted: usize, worst: f32, counts: usize, differ: usize, channel: u8, bend: [f32; 2] }

impl Tally {
    fn add(&mut self, now: &Runtime<State>, today: &Runtime<State>) {
        self.frames += 1;
        self.scoped += usize::from(scoped(now));
        let (a, b) = (placed(now), placed(today));
        if a.len() == b.len() {
            let worst = a.iter().zip(&b).flat_map(|(a, b)| (0..4).map(move |k| (a[k] - b[k]).abs())).fold(0.0f32, f32::max);
            self.worst = self.worst.max(worst);
            self.shifted += usize::from(worst > 1.0 / 32.0);
        } else { self.counts += 1; }
        let (Some(a), Some(b)) = (pixels(now), pixels(today)) else { return; };
        self.painted += 1;
        // A letter that starts left of the window rounds to the other quarter today, so where text
        // slides out there the first 8 points don't count.
        let (w, _) = window(now.core().env.scale);
        let skip = if now.state.scene == "text in view" { (8.0 * now.core().env.scale) as usize * 4 } else { 0 };
        let worst = a.chunks_exact(w as usize * 4).zip(b.chunks_exact(w as usize * 4)).flat_map(|(a, b)| a[skip..].iter().zip(&b[skip..])).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        self.differ += usize::from(worst > 0);
        self.channel = self.channel.max(worst);
    }
    /// Every frame shows the same boxes in the same places, and the same pixels where a CPU can paint them.
    fn assert_same(&self, name: &str, outlines: bool) {
        assert_eq!((self.differ, self.painted), (0, if outlines { 0 } else { self.frames }), "{name}");
        // A letter that carries its phases is a box of all of them, so its place says nothing.
        assert!(!outlines || (self.shifted, self.counts) == (0, 0), "{name}: {}", self.line());
    }
    fn line(&self) -> String {
        format!("{:4} frames, {:4} scoped, {:4} off by >1/32 px (worst {:.3}), {} counts differ, pixels differ in {}/{} (worst {}), shape bends {:.3} scoped {:.3} today",
            self.frames, self.scoped, self.shifted, self.worst, self.counts, self.differ, self.painted, self.channel, self.bend[0], self.bend[1])
    }
}

/// Whether this scene's group opens a scope: at some scales the centred knob would round to
/// another size in its track than at its offset, so it paints as ever.
fn opens(scene: &str, scale: f32) -> bool { scene != "switch" || ![1.1, 1.25, 1.75].contains(&scale) }

/// A drag: the offset is set directly, in uneven steps, and nothing animates. Every frame is today's.
fn drag(scene: &'static str, scale: f32, smoothing: FontSmoothing) {
    let [mut now, mut today] = [OffsetScopes::Glide, OffsetScopes::Off].map(|m| new(scene, true, scale, m, smoothing));
    let mut all = Tally::default();
    for k in 0..240 {
        let at = [((k * 37) % 91) as f32 * 0.173 - 4.0, ((k * 53) % 97) as f32 * 0.219 - 12.0];
        step(&mut now, &mut today, OffsetScopes::Glide, |rt| rt.state.x.set(at));
        all.add(&now, &today);
    }
    println!("{scene:12} drag {smoothing:?} {scale:5} {}", all.line());
    all.assert_same(&format!("{scene} dragged at {scale}"), smoothing != FontSmoothing::On && scene.starts_with("text"));
    assert_eq!(all.scoped > 200, opens(scene, scale), "{scene} at {scale}");
}

/// Glides to a few targets, the last two before the glide ahead of them ends: `[moving, at rest]`.
fn run(scene: &'static str, scale: f32, mode: OffsetScopes, smoothing: FontSmoothing, axes: [f32; 2]) -> [Tally; 2] {
    let [mut now, mut today] = [mode, OffsetScopes::Off].map(|m| new(scene, false, scale, m, smoothing));
    let mut tallies = [Tally::default(), Tally::default()];
    let whole = matches!(scene, "switch" | "all in view" | "text in view" | "card");
    let shapes = [shape(&now), shape(&today)];
    for (to, frames) in [(-13.0f32, 45), (-31.4, 45), (-7.77, 45), (0.0, 45), (-40.25, 9), (-3.6, 45)] {
        let at = if scene == "switch" { [-to, 0.0] } else { [to * axes[0], to * axes[1]] };
        for f in 0..frames {
            step(&mut now, &mut today, mode, |rt| if f == 0 { rt.state.x.set(at); });
            let tally = &mut tallies[usize::from(!now.core().scene.store().running())];
            if whole { for (k, rt) in [&now, &today].into_iter().enumerate() { tally.bend[k] = tally.bend[k].max(bend(&shape(rt), &shapes[k])); } }
            tally.add(&now, &today);
        }
    }
    let name = format!("{scene:12} {mode:?} {smoothing:?} {axes:?} {scale:5}");
    println!("{name} moving {}\n{name} rest   {}", tallies[0].line(), tallies[1].line());
    tallies[1].assert_same(&format!("{name} at rest"), smoothing != FontSmoothing::On && scene.starts_with("text"));
    tallies
}

fn glides(scene: &'static str, mode: OffsetScopes, scales: &[f32]) {
    for &scale in scales {
        let [moving, _] = run(scene, scale, mode, FontSmoothing::Windfoil, [0.0, 1.0]);
        assert_eq!(moving.scoped, if opens(scene, scale) { moving.frames } else { 0 }, "{scene} at {scale}");
        assert!(!opens(scene, scale) || moving.bend[0] <= 1.0 / 32.0, "{scene} at {scale}: the group moves as one piece");
    }
}

/// The Mac's default text: masks chosen by phase while they paint, against the node picking one.
fn phased(scales: &[f32], scene: &'static str) {
    for &scale in scales {
        for axes in [[0.0, 1.0], [1.0, 0.0], [0.7, 1.0]] {
            let [moving, _] = run(scene, scale, OffsetScopes::Glide, FontSmoothing::On, axes);
            assert!(moving.scoped + 2 > moving.frames, "{scene} at {scale}: {} of {} frames scoped", moving.scoped, moving.frames);
        }
    }
}
macro_rules! phased { ($($name:ident: $scene:expr;)*) => { $(mod $name {
    use super::*;
    #[test] fn a() { phased(&[1.0, 1.25], $scene); }
    #[test] fn b() { phased(&[1.333, 1.5], $scene); }
    #[test] fn c() { phased(&[1.75, 2.0], $scene); }
    #[test] fn d() { phased(&[3.0], $scene); }
})* }; }
phased! { phased_text: "text in view"; phased_rows: "text rows"; phased_icons: "icons"; }

/// A terminal grid's letters don't carry phases, so it paints as ever while it glides.
#[test]
fn a_grid_paints_as_ever() {
    for scale in [1.0, 1.5, 2.0] {
        let [moving, _] = run("grid", scale, OffsetScopes::Glide, FontSmoothing::On, [0.7, 1.0]);
        assert_eq!((moving.differ, moving.scoped), (0, 0), "at {scale}");
    }
}

macro_rules! cases {
    ($($name:ident: $scene:literal, $mode:ident;)*) => { $(mod $name {
        use super::*;
        #[test] fn low() { glides($scene, OffsetScopes::$mode, &[1.0, 1.25]); }
        #[test] fn mid() { glides($scene, OffsetScopes::$mode, &[1.333, 1.5]); }
        #[test] fn high() { glides($scene, OffsetScopes::$mode, &[1.75, 2.0]); }
    })* };
}
cases! {
    glide_text: "text rows", Glide; glide_boxes: "boxes", Glide; glide_switch: "switch", Glide;
    glide_view: "all in view", Glide; glide_text_view: "text in view", Glide; glide_card: "card", Glide;
    pixels_switch: "switch", Pixels; pixels_card: "card", Pixels;
}

/// Which button takes a press, probed at and around every edge of every button while the group glides.
fn aims(scale: f32) {
    let [mut on, mut off] = [OffsetScopes::Glide, OffsetScopes::Off].map(|m| new("buttons", false, scale, m, FontSmoothing::Windfoil));
    let near = [0.0f32, 0.01, 0.05, 0.25];
    let (mut probes, mut hits, mut wrong, mut frames, mut worst) = (0usize, 0usize, [0usize; 4], 0usize, String::new());
    for to in [-13.0f32, -31.4, -7.77, 0.0, -40.25, 20.6] {
        for _ in 0..40 {
            step(&mut on, &mut off, OffsetScopes::Glide, |rt| rt.state.x.set([to * 0.3, to]));
            frames += 1;
            assert!(scoped(&on));
            let boxes: Vec<[f32; 4]> = off.core().tree.iter_nodes().filter(|n| n.key.as_deref().is_some_and(|k| k.starts_with('b') || k.starts_with("inner"))).filter_map(|n| off.core().scene_exact_rect(n.id)).map(|r| r.edges()).collect();
            for b in &boxes {
                let mid = [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5];
                for k in 0..4 { for (n, d) in near.iter().enumerate() { for sign in [-1.0f32, 1.0] {
                    let mut at = mid;
                    at[k % 2] = b[k] + sign * d;
                    let key = |rt: &Runtime<State>| rt.element_at(at[0], at[1]).map(|p| p.path.as_str().to_owned());
                    let (a, b) = (key(&on), key(&off));
                    probes += 1;
                    hits += usize::from(b.is_some());
                    if a != b { wrong[n] += 1; if n > 1 && worst.is_empty() { worst = format!(" e.g. {at:?} edge {k}: {a:?} vs {b:?}"); } }
                } } }
            }
        }
    }
    assert!(hits > 10_000, "the probes must land on buttons");
    println!("aim {scale:5}: {frames} frames, {probes} probes, {hits} on a button; other target at 0 / 0.01 / 0.05 / 0.25 pt from an edge: {wrong:?}{}", worst.chars().take(260).collect::<String>());
    assert_eq!(wrong[2..], [0, 0], "at 0.05 pt from an edge and beyond a press hits what it hits today");
}

macro_rules! aims { ($($name:ident: $scale:literal;)*) => { $(#[test] fn $name() { aims($scale); })* }; }
aims! { aim_1: 1.0; aim_2: 1.25; aim_3: 1.333; aim_4: 1.5; aim_5: 1.75; aim_6: 2.0; }

macro_rules! drags { ($($name:ident: $smoothing:ident, $scenes:expr, $($scale:literal)*;)*) => { $(#[test] fn $name() {
    for scene in $scenes { $(drag(scene, $scale, FontSmoothing::$smoothing);)* }
})* }; }
const DRAGGED: [&str; 5] = ["text rows", "boxes", "all in view", "switch", "card"];
drags! {
    drag_1: Windfoil, DRAGGED, 1.0 1.1 1.25; drag_2: Windfoil, DRAGGED, 1.333 1.5 1.667; drag_3: Windfoil, DRAGGED, 1.75 1.8; drag_4: Windfoil, DRAGGED, 2.0 3.0;
    drag_on_1: On, ["text rows", "text in view"], 1.0 1.1 1.25 1.333 1.5; drag_on_2: On, ["text rows", "text in view"], 1.667 1.75 1.8 2.0 3.0;
}

/// Where the icon's ink sits against the offset it follows, and how much ink there is.
fn ink(rt: &Runtime<State>) -> [f32; 3] {
    let (px, (w, _)) = (pixels(rt).unwrap(), window(rt.core().env.scale));
    let (base, mut sum) = (px[..3].iter().map(|v| f32::from(*v)).sum::<f32>(), [0.0f64; 3]);
    for (i, p) in px.chunks_exact(4).enumerate() {
        let v = f64::from(p[..3].iter().map(|v| f32::from(*v)).sum::<f32>() - base);
        for (s, k) in sum.iter_mut().zip([v * (i % w as usize) as f64, v * (i / w as usize) as f64, v]) { *s += k; }
    }
    let id = rt.core().tree.iter_nodes().find(|n| n.key.as_deref() == Some("moved")).unwrap().id;
    let (o, s) = (rt.core().scene.get(id, rune_motion::prop::OFFSET).unwrap_or(rune_motion::Vec2::ZERO), rt.core().env.scale);
    [(sum[0] / sum[2]) as f32 - o.x * s, (sum[1] / sum[2]) as f32 - o.y * s, sum[2] as f32]
}

/// How far an icon strays from the path it follows while it glides, and how its ink changes.
#[test]
fn icon_path() {
    for scale in [1.0f32, 1.25, 1.333, 1.5, 1.75, 2.0, 3.0] {
        let [today, now] = [OffsetScopes::Off, OffsetScopes::Glide].map(|mode| {
            let mut rt = new("one icon", false, scale, mode, FontSmoothing::On);
            let still = ink(&rt);
            let (mut seen, mut last, mut jump, mut scoped_frames) = (vec![still], still, 0.0f32, 0);
            rt.state.x.set([0.0, -13.0]);
            for _ in 0..45 { rt.frame(1.0 / 60.0); let now = ink(&rt); jump = jump.max((now[1] - last[1]).abs()).max((now[0] - last[0]).abs()); last = now; seen.push(now); scoped_frames += usize::from(scoped(&rt)); }
            let span = |k: usize| seen.iter().map(|v| v[k]).fold(f32::MIN, f32::max) - seen.iter().map(|v| v[k]).fold(f32::MAX, f32::min);
            println!("path {scale:5} {mode:?}: {scoped_frames} scoped; strays {:.3} px across, {:.3} px down; largest jump in one frame {jump:.3} px; ink {:.1}% to {:.1}% of still", span(0), span(1),
                100.0 * seen.iter().map(|v| v[2]).fold(f32::MAX, f32::min) / still[2], 100.0 * seen.iter().map(|v| v[2]).fold(f32::MIN, f32::max) / still[2]);
            [span(0), span(1), jump]
        });
        assert!(now.iter().zip(&today).all(|(n, t)| n - t < 0.01), "at {scale} it strays {now:?} px, today {today:?}");
    }
    set(OffsetScopes::Off);
}

/// Text needing more phases than a frame may draw paints as ever until they are ready.
#[test]
fn phases_wait_their_turn() {
    for (name, to) in [("down", [0.0, -13.0]), ("both", [-9.0, -13.0])] {
        let [mut on, mut off] = [OffsetScopes::Glide, OffsetScopes::Off].map(|m| new("many sizes", false, 2.0, m, FontSmoothing::On));
        let (mut waited, mut opened, mut closed_again, mut most, mut before) = (0, None, 0, 0, on.core().text.atlas.rasterized());
        for f in 0..40 {
            step(&mut on, &mut off, OffsetScopes::Glide, |rt| if f == 0 { rt.state.x.set(to); });
            let now = on.core().text.atlas.rasterized();
            most = most.max(now - before);
            before = now;
            if scoped(&on) { opened.get_or_insert(f); } else {
                if opened.is_some() { closed_again += 1; } else { waited += 1; }
                assert!(pixels(&on).unwrap() == pixels(&off).unwrap(), "{name}: frame {f} waits, so it paints as ever");
            }
            assert_eq!(placed(&on).len(), placed(&off).len(), "{name}: a letter is missing at frame {f}");
        }
        println!("wait {name}: {waited} frames before the scope opened at {opened:?}, closed again {closed_again}, most images drawn in a frame {most}");
        assert!(opened.is_some() && closed_again == 0);
    }
}

/// A group whose phases can't be ready in time stops trying, and paints as ever.
#[test]
fn phases_give_up() {
    let [mut on, mut off] = [OffsetScopes::Glide, OffsetScopes::Off].map(|m| new("too many", false, 2.0, m, FontSmoothing::On));
    let id = on.core().tree.iter_nodes().find(|n| n.key.as_deref() == Some("moved")).unwrap().id;
    let (mut waits, mut last, mut gave_up) = (0, 0, Vec::new());
    for f in 0..160 {
        step(&mut on, &mut off, OffsetScopes::Glide, |rt| if f % 20 == 0 { rt.state.x.set(if f % 40 == 0 { [-9.0, -13.0] } else { [0.0, 0.0] }); });
        let sp = &on.core().paint.spatial;
        let now = sp.phase_waits.iter().map(|w| w.1).max().unwrap_or(0);
        if now != last { waits += 1; }
        last = now;
        if sp.is_spilled(id) { gave_up.push(f); }
        assert!(scoped(&on) || pixels(&on).unwrap() == pixels(&off).unwrap(), "frame {f} paints as ever");
    }
    println!("wait too many: waited on {waits} frames, gave up from {:?} to {:?} ({} frames), scope open at the end {}", gave_up.first(), gave_up.last(), gave_up.len(), scoped(&on));
    assert!(!gave_up.is_empty() && waits <= 50);
}

/// A list still moves in one scope once its rows, or anything else in the window, have been
/// added, removed or reordered, and still paints as ever.
fn edits(scale: f32) {
    let [mut on, mut off] = [OffsetScopes::Glide, OffsetScopes::Off].map(|m| new("edits", false, scale, m, FontSmoothing::Windfoil));
    type Edit = fn(&mut State);
    let all: [(&str, Edit); 9] = [
        ("nothing", |_| {}), ("add last", |s| s.rows.push(5)), ("add first", |s| s.rows.insert(0, 6)), ("add middle", |s| s.rows.insert(3, 7)),
        ("remove", |s| { s.rows.remove(2); }), ("swap", |s| s.rows.swap(1, 4)), ("reverse", |s| s.rows.reverse()),
        ("elsewhere", |s| s.note = true), ("elsewhere gone", |s| s.note = false),
    ];
    let mut closed = Vec::new();
    for (k, (name, edit)) in all.into_iter().enumerate() {
        for (m, rt) in [(OffsetScopes::Glide, &mut on), (OffsetScopes::Off, &mut off)] { set(m); rt.update(|s, tx| { tx.instant(); edit(s); }); for _ in 0..140 { rt.frame(1.0 / 60.0); } }
        let id = on.core().tree.iter_nodes().find(|n| n.key.as_deref() == Some("moved")).unwrap().id;
        let slot = on.core().tree.slot_of_id(id).unwrap();
        let slots: Vec<usize> = on.core().tree.walk_present_from(slot).collect();
        let (len, dense) = (slots.len(), slots.windows(2).all(|w| w[1] == w[0] + 1));
        let to = if k % 2 == 0 { [0.0, -13.0] } else { [0.0, 0.0] };
        let (mut frames, mut open, mut differ, mut kept) = (0, 0, 0, 0);
        for f in 0..40 {
            step(&mut on, &mut off, OffsetScopes::Glide, |rt| if f == 0 { rt.state.x.set(to); });
            frames += 1;
            open += usize::from(scoped(&on));
            kept += on.core().paint.keep.or_init().last_kept as usize;
            differ += usize::from(!on.core().scene.store().running() && pixels(&on).unwrap() != pixels(&off).unwrap());
        }
        println!("edit {scale:5} {name:15} rows {:?}: subtree of {len}, contiguous {dense}; scope open {open} of {frames} frames, {kept} nodes kept, {differ} resting frames differ", on.state.rows);
        if open + 2 < frames { closed.push(name); }
        assert_eq!(differ, 0, "{name}: at rest it paints as ever");
    }
    assert!(closed.is_empty(), "the scope stayed closed after: {closed:?}");
}
#[test] fn edits_1() { edits(1.0); }
#[test] fn edits_125() { edits(1.25); }
#[test] fn edits_2() { edits(2.0); }

/// A row that comes under a still pointer, or leaves it, changes as it does today.
#[test]
fn hover_under_a_still_pointer() {
    for scale in [1.0f32, 1.5, 2.0] {
        let [mut on, mut off] = [OffsetScopes::Glide, OffsetScopes::Off].map(|m| { let mut rt = new("hovers", true, scale, m, FontSmoothing::Windfoil); rt.pointer_move(60.0, 60.0); rt.frame(1.0 / 60.0); rt });
        let (mut open, mut lit) = (0, 0);
        for f in 0..120 {
            // Moves on some frames and rests on others, so a change shows while still too.
            let y = -((f / 4 * 7) % 40) as f32;
            step(&mut on, &mut off, OffsetScopes::Glide, |rt| rt.state.x.set([0.0, y]));
            open += usize::from(scoped(&on));
            let (a, b) = (pixels(&on).unwrap(), pixels(&off).unwrap());
            lit += usize::from(b.chunks_exact(4).filter(|p| p[..3] == [255; 3]).count() > 100);
            assert!(a == b, "scale {scale} frame {f} at {y}");
        }
        assert!(open > 80 && (20..110).contains(&lit), "scoped {open}, lit {lit}");
    }
}
