//! Which moving groups the window may give away, what their pictures are, and input at an earlier time.

#![forbid(unsafe_code)]

use rune_motion::{Curve, Easing, Edge, Mover, NodeId, Path, Pose, SpringPair, Transition, Vec2, prop};
use rune_present::away::Home;
use rune_runtime::runtime::paint::spatial::{OffsetScopes, rigid::TEST_OFFSET_SCOPES};
use rune_runtime::runtime::paint::leaving::{Picture, Shows};
use rune_runtime_paint::runtime::paint::leaving::moving;

use crate::{Color, Cx, El, Env, FontSmoothing, Live, Runtime, ScrollSpec, Spring, TextStyle, Tx, col, el, text};

const SPRING: Spring = Spring::new(0.4, 0.0);
const SIZE: (f32, f32) = (400.0, 300.0);

struct State { open: bool, x: Live<[f32; 2]>, y: Live<[f32; 2]>, scene: &'static str, pressed: Vec<usize>, n: usize }

fn grey(v: f32) -> Color { Color { r: v, g: v, b: v, a: 1.0 } }

fn view(s: &State, _: &mut Cx<State>) -> El {
    let back = el().w_full().h_full().fill(grey(0.05));
    let rows = |n: usize| (0..n).fold(col().w_full(), |c, i| {
        c.child(el().key(format!("r{i}")).w_full().h(20.0).child(text(format!("row {i} signal {}", if i == 1 { s.n } else { 0 })).font(TextStyle::new(12.0, 400.0)))
            .on_press(move |s: &mut State, _: &mut Tx| s.pressed.push(i)))
    });
    let away = |e: El| e.key("group").live_offset(s.x.smooth(SPRING));
    let card = || el().absolute(30.0, 40.0).size(80.0, 50.0).radius(8.0).fill(grey(0.7));
    let list = |n| away(rows(n).absolute(20.0, 20.0).size(200.0, 20.0 * n as f32));
    match s.scene {
        "rows" => back.child(list(6)),
        "card" => back.child(away(card())),
        "tinted" => back.child(away(card().fill(grey(0.7 - 0.02 * s.n as f32)))),
        "clipped" => back.child(el().absolute(20.0, 20.0).size(200.0, 60.0).key("clip").clip_y().child(away(rows(6).absolute(0.0, 0.0).size(200.0, 120.0)))),
        "covered" => back.child(list(6)).child(el().absolute(60.0, 170.0).size(50.0, 30.0).fill(grey(0.3))),
        "beside" => back.child(list(6)).child(el().absolute(260.0, 100.0).size(50.0, 30.0).fill(grey(0.3))),
        "long" => back.child(list(200)),
        "snaps" => back.child(away(card()).motion_snaps()),
        "two" => back.child(list(3)).child(el().absolute(260.0, 40.0).size(80.0, 50.0).fill(grey(0.4)).key("other").live_offset(s.y.smooth(SPRING))),
        "over" => back.child(list(3)).child(el().absolute(60.0, 40.0).size(80.0, 50.0).fill(grey(0.4)).key("other").live_offset(s.y.smooth(SPRING))),
        "inside" => back.child(list(3).child(el().absolute(60.0, 10.0).size(80.0, 50.0).fill(grey(0.4)).key("other").live_offset(s.y.smooth(SPRING)))),
        "hover" => back.child(list(3)).child(el().absolute(260.0, 40.0).size(80.0, 50.0).fill(grey(0.4)).key("button").hover(grey(0.9)).on_press(|_: &mut State, _: &mut Tx| {})),
        // What comes in: over the rows, with something under it that only fades.
        way => {
            let back = back.child(rows(6).absolute(20.0, 20.0).size(200.0, 120.0));
            if !s.open { return back; }
            let panel = card().size(180.0, 90.0).shadow(6.0, 4.0, Color { a: 0.4, ..Color::BLACK }).child(text("a panel").font(TextStyle::new(13.0, 400.0)));
            let ease = |t: Transition| t.springs(SpringPair::new(SPRING, SPRING));
            match way {
                // One shape and nothing else.
                "square" => back.child(card().size(180.0, 90.0).radius(0.0).key("group").transition(ease(Transition::opacity()))),
                "round" => back.child(card().size(180.0, 90.0).key("group").transition(ease(Transition::opacity()))),
                "shaded" => back.child(card().size(180.0, 90.0).radius(0.0).gradient(grey(0.2), grey(0.9)).key("group").transition(ease(Transition::opacity()))),
                "cut" => back.child(el().absolute(60.0, 60.0).size(100.0, 200.0).key("clip").clip_y().child(card().absolute(-10.0, -10.0).size(180.0, 90.0).radius(0.0).key("group").transition(ease(Transition::opacity())))),
                "edged" => back.child(card().size(180.0, 90.0).radius(0.0).border(2.0, grey(0.9)).key("group").transition(ease(Transition::opacity()))),
                // Ways in and out the system can't play.
                "timed" => back.child(panel.key("group").transition(Transition::opacity()).transition_motion(Curve::tween(0.2, Easing::Linear), Curve::tween(0.2, Easing::Linear))),
                "blurs" => back.child(panel.key("group").transition(ease(Transition::blur_replace()))),
                "reveals" => back.child(panel.key("group").transition(ease(Transition::reveal(Edge::Top)))),
                "fades" => back.child(panel.key("group").transition(ease(Transition::opacity()))),
                "dialog" => back.child(panel.key("group").transition(ease(Transition::scale(0.96)))),
                // It rests elsewhere than its layout says, as something that was dragged.
                "nudged" => back.child(panel.key("group").offset(40.0, 0.0).transition(ease(Transition::scale(0.96)))),
                // Two under one fade: the window has them fade as one, over each other.
                "pair" => back.child(el().absolute(0.0, 0.0).w_full().h_full().key("around").transition(ease(Transition::opacity())).clip_soft(0.0)
                    .child(card().key("other").transition(ease(Transition::offset(0.0, 260.0)))).child(panel.key("group").transition(ease(Transition::offset(0.0, 260.0))))),
                "sheet" => back
                    .child(el().absolute(0.0, 0.0).w_full().h_full().key("scrim").fill(Color { a: 0.5, ..Color::BLACK }).transition(ease(Transition::opacity())))
                    // As in the kit: what only fades around it shows nothing itself.
                    .child(el().absolute(0.0, 0.0).w_full().h_full().key("around").transition(ease(Transition::opacity())).clip_soft(0.0).child(panel.key("group").transition(ease(Transition::offset(0.0, 260.0))))),
                // A drawer: from the side, and what is in it scrolls.
                "drawer" => back.child(el().absolute(0.0, 0.0).w_full().h_full().key("around").transition(ease(Transition::opacity())).clip_soft(0.0).child(
                    col().absolute(0.0, 0.0).size(200.0, 300.0).fill(grey(0.3)).key("group").transition(ease(Transition::offset(-200.0, 0.0)))
                        .child(text("a drawer").font(TextStyle::new(13.0, 400.0))).child(el().key("body").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec::default()).child(rows(30)))
                )),
                "framed" => back.child(el().absolute(0.0, 0.0).w_full().h_full().key("around").fill(grey(0.2)).transition(ease(Transition::opacity())).child(panel.key("group").transition(ease(Transition::offset(0.0, 260.0))))),
                _ => unreachable!(),
            }
        }
    }
}

