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
