//! Which moving group the window may give away, what its picture is, and input at an earlier time.

#![forbid(unsafe_code)]

use rune_motion::{Mover, NodeId, Pose, SpringPair, Transition, Vec2, prop};
use rune_present::away::Home;
use rune_runtime::runtime::paint::spatial::{OffsetScopes, rigid::TEST_OFFSET_SCOPES};
use rune_runtime::runtime::paint::leaving::Picture;
use rune_runtime_paint::runtime::paint::leaving::moving;

use crate::{Color, Cx, El, Env, FontSmoothing, Live, Runtime, Spring, TextStyle, Tx, col, el, text};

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
        "clipped" => back.child(el().absolute(20.0, 20.0).size(200.0, 60.0).key("clip").clip_y().child(away(rows(6).absolute(0.0, 0.0).size(200.0, 120.0)))),
        "covered" => back.child(list(6)).child(el().absolute(60.0, 170.0).size(50.0, 30.0).fill(grey(0.3))),
        "beside" => back.child(list(6)).child(el().absolute(260.0, 100.0).size(50.0, 30.0).fill(grey(0.3))),
        "long" => back.child(list(200)),
        "snaps" => back.child(away(card()).motion_snaps()),
        "two" => back.child(list(3)).child(el().absolute(260.0, 40.0).size(80.0, 50.0).fill(grey(0.4)).key("other").live_offset(s.y.smooth(SPRING))),
        "hover" => back.child(list(3)).child(el().absolute(260.0, 40.0).size(80.0, 50.0).fill(grey(0.4)).key("button").hover(grey(0.9)).on_press(|_: &mut State, _: &mut Tx| {})),
        // What comes in: over the rows, with something under it that only fades.
        way => {
            let back = back.child(rows(6).absolute(20.0, 20.0).size(200.0, 120.0));
            if !s.open { return back; }
            let panel = card().size(180.0, 90.0).shadow(6.0, 4.0, Color { a: 0.4, ..Color::BLACK }).child(text("a panel").font(TextStyle::new(13.0, 400.0)));
            let ease = |t: Transition| t.springs(SpringPair::new(SPRING, SPRING));
            match way {
                "fades" => back.child(panel.key("group").transition(ease(Transition::opacity()))),
                "dialog" => back.child(panel.key("group").transition(ease(Transition::scale(0.96)))),
                "sheet" => back
                    .child(el().absolute(0.0, 0.0).w_full().h_full().key("scrim").fill(Color { a: 0.5, ..Color::BLACK }).transition(ease(Transition::opacity())))
                    .child(el().absolute(0.0, 0.0).w_full().h_full().key("around").transition(Transition::none()).clip_soft(0.0).child(panel.key("group").transition(ease(Transition::offset(0.0, 260.0))))),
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

/// Sends the group to `to`, on offer, and returns what the first frame says of it.
fn first(rt: &mut Runtime<State>, to: [f32; 2]) -> (NodeId, Result<Picture, Home>, bool) {
    rt.core_mut().paint.leaving.offered = true;
    rt.state.x.set(to);
    rt.frame(1.0 / 120.0);
    let m = moving(rt.core(), None, 0.0);
    let (id, _, picture) = m.group.expect("a group moves");
    (id, picture, m.others)
}

#[test]
fn a_group_can_go_with_its_first_frame_and_its_picture_stays_the_same_on_the_way() {
    for scene in ["rows", "card", "clipped", "beside"] { for scale in [1.0, 1.25, 2.0] {
        let mut rt = new(scene, scale);
        assert_eq!(moving(rt.core(), None, 0.0).group, None, "{scene}: at rest");
        let (id, picture, others) = first(&mut rt, [0.0, 90.0]);
        let picture = picture.unwrap_or_else(|why| panic!("{scene} at {scale}: {why:?}"));
        assert!(!others, "{scene}");
        rt.core_mut().paint.leaving.id = Some((id, Mover::Offset));
        let path = rt.core().scene.store().path(id, prop::OFFSET, 0.0).unwrap();
        let mut frames = 0;
        while rt.core().scene.store().is_animating(id, prop::OFFSET) {
            rt.frame(1.0 / 120.0);
            let now = rt.core().scene.store().now();
            let Some((_, _, Ok(p))) = moving(rt.core(), Some((id, Mover::Offset, &path)), now).group else { break };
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
fn another_motion_counts_only_when_it_moves_something() {
    let mut rt = new("two", 1.0);
    rt.state.y.set([0.0, 60.0]);
    assert!(first(&mut rt, [0.0, 90.0]).2, "another box moves");
    let mut rt = new("hover", 1.0);
    rt.pointer_move(300.0, 60.0);
    rt.frame(1.0 / 120.0);
    let (_, picture, others) = first(&mut rt, [0.0, 90.0]);
    assert!(picture.is_ok() && !others, "a button that lights up stays where it is: {picture:?} {others}");
}

#[test]
fn a_change_of_what_it_shows_shows() {
    let mut rt = new("rows", 1.0);
    let (id, picture, _) = first(&mut rt, [0.0, 90.0]);
    rt.core_mut().paint.leaving.id = Some((id, Mover::Offset));
    rt.state.n = 7;
    rt.invalidate();
    rt.frame(1.0 / 120.0);
    let now = moving(rt.core(), None, 0.0).group.unwrap().2;
    assert!(now.is_err() || now != picture, "it goes home, or its picture is another: {now:?}");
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

/// The window without the group, with the group's own picture laid over it where the group is, is the
/// window as it always was. The way Core Animation puts them together, in the colours they are stored in.
#[test]
fn window_and_group_together_are_the_whole_picture() {
    use crate::render::{DrawChunkRef, Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    let Some(gpu) = Gpu::test_headless() else { return };
    for scene in ["rows", "card", "clipped", "beside"] { for scale in [1.0, 1.5, 2.0] { for at in [0.0, 24.0] {
        let mut rt = new(scene, scale);
        let (id, _, _) = first(&mut rt, [0.0, 40.0]);
        rt.core_mut().paint.leaving.id = Some((id, Mover::Offset));
        let path = rt.core().scene.store().path(id, prop::OFFSET, 0.0).unwrap();
        rt.state.x.snap([0.0, at]);
        for _ in 0..2 { rt.frame(1.0 / 120.0); }
        let end = path.end();
        let m = moving(rt.core(), Some((id, Mover::Offset, &path)), end).group.unwrap().2.unwrap_or_else(|why| panic!("{scene}: {why:?}"));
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

/// The group of a frame, drawn by itself, and the window without it.
fn drawn(rt: &mut Runtime<State>, gpu: &crate::render::Gpu, scale: f32, m: Option<&Picture>) -> (Vec<u8>, Option<Vec<u8>>) {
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
    renderer.leave_out(m.map(|m| m.sid));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    renderer.draw(&mut enc, &window.view, [0.05, 0.05, 0.05, 1.0]);
    window.copy(&mut enc);
    renderer.submit(&gpu.queue, enc);
    let window = window.read(&gpu.device);
    let own = m.map(|m| {
        let group = Offscreen::new(&gpu.device, (m.crop[2] - m.crop[0]) as u32, (m.crop[3] - m.crop[1]) as u32);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(renderer.draw_group(&gpu.device, &mut enc, &group.view, m.sid, m.crop));
        group.copy(&mut enc);
        renderer.submit(&gpu.queue, enc);
        group.read(&gpu.device)
    });
    (window, own)
}

#[test]
fn what_comes_in_is_painted_as_it_will_rest_and_stays_so_on_its_way() {
    use crate::render::Gpu;
    let Some(gpu) = Gpu::test_headless() else { return };
    for way in ["fades", "dialog", "sheet"] { for scale in [1.0, 2.0] {
        let mut rt = new(way, scale);
        rt.core_mut().paint.leaving.offered = true;
        rt.update(|s, _| s.open = true);
        rt.frame(1.0 / 120.0);
        let m = moving(rt.core(), None, 0.0);
        let (id, by, picture) = m.group.expect("something comes in");
        let picture = picture.unwrap_or_else(|why| panic!("{way} at {scale}: {why:?}"));
        assert_eq!((by, m.others), (Mover::Presence, false), "{way}");
        rt.core_mut().paint.leaving.id = Some((id, by));
        let path = rt.core().scene.path(id, by, 0.0).unwrap();
        // Halfway: the same picture, and the pose the scene has.
        for frame in 0..12 {
            rt.frame(1.0 / 120.0);
            let now = rt.core().scene.store().now();
            let p = moving(rt.core(), Some((id, by, &path)), now).group.unwrap().2.unwrap_or_else(|why| panic!("{way} at {scale}, frame {frame}: {why:?}"));
            assert_eq!((p.sid, p.content, p.clip), (picture.sid, picture.content, picture.clip), "{way} at {scale}, frame {frame}");
        }
        let pose = rt.core().scene.pose(id, by).unwrap();
        assert!(!pose.close(&Pose::REST) && pose.opacity > 0.05, "{way}: still on its way: {pose:?}");
        let m = moving(rt.core(), Some((id, by, &path)), rt.core().scene.store().now()).group.unwrap().2.unwrap();
        let (window, own) = drawn(&mut rt, &gpu, scale, Some(&m));
        let own = own.unwrap();
        // The same window with it there for good, and one where it never came.
        let mut there = new(way, scale);
        there.update(|s, _| s.open = true);
        for _ in 0..240 { there.frame(1.0 / 120.0); }
        let (whole, _) = drawn(&mut there, &gpu, scale, None);
        let (w, h, gw) = ((SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32, m.crop[2] - m.crop[0]);
        let (mut worst, mut covered) = (0, 0);
        for y in m.crop[1].max(0)..m.crop[3].min(h) { for x in m.crop[0].max(0)..m.crop[2].min(w) {
            let j = ((y - m.crop[1]) * gw + x - m.crop[0]) as usize * 4;
            // Under a shadow the window lies through, and what fades beside it is on its way too.
            if own[j + 3] < 255 { continue; }
            covered += 1;
            let i = (y * w + x) as usize * 4;
            for c in 0..3 { worst = worst.max(own[j + c].abs_diff(whole[i + c])); }
        } }
        assert!(covered as f32 > 0.8 * 180.0 * 90.0 * scale * scale, "{way} at {scale}: {covered}");
        assert!(worst <= 2, "{way} at {scale}: off by {worst} of 255");
        // The window doesn't have it.
        let mut none = new(way, scale);
        let (empty, _) = drawn(&mut none, &gpu, scale, None);
        if way != "sheet" { assert!(window.iter().zip(&empty).all(|(a, b)| a.abs_diff(*b) <= 1), "{way}: the window has something of it"); }
    } }
}

#[test]
fn a_group_nobody_takes_is_painted_on_its_way_as_ever() {
    for way in ["fades", "dialog", "sheet"] {
        let run = |offered: bool| {
            let mut rt = new(way, 1.0);
            rt.update(|s, _| s.open = true);
            (0..20).map(|_| {
                rt.core_mut().paint.leaving.offered = offered;
                rt.frame(1.0 / 120.0);
                if rt.core().paint.leaving.finished.is_some() {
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