fn new(scene: &'static str, scale: f32) -> Runtime<State> {
    TEST_OFFSET_SCOPES.with(|c| c.set(Some(OffsetScopes::Glide)));
    let mut rt = Runtime::new(State { open: false, x: Live::new([0.0, 0.0]), y: Live::new([0.0, 0.0]), scene, pressed: Vec::new(), n: 0 }, view, SIZE, Env::new(true, scale));
    rt.set_font_smoothing(FontSmoothing::On);
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    rt
}

fn picture(shows: Result<Shows, Home>) -> Result<Picture, Home> {
    shows.map(|shows| if let Shows::Picture(p) = shows { p } else { panic!("no picture: {shows:?}") })
}

/// Sends the group to `to`, on offer, and returns what the first frame says of it.
fn first(rt: &mut Runtime<State>, to: [f32; 2]) -> (NodeId, Result<Picture, Home>, bool) {
    rt.core_mut().paint.leaving.offered = true;
    rt.state.x.set(to);
    rt.frame(1.0 / 120.0);
    let m = moving(rt.core(), &[], 0.0);
    let (id, _, shows) = m.groups[0];
    (id, picture(shows), m.others || m.groups.len() > 1)
}

#[test]
fn a_group_can_go_with_its_first_frame_and_its_picture_stays_the_same_on_the_way() {
    for scene in ["rows", "card", "clipped", "beside"] { for scale in [1.0, 1.25, 2.0] {
        let mut rt = new(scene, scale);
        assert_eq!(moving(rt.core(), &[], 0.0).groups, [], "{scene}: at rest");
        let (id, shows, others) = first(&mut rt, [0.0, 90.0]);
        let picture = shows.unwrap_or_else(|why| panic!("{scene} at {scale}: {why:?}"));
        assert!(!others, "{scene}");
        rt.core_mut().paint.leaving.away = vec![(id, Mover::Offset)];
        let path = rt.core().scene.store().path(id, prop::OFFSET, 0.0).unwrap();
        let mut frames = 0;
        while rt.core().scene.store().is_animating(id, prop::OFFSET) {
            rt.frame(1.0 / 120.0);
            let now = rt.core().scene.store().now();
            let Ok(Shows::Picture(p)) = moving(rt.core(), &[(id, Mover::Offset, path)], now).groups[0].2 else { break };
            assert_eq!((p.sid, p.content, p.clip), (picture.sid, picture.content, picture.clip), "{scene} at {scale}, frame {frames}");
            frames += 1;
        }
        assert!(frames > 30, "{scene} at {scale}: {frames}");
        // What the picture holds covers the group, and no more than it.
        let [x0, y0, x1, y1] = picture.crop.map(|v| v as f32 / scale);
        let (w, h) = match scene { "card" => (80.0, 50.0), "clipped" => (200.0, 60.0), _ => (200.0, 120.0) };
        assert!(x1 - x0 <= w + 6.0 && y1 - y0 <= h + 6.0 && x1 > x0 && y1 > y0, "{scene} at {scale}: {:?}", picture.crop);
        if scene == "card" { assert!(x1 - x0 >= w && y1 - y0 >= h, "{:?}", picture.crop); }
    } }
}

