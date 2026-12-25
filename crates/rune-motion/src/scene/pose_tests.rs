use crate::path::Pose;
use crate::prelude::*;
use crate::{Mount, Mover, NodeSpec, Scene, SpringPair};

const N: NodeId = NodeId(7);
const SPRING: Spring = Spring::new(0.4, 0.0);

const DT: f64 = 1.0 / 120.0;

fn scene(t: Transition) -> Scene {
    let mut s = Scene::new();
    s.insert(NodeId(1), NodeSpec::new(Rect::new(0.0, 0.0, 800.0, 600.0)), Mount::Initial);
    s.frame_at(0.0);
    s.insert(N, NodeSpec::new(Rect::new(100.0, 80.0, 320.0, 200.0)).transition(t.springs(SpringPair::new(SPRING, SPRING))), Mount::Animated);
    s
}
fn step(s: &mut Scene) { let t = s.store().now() + DT; s.frame_at(t); }

/// What the scene shows of it, against where it rests.
fn shown(s: &Scene) -> Pose {
    let p = s.presented(N).expect("it is there");
    Pose { offset: Vec2::new(p.rect.x - 100.0, p.rect.y - 80.0), opacity: p.opacity, scale: p.transform.scale.x }
}

fn same(a: Pose, b: Pose) -> bool {
    (a.offset.x - b.offset.x).abs() < 0.51 && (a.offset.y - b.offset.y).abs() < 0.51 && (a.opacity - b.opacity).abs() < 1e-5 && (a.scale - b.scale).abs() < 1e-5
}

#[test]
fn a_path_has_what_the_scene_shows_of_every_way_in_and_out() {
    let ways = [Transition::opacity(), Transition::scale(0.96), Transition::offset(0.0, 220.0), Transition::move_edge(Edge::Bottom), Transition::push(Edge::Trailing), Transition::offset(40.0, 0.0).fade_last(0.3)];
    for (k, way) in ways.into_iter().enumerate() { for turns in [false, true] {
        let mut s = scene(way);
        let mut path = s.path(N, Mover::Presence, 0.0).expect("it comes in");
        for frame in 0..200 {
            // Sent out again, halfway or when it has come in.
            if frame == if turns { 9 } else { 120 } { s.remove(N); path = s.path(N, Mover::Presence, 0.0).expect("it goes out"); }
            step(&mut s);
            if !s.contains(N) { break; }
            let (now, there) = (shown(&s), path.pose(s.store().now()));
            assert!(same(now, there), "way {k}, turned {turns}, frame {frame}: shown {now:?}, path {there:?}");
        }
        assert!(!s.contains(N), "way {k}: it is gone");
        assert!(path.rest().opacity < 1e-3, "way {k}: {:?}", path.rest());
    } }
}

#[test]
fn a_scene_that_follows_is_where_the_path_is_however_long_it_stood_still() {
    for late in [0.004, 0.15, 0.9] {
        let mut s = scene(Transition::scale(0.96));
        let path = s.path(N, Mover::Presence, 50.0).unwrap();
        step(&mut s);
        // The scene's clock stood still for `late`; the path's didn't.
        assert!(s.follow(N, Mover::Presence, &path, 50.0 + late));
        step(&mut s);
        let (now, there) = (shown(&s), path.pose(s.store().now() + 50.0 + late));
        assert!(same(now, there), "{late}: shown {now:?}, path {there:?}");
    }
}

#[test]
fn what_a_path_cannot_say_has_none() {
    assert_eq!(scene(Transition::blur_replace()).path(N, Mover::Presence, 0.0), Err(crate::NoPath::Looks));
    assert_eq!(scene(Transition::reveal(Edge::Top)).path(N, Mover::Presence, 0.0), Err(crate::NoPath::Looks));
    let mut s = scene(Transition::opacity());
    for _ in 0..200 { step(&mut s); }
    assert_eq!(s.path(N, Mover::Presence, 0.0), Err(crate::NoPath::Still));
    assert_eq!(s.arrived(N, Mover::Presence).map(|p| p.rest()), Some(Pose::REST));
}