#[test]
fn what_cannot_go_says_why() {
    let why = |scene, to| first(&mut new(scene, 1.0), to).1.unwrap_err();
    assert_eq!(why("covered", [0.0, 90.0]), Home::Covered);
    assert_eq!(why("long", [0.0, -3000.0]), Home::Unpainted);
    assert_eq!(why("snaps", [0.0, 90.0]), Home::Kind);
    // The pane is out of its way: the same group goes when it doesn't pass there.
    assert!(first(&mut new("covered", 1.0), [120.0, 0.0]).1.is_ok());
    assert!(first(&mut new("long", 1.0), [0.0, -200.0]).1.is_ok());
}

#[test]
fn a_button_that_lights_up_stays_where_it_is() {
    let mut rt = new("hover", 1.0);
    rt.pointer_move(300.0, 60.0);
    rt.frame(1.0 / 120.0);
    let (_, picture, others) = first(&mut rt, [0.0, 90.0]);
    assert!(picture.is_ok() && !others, "{picture:?} {others}");
}

#[test]
fn two_that_start_together_can_go_together_in_the_order_they_are_painted() {
    for scene in ["two", "over", "inside"] {
        let mut rt = new(scene, 1.0);
        rt.state.y.set([0.0, 60.0]);
        let (id, _, _) = first(&mut rt, [0.0, 90.0]);
        let m = moving(rt.core(), &[], 0.0);
        assert_eq!((m.groups.len(), m.others), (2, false), "{scene}");
        let sids: Vec<_> = m.groups.iter().map(|g| picture(g.2).map(|p| p.sid)).collect();
        // One lies over the other, and goes over it in its layer too. But one in the other is no group.
        if scene == "inside" { assert!(sids.iter().any(|s| s.is_err()), "{sids:?}"); continue; }
        assert!(sids[0].unwrap() < sids[1].unwrap(), "{scene}: {sids:?}");
        assert_eq!(m.groups[0].0, id);
        // One that starts later belongs with them, and can't go any more.
        let mut rt = new(scene, 1.0);
        let (id, _, _) = first(&mut rt, [0.0, 90.0]);
        rt.core_mut().paint.leaving.away = vec![(id, Mover::Offset)];
        let path = rt.core().scene.path(id, Mover::Offset, 0.0).unwrap();
        rt.state.y.set([0.0, 60.0]);
        rt.frame(1.0 / 120.0);
        let m = moving(rt.core(), &[(id, Mover::Offset, path)], 0.0);
        assert_eq!((m.groups.len(), m.others), (1, true), "{scene}");
    }
}

#[test]
fn a_change_of_what_it_shows_shows() {
    for scene in ["rows", "tinted"] {
        let mut rt = new(scene, 1.0);
        let (id, _, _) = first(&mut rt, [0.0, 90.0]);
        let path = rt.core().scene.path(id, Mover::Offset, 0.0).unwrap();
        rt.core_mut().paint.leaving.away = vec![(id, Mover::Offset)];
        let mut content = |n: usize| {
            rt.state.n = n;
            rt.invalidate();
            rt.frame(1.0 / 120.0);
            picture(moving(rt.core(), &[(id, Mover::Offset, path)], rt.core().scene.store().now()).groups[0].2).map(|p| p.content)
        };
        let [a, b, c] = [0, 0, 7].map(&mut content);
        assert!(a.is_ok() && a == b, "{scene}: nothing changed: {a:?} {b:?}");
        // It goes home, or its picture is another. What only takes another colour stays a group.
        assert!(c != b && (c.is_ok() || scene == "rows"), "{scene}: {b:?} {c:?}");
    }
}

#[test]
fn input_finds_a_group_where_it_was_and_leaves_no_trace() {
    for scene in ["rows", "clipped"] { for scale in [1.0, 1.5] {
        // The same group, simply put there.
        let there = |at: f32| { let mut rt = new(scene, scale); rt.state.x.snap([0.0, at]); for _ in 0..3 { rt.frame(1.0 / 60.0); } rt };
        let mut rt = new(scene, scale);
        let (id, _, _) = first(&mut rt, [0.0, 90.0]);
        for _ in 0..12 { rt.frame(1.0 / 120.0); }
        let before: Vec<_> = rt.core().paint.spatial.nodes().iter().map(|n| (n.offset.map(f32::to_bits), n.clip.map(f32::to_bits), n.meta)).collect();
        for at in [0.0, 13.0, 47.0, 88.0] {
            let still = there(at);
            let put = Vec2::new(0.0, at);
            let was = rt.core_mut().paint.spatial.put_group(id, put, scale).expect("it was elsewhere");
            let mut hits = 0;
            for y in 0..60 { for x in [30.0, 150.0, 260.0] {
                let y = 3.5 + 4.7 * y as f32;
                let (a, b) = (rt.element_at(x, y).map(|p| format!("{:?}", p.key)), still.element_at(x, y).map(|p| format!("{:?}", p.key)));
                assert_eq!(a, b, "{scene} at {scale}, group at {at}, looking at {x}, {y}");
                hits += usize::from(a.is_some_and(|k| k.contains('r')));
            } }
            assert!(hits > 5 || at > 20.0 && scene == "clipped", "{scene} at {at}: {hits}");
            rt.core_mut().paint.spatial.put_back(was, put, scale);
            let after: Vec<_> = rt.core().paint.spatial.nodes().iter().map(|n| (n.offset.map(f32::to_bits), n.clip.map(f32::to_bits), n.meta)).collect();
            assert_eq!(before, after);
        }
    } }
}

/// The same for what comes in: input finds it where it was in an app that paints it on its way itself.
#[test]
fn input_finds_what_comes_in_where_it_was() {
    for way in ["drawer", "sheet"] { for scale in [1.0, 1.5] {
        let look = |rt: &Runtime<State>| (0..40).flat_map(|y| (0..20).map(move |x| (9.5 + 19.7 * x as f32, 3.5 + 7.3 * y as f32))).map(|(x, y)| rt.element_at(x, y).map(|p| format!("{:?}", p.key))).collect::<Vec<_>>();
        let start = |offered: bool| {
            let mut rt = new(way, scale);
            rt.core_mut().paint.leaving.offered = offered;
            rt.update(|s, _| s.open = true);
            rt.frame(1.0 / 120.0);
            rt
        };
        // As it is painted today, some frames on the way.
        let mut plain = start(false);
        let seen: Vec<_> = (0..30).map(|_| { plain.frame(1.0 / 120.0); look(&plain) }).collect();
        assert!(seen[8] != seen[16], "{way}: it moves under the pointer");
        let mut rt = start(true);
        let all = all_of(&rt, &[], way);
        rt.core_mut().paint.leaving.away = all.iter().map(|g| (g.0, g.1)).collect();
        let (id, by, _) = *all.iter().find(|g| if let Shows::Picture(p) = g.2 { p.veil.is_some() } else { false }).expect("the panel");
        let places: Vec<_> = (0..30).map(|_| { rt.frame(1.0 / 120.0); rt.core().scene.pose(id, by).unwrap().offset }).collect();
        for at in [8, 12, 16, 24] {
            let was = rt.core_mut().paint.spatial.put_group(id, places[at], scale).expect("it was elsewhere");
            let found = look(&rt);
            let wrong = found.iter().zip(&seen[at]).filter(|(a, b)| a != b).count();
            assert!(wrong == 0, "{way} at {scale}, frame {at}: {wrong} of {} places", found.len());
            rt.core_mut().paint.spatial.put_back(was, places[at], scale);
        }
    } }
}