#[test]
fn a_turn_keeps_its_place_and_speed_however_late_it_is_made() {
    // One that goes out another way than it came in keeps its place, and the speed the scene gives it.
    for way in [Transition::scale(0.96), Transition::offset(0.0, 220.0), Transition::move_edge(Edge::Bottom)] {
        for (first, late) in [(3, 0.0), (9, 0.0), (9, 0.05), (9, 0.4), (60, 0.15)] {
            // It comes in; after some frames the app sends it out, and the screen hears of it `late`.
            let mut s = scene(way);
            let shown = s.path(N, Mover::Presence, 0.0).unwrap();
            for _ in 0..first { step(&mut s); }
            let before = s.path(N, Mover::Presence, 0.0).unwrap_or(shown);
            s.remove(N);
            step(&mut s);
            let next = s.path(N, Mover::Presence, 0.0).expect("it goes out");
            let at = s.store().now() + late;
            let turned = shown.turned(&next, &before, at);
            let (a, b) = (shown.pose(at), turned.pose(at));
            assert!(a.close(&b), "{first} frames, {late} late: {a:?} and {b:?}");
            let speed = |p: &crate::Path, from: f64| { let (a, b) = (p.pose(from), p.pose(from + 1e-3)); [(b.offset.x - a.offset.x) * 1e3, (b.offset.y - a.offset.y) * 1e3, (b.scale - a.scale) * 1e3] };
            let (a, b) = (speed(&shown, at - 1e-3), speed(&turned, at));
            assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 60.0), "{first} frames, {late} late: speed {a:?} and {b:?}");
            assert!(!turned.arrives() && turned.rest().opacity < 1e-3);
        }
    }
}

#[test]
fn what_has_come_in_is_still_there_after_the_scene_gives_memory_back() {
    let mut s = scene(Transition::opacity());
    for _ in 0..200 { step(&mut s); }
    s.shrink_to_live();
    assert_eq!(s.pose(N, Mover::Presence), Some(Pose::REST));
    s.unmount(N);
    assert_eq!((s.pose(N, Mover::Presence), s.pose(N, Mover::Offset)), (None, None));
}

#[test]
fn a_scene_that_does_not_follow_keeps_its_own_way() {
    let mut s = scene(Transition::scale(0.96));
    let path = s.path(N, Mover::Presence, 0.0).unwrap();
    for _ in 0..9 { step(&mut s); }
    // Sent out meanwhile, which the path knows nothing of.
    s.remove(N);
    let own = s.path(N, Mover::Presence, 0.0).unwrap();
    assert!(!s.follow(N, Mover::Presence, &path, 0.0));
    assert_eq!(s.path(N, Mover::Presence, 0.0).unwrap(), own);
}

#[test]
fn what_is_sent_back_and_forth_with_hardly_anything_of_it_to_be_seen_stays_on_its_way() {
    for way in [Transition::offset(0.0, 180.0), Transition::scale(0.96), Transition::move_edge(Edge::Bottom)] { for first in [0.0, 0.25, 0.45, 0.6] {
        let s = scene(way);
        let entrance = s.path(N, Mover::Presence, 0.0).unwrap();
        // It goes out, and at once, or when little or next to nothing of it is left, in, out and in again.
        let mut path = entrance.goes(false, entrance.end() + 1.0);
        let mut at = path.start() + first;
        for (k, there) in [true, false, true, false, true].into_iter().enumerate() {
            let next = path.goes(there, at);
            let (a, b) = (path.pose(at), next.pose(at));
            assert!(a.close(&b), "{first}, turn {k}: from {a:?} to {b:?}");
            // As fast as before, in points and in size.
            let speed = |p: &crate::Path, from: f64| { let (a, b) = (p.pose(from), p.pose(from + 2e-4)); [b.offset.x - a.offset.x, b.offset.y - a.offset.y, 100.0 * (b.scale - a.scale)].map(|v| v * 5e3) };
            let (was, is) = (speed(&path, at - 2e-4), speed(&next, at));
            assert!(was.iter().zip(&is).all(|(a, b)| (a - b).abs() < 25.0 + 0.1 * a.abs()), "{first}, turn {k}: speed {was:?} and {is:?}");
            assert!(there || next.rest().opacity == 0.0, "{first}, turn {k}: a trace of it stays: {:?}", next.rest());
            // Never beyond where it is absent, nor far past where it rests.
            let far = |p: &Pose| p.offset.y > entrance.pose(entrance.start()).offset.y * 1.02 + 0.5 || p.offset.y < -20.0 || !(0.9..1.05).contains(&p.scale);
            if let Some(p) = next.poses(at).find(far) { panic!("{first}, turn {k} at {at}: goes by {p:?}"); }
            path = next;
            at += 0.012;
        }
        assert!(path.rest().close(&Pose::REST), "{first}: {:?}", path.rest());
    } }
}