/// The window without the group, with the group's own picture laid over it where the group is, is the
/// window as it always was. The way Core Animation puts them together, in the colours they are stored in.
#[test]
fn window_and_group_together_are_the_whole_picture() {
    use crate::render::{DrawChunkRef, Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let Some(gpu) = Gpu::test_headless() else { return };
    for scene in ["rows", "card", "clipped", "beside"] { for scale in [1.0, 1.5, 2.0] { for at in [0.0, 24.0] {
        let mut rt = new(scene, scale);
        let (id, _, _) = first(&mut rt, [0.0, 40.0]);
        rt.core_mut().paint.leaving.away = vec![(id, Mover::Offset)];
        let path = rt.core().scene.store().path(id, prop::OFFSET, 0.0).unwrap();
        rt.state.x.snap([0.0, at]);
        for _ in 0..2 { rt.frame(1.0 / 120.0); }
        let end = path.end();
        let m = picture(moving(rt.core(), &[(id, Mover::Offset, path)], end).groups[0].2).unwrap_or_else(|why| panic!("{scene}: {why:?}"));
        let size = ((SIZE.0 * scale) as u32, (SIZE.1 * scale) as u32);
        let window = Offscreen::new(&gpu.device, size.0, size.1);
        let (w, h) = ((m.crop[2] - m.crop[0]) as u32, (m.crop[3] - m.crop[1]) as u32);
        let group = Offscreen::new(&gpu.device, w, h);
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        renderer.set_srgb_blend(true);
        let core = rt.core_mut();
        let instances = core.instances.clone();
        let nodes = core.paint.spatial.nodes().to_vec();
        let refs: Vec<_> = core.paint.spatial.draw_chunks().iter().map(|c| DrawChunkRef { chunk_id: c.chunk_id, revision: c.revision, spatial_id: c.spatial_id, instances: &instances[c.range.clone()] }).collect();
        renderer.prepare_chunks(&gpu.device, &gpu.queue, &mut core.text.atlas, &nodes, &refs, size);
        let mut shot = |left_out: Option<u16>, alone: bool| {
            renderer.leave_out(left_out);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            if alone { assert!(renderer.draw_group(&gpu.device, &mut enc, &group.view, m.sid, m.crop), "{scene}"); } else { renderer.draw(&mut enc, &window.view, [0.05, 0.05, 0.05, 1.0]); }
            let to = if alone { &group } else { &window };
            to.copy(&mut enc);
            renderer.submit(&gpu.queue, enc);
            to.read(&gpu.device)
        };
        let (whole, own, rest) = (shot(None, false), shot(None, true), shot(Some(m.sid), false));
        let o = nodes[usize::from(m.sid)].offset.map(|v| v.round() as i32);
        let (mut worst, mut there, mut gone) = (0u8, 0usize, 0usize);
        for y in 0..size.1 as i32 { for x in 0..size.0 as i32 {
            let i = (y as usize * size.0 as usize + x as usize) * 4;
            let (gx, gy) = (x - o[0] - m.crop[0], y - o[1] - m.crop[1]);
            let inside = gx >= 0 && gy >= 0 && gx < w as i32 && gy < h as i32 && x as f32 >= m.clip[0] && y as f32 >= m.clip[1] && (x as f32) < m.clip[2] && (y as f32) < m.clip[3];
            for c in 0..3 {
                let g = if inside { let j = (gy as usize * w as usize + gx as usize) * 4; (f32::from(own[j + c]), f32::from(own[j + 3]) / 255.0) } else { (0.0, 0.0) };
                there += usize::from(g.1 > 0.0);
                let laid = g.0 + f32::from(rest[i + c]) * (1.0 - g.1);
                worst = worst.max((laid - f32::from(whole[i + c])).abs().round() as u8);
                gone += usize::from(whole[i + c] != rest[i + c]);
            }
        } }
        assert!(there > 300 && gone > 300, "{scene} at {scale}: there is a group, and the window lacks it: {there} {gone}");
        assert!(worst <= 2, "{scene} at {scale}, group at {at}: a channel is off by {worst} of 255");
    } } }
}

/// The groups of a frame, each drawn by itself, and the window without them.
fn drawn(rt: &mut Runtime<State>, gpu: &crate::render::Gpu, scale: f32, all: &[Picture]) -> (Vec<u8>, Vec<Vec<u8>>) {
    use crate::render::{DrawChunkRef, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let size = ((SIZE.0 * scale) as u32, (SIZE.1 * scale) as u32);
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    renderer.set_srgb_blend(true);
    let core = rt.core_mut();
    let instances = core.instances.clone();
    let nodes = core.paint.spatial.nodes().to_vec();
    let refs: Vec<_> = core.paint.spatial.draw_chunks().iter().map(|c| DrawChunkRef { chunk_id: c.chunk_id, revision: c.revision, spatial_id: c.spatial_id, instances: &instances[c.range.clone()] }).collect();
    if refs.is_empty() { renderer.prepare(&gpu.device, &gpu.queue, &mut core.text.atlas, &instances, size); } else { renderer.prepare_chunks(&gpu.device, &gpu.queue, &mut core.text.atlas, &nodes, &refs, size); }
    let window = Offscreen::new(&gpu.device, size.0, size.1);
    renderer.leave_out(all.iter().map(|m| m.sid));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    renderer.draw(&mut enc, &window.view, [0.05, 0.05, 0.05, 1.0]);
    window.copy(&mut enc);
    renderer.submit(&gpu.queue, enc);
    let window = window.read(&gpu.device);
    let own = all.iter().map(|m| {
        let group = Offscreen::new(&gpu.device, (m.crop[2] - m.crop[0]) as u32, (m.crop[3] - m.crop[1]) as u32);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(renderer.draw_group(&gpu.device, &mut enc, &group.view, m.sid, m.crop));
        group.copy(&mut enc);
        renderer.submit(&gpu.queue, enc);
        group.read(&gpu.device)
    }).collect();
    (window, own)
}

/// What each group shows, all of which could go now.
fn all_of(rt: &Runtime<State>, away: &[(NodeId, Mover, Path)], what: &str) -> Vec<(NodeId, Mover, Shows)> {
    let m = moving(rt.core(), away, rt.core().scene.store().now());
    assert!(!m.others, "{what}");
    m.groups.into_iter().map(|(id, by, shows)| (id, by, shows.unwrap_or_else(|why| panic!("{what}: {why:?}")))).collect()
}

fn pictures(all: &[(NodeId, Mover, Shows)]) -> Vec<Picture> { all.iter().filter_map(|g| if let Shows::Picture(p) = g.2 { Some(p) } else { None }).collect() }

/// The window and the groups over it, each at rest, as Core Animation puts them together.
fn laid(window: &[u8], own: &[Vec<u8>], all: &[Picture], (w, h): (i32, i32), i: usize) -> f32 {
    let (x, y, c) = ((i / 4) as i32 % w, (i / 4) as i32 / w, i % 4);
    debug_assert!(y < h);
    all.iter().zip(own).fold(f32::from(window[i]), |under, (m, own)| {
        // Of one colour it takes a corner, for all of it.
        let (x, y) = match m.plain {
            Some(area) if x < area[0] || x >= area[2] || y < area[1] || y >= area[3] => return under,
            Some(area) => (area[0], area[1]),
            None => (x, y),
        };
        if x < m.crop[0] || x >= m.crop[2] || y < m.crop[1] || y >= m.crop[3] { return under; }
        let j = ((y - m.crop[1]) * (m.crop[2] - m.crop[0]) + x - m.crop[0]) as usize * 4;
        f32::from(own[j + c]) + under * (1.0 - f32::from(own[j + 3]) / 255.0)
    })
}

/// What comes in or goes out goes all at once, and what each shows is a picture of it as it rests. Laid
/// over the window without them, they are the window as it is when they rest in it.
#[test]
fn what_comes_and_goes_is_painted_as_it_rests_and_stays_so_on_its_way() {
    use crate::render::Gpu;
    let Some(gpu) = Gpu::test_headless() else { return };
    for way in ["fades", "square", "shaded", "edged", "cut", "dialog", "sheet", "drawer"] { for scale in [1.0, 1.5, 2.0] { for goes_out in [false, true] {
        let what = format!("{way} at {scale}, {}", if goes_out { "out" } else { "in" });
        let settle = |rt: &mut Runtime<State>| for _ in 0..240 { rt.frame(1.0 / 120.0); };
        // The window with them there for good. What scrolls is somewhere on the way.
        let open = || {
            let mut rt = new(way, scale);
            rt.update(|s, _| s.open = true);
            settle(&mut rt);
            if goes_out { rt.wheel(100.0, 150.0, -47.0); settle(&mut rt); }
            rt
        };
        let (whole, _) = drawn(&mut open(), &gpu, scale, &[]);
        let mut rt = if goes_out { open() } else { new(way, scale) };
        rt.core_mut().paint.leaving.offered = true;
        rt.update(move |s, _| s.open = !goes_out);
        rt.frame(1.0 / 120.0);
        let first = all_of(&rt, &[], &what);
        assert!(first.iter().all(|g| g.1 == Mover::Presence), "{what}");
        let veils: Vec<_> = first.iter().filter(|g| g.2 == Shows::Veil).map(|g| g.0).collect();
        let was = pictures(&first);
        assert_eq!((was.len(), veils.len()), match way { "sheet" => (2, usize::from(!goes_out)), "drawer" => (1, usize::from(!goes_out)), _ => (1, 0) }, "{what}: on the way out all of it fades as one");
        assert_eq!(was.last().unwrap().veil, veils.first().copied(), "{what}: what is in it is under it");
        assert!(way != "sheet" || was[0].veil.is_none(), "the scrim isn't");
        rt.core_mut().paint.leaving.away = first.iter().map(|g| (g.0, g.1)).collect();
        let away: Vec<_> = first.iter().map(|g| (g.0, g.1, rt.core().scene.path(g.0, g.1, 0.0).unwrap())).collect();
        // Halfway: the same pictures, and the poses the scene has.
        let mut now = was.clone();
        for frame in 0..12 {
            rt.frame(1.0 / 120.0);
            now = pictures(&all_of(&rt, &away, &what));
            let same = |p: &Picture| (p.sid, p.content, p.clip, p.veil);
            assert_eq!(now.iter().map(same).collect::<Vec<_>>(), was.iter().map(same).collect::<Vec<_>>(), "{what}, frame {frame}");
        }
        for (id, by, _) in &away {
            let pose = rt.core().scene.pose(*id, *by).unwrap();
            assert!(!pose.close(&Pose::REST) && pose.opacity > 0.05, "{what}: still on its way: {pose:?}");
        }
        let (window, own) = drawn(&mut rt, &gpu, scale, &now);
        // The shade is one colour, and nothing else is.
        for (k, (p, own)) in now.iter().zip(&own).enumerate() {
            assert_eq!(p.plain.is_some(), (way == "sheet" && k == 0) || way == "square" || way == "cut", "{what}: {p:?}");
            if p.plain.is_none() { continue; }
            assert!(own.chunks(4).all(|px| px == &own[..4]), "{what}: not one colour");
        }
        // The window doesn't have them.
        let (empty, _) = drawn(&mut new(way, scale), &gpu, scale, &[]);
        assert!(window.iter().zip(&empty).all(|(a, b)| a.abs_diff(*b) <= 1), "{what}: the window has something of them");
        let size = ((SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32);
        let (mut worst, mut changed) = (0, 0);
        for i in (0..whole.len()).filter(|i| i % 4 != 3) {
            worst = worst.max((laid(&window, &own, &now, size, i) - f32::from(whole[i])).abs().round() as i32);
            changed += usize::from(whole[i].abs_diff(window[i]) > 8);
        }
        assert!(changed as f32 > 2.0 * 180.0 * 90.0 * scale * scale, "{what}: {changed}");
        assert!(worst <= 3, "{what}: off by {worst} of 255");
    } } }
}

/// Something that shows itself and fades another that moves in it can't be taken apart, nor can two that
/// fade as one. And what rests elsewhere than its layout says would be shown where that has it.
#[test]
fn what_cannot_be_taken_apart_stays_with_the_window() {
    for way in ["framed", "pair", "nudged"] {
        let mut rt = new(way, 1.0);
        rt.core_mut().paint.leaving.offered = true;
        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 120.0);
        let m = moving(rt.core(), &[], 0.0);
        assert!(m.others || m.groups.iter().any(|g| g.2.is_err()), "{way}: {m:?}");
    }
}

/// Only what is one colour all over is shown from a few pixels of it.
#[test]
fn only_a_plain_rectangle_is_taken_for_one_colour() {
    for (way, plain) in [("square", true), ("round", false), ("edged", false), ("shaded", false)] {
        let mut rt = new(way, 1.0);
        rt.core_mut().paint.leaving.offered = true;
        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 120.0);
        let all = pictures(&all_of(&rt, &[], way));
        assert_eq!(all.iter().map(|p| p.plain.is_some()).collect::<Vec<_>>(), [plain], "{way}");
    }
}

/// One that couldn't go isn't painted for it again while it is there, for that takes a second paint.
#[test]
fn one_that_could_not_go_is_not_tried_again_before_it_comes_anew() {
    let mut rt = new("dialog", 1.0);
    let mut turn = |open: bool, unfit: bool| {
        rt.core_mut().paint.leaving.offered = true;
        rt.update(move |s, _| s.open = open);
        rt.frame(1.0 / 120.0);
        let taken: Vec<_> = rt.core().paint.leaving.taken.iter().map(|t| t.id).collect();
        if unfit { rt.core_mut().paint.leaving.unfit = taken.clone(); }
        for _ in 0..240 { rt.frame(1.0 / 120.0); }
        taken.len()
    };
    assert_eq!([turn(true, true), turn(false, false), turn(true, false), turn(false, false)], [1, 0, 1, 1]);
    // One that can't be drawn when it comes to it gets three tries.
    let mut rt = new("dialog", 1.0);
    let tries: Vec<_> = (0..10).map(|k| {
        rt.core_mut().paint.leaving.offered = true;
        rt.update(move |s, _| s.open = k % 2 == 0);
        rt.frame(1.0 / 120.0);
        let taken: Vec<_> = rt.core().paint.leaving.taken.iter().map(|t| t.id).collect();
        for id in &taken { rt.core_mut().paint.leaving.refuse(*id); }
        for _ in 0..240 { rt.frame(1.0 / 120.0); }
        taken.len()
    }).collect();
    assert_eq!(tries, [1, 1, 1, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn a_group_nobody_takes_is_painted_on_its_way_as_ever() {
    for way in ["fades", "dialog", "sheet", "drawer"] {
        let run = |offered: bool| {
            let mut rt = new(way, 1.0);
            rt.update(|s, _| s.open = true);
            (0..20).map(|_| {
                rt.core_mut().paint.leaving.offered = offered;
                rt.frame(1.0 / 120.0);
                if !rt.core().paint.leaving.finished.is_empty() {
                    // The window keeps it after all.
                    rt.core_mut().paint.leaving = Default::default();
                    rune_runtime::runtime::hooks::paint::build(rt.core_mut());
                }
                rt.core().instances.iter().map(|q| (q.rect.map(f32::to_bits), q.fill.map(f32::to_bits))).collect::<Vec<_>>()
            }).collect::<Vec<_>>()
        };
        assert_eq!(run(true), run(false), "{way}");
    }
}

/// What the system can't play is painted on its way from its first frame, whether it was offered or not.
#[test]
fn what_the_system_cannot_play_is_never_painted_as_if_it_were_there() {
    for way in ["timed", "blurs", "reveals"] { for goes_out in [false, true] {
        let run = |offered: bool| {
            let mut rt = new(way, 1.0);
            if goes_out { rt.update(|s, _| s.open = true); for _ in 0..240 { rt.frame(1.0 / 120.0); } }
            rt.core_mut().paint.leaving.offered = offered;
            rt.update(move |s, _| s.open = !goes_out);
            rt.frame(1.0 / 120.0);
            assert!(rt.core().paint.leaving.taken.is_empty(), "{way}, out {goes_out}: it isn't tried");
            rt.core().instances.iter().map(|q| (q.rect.map(f32::to_bits), q.fill.map(f32::to_bits))).collect::<Vec<_>>()
        };
        assert_eq!(run(true), run(false), "{way}, out {goes_out}");
    } }
}