#[test]
fn what_turns_again_and_again_goes_on_from_where_it_is_as_fast_as_it_is() {
    // Also when it comes in another way than it goes out.
    let ways = [
        Transition::offset(0.0, 180.0), Transition::scale(0.96), Transition::opacity(), Transition::asymmetric(Transition::offset(-180.0, 0.0), Transition::offset(0.0, 180.0)),
        Transition::asymmetric(Transition::move_edge(Edge::Bottom), Transition::opacity()), Transition::offset(40.0, 0.0).fade_last(0.3),
    ];
    for (n, way) in ways.into_iter().enumerate() { for gaps in [[1, 1, 1, 1], [2, 5, 1, 3], [14, 2, 2, 9], [30, 1, 40, 1], [58, 2, 57, 3]] {
        let mut s = scene(way);
        let mut shown = s.path(N, Mover::Presence, 0.0).unwrap();
        for (k, gap) in gaps.into_iter().enumerate() {
            for _ in 0..gap { step(&mut s); }
            let before = s.path(N, Mover::Presence, 0.0).unwrap_or(shown);
            let there = k % 2 == 1;
            if there { let spec = NodeSpec::new(Rect::new(100.0, 80.0, 320.0, 200.0)).transition(way.springs(SpringPair::new(SPRING, SPRING))); s.insert(N, spec, Mount::Animated); } else { s.remove(N); }
            step(&mut s);
            // Too faint to have a way out.
            let Ok(next) = s.path(N, Mover::Presence, 0.0) else { break };
            let at = s.store().now();
            let turned = shown.turned(&next, &before, at);
            let what = format!("way {n}, gaps {gaps:?}, turn {k}");
            let (a, b) = (shown.pose(at), turned.pose(at));
            assert!(a.close(&b), "{what}: from {a:?} to {b:?}");
            let speed = |p: &crate::Path, from: f64| { let (a, b) = (p.pose(from), p.pose(from + 2e-4)); [b.offset.x - a.offset.x, b.offset.y - a.offset.y, 100.0 * (b.scale - a.scale)].map(|v| v * 5e3) };
            let (was, is) = (speed(&shown, at - 2e-4), speed(&turned, at));
            // Of the speed it has it keeps what leads where it goes now, and no more.
            let size = |v: [f32; 3]| v.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!(size(is) <= size(was) * 1.1 + 25.0, "{what}: speed {was:?} and {is:?}");
            if n != 3 && n != 4 { assert!(was.iter().zip(&is).all(|(a, b)| (a - b).abs() < 25.0 + 0.1 * a.abs()), "{what}: speed {was:?} and {is:?}"); }
            assert_eq!(turned.arrives(), there, "{what}");
            // The scene goes along, and shows what the path does.
            assert!(s.follow(N, Mover::Presence, &turned, 0.0), "{what}: it follows");
            let own = s.path(N, Mover::Presence, 0.0).unwrap();
            for ms in [0, 8, 40, 200] { let t = at + f64::from(ms) / 1e3; let (a, b) = (own.pose(t), turned.pose(t)); assert!(same(a, b), "{what}, {ms} ms on: the scene {a:?}, the path {b:?}"); }
            shown = turned;
        }
    } }
}
