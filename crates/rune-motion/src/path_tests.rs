use super::*;
use crate::prelude::*;
use crate::{Anim, prop};

const N: NodeId = NodeId(7);
const SPRINGS: [Spring; 4] = [Spring::new(0.65, 0.0), Spring::new(0.35, 0.0), Spring::new(0.5, 0.4), Spring::new(0.4, -0.5)];

fn at(x: f32, y: f32) -> Vec2 { Vec2 { x, y } }
fn far(a: Vec2, b: Vec2) -> f32 { (a.x - b.x).hypot(a.y - b.y) }
fn store() -> AnimationStore {
    let mut s = AnimationStore::new();
    s.set(N, prop::OFFSET, Vec2::ZERO);
    s.tick_at(1.0);
    s
}
fn shown(s: &AnimationStore) -> Vec2 { s.get(N, prop::OFFSET).unwrap() }

#[test]
fn a_path_has_what_the_store_ticks_to_at_every_time() {
    for spring in SPRINGS {
        let mut s = store();
        s.animate(N, prop::OFFSET, at(30.0, -180.0), spring);
        let path = s.path(N, prop::OFFSET, 100.0).unwrap();
        for k in 0..400 {
            let t = 1.0 + f64::from(k) * 0.0077;
            s.tick_at(t);
            assert_eq!(path.at(t + 100.0), shown(&s), "{spring:?} at {t}");
            assert_eq!(path.end() > t + 100.0, s.path(N, prop::OFFSET, 0.0).is_ok(), "both end together");
        }
        assert_eq!(path.at(90.0), Vec2::ZERO, "it holds before its start");
        assert_eq!((path.at(200.0), path.velocity(200.0)), (at(30.0, -180.0), Vec2::ZERO));
    }
}

#[test]
fn a_store_that_follows_is_where_the_path_is_however_long_it_stood_still() {
    for spring in SPRINGS {
        for late in [0.0, 0.004, 0.15, 0.25, 0.9, 30.0] {
            let mut s = store();
            s.animate(N, prop::OFFSET, at(0.0, 180.0), spring);
            let path = s.path(N, prop::OFFSET, 50.0).unwrap();
            s.tick_at(1.1);
            // The store's time moved on by less than the screen's.
            assert!(s.follow(N, prop::OFFSET, &path, 50.0 + late));
            for k in 1..100 {
                let t = 1.1 + f64::from(k) * 0.008;
                s.tick_at(t);
                assert!(far(shown(&s), path.at(t + 50.0 + late)) < 1e-3, "{spring:?} late {late} at {t}");
            }
        }
    }
}

#[test]
fn a_completion_comes_as_much_sooner_as_the_motion_ends() {
    let mut s = store();
    s.animate(N, prop::OFFSET, at(0.0, 180.0), Anim::from(Spring::new(0.4, 0.0)).completion(9));
    let path = s.path(N, prop::OFFSET, 0.0).unwrap();
    s.tick_at(1.05);
    assert!(s.follow(N, prop::OFFSET, &path, 10.0));
    s.tick_at(1.06);
    assert!(s.events().iter().any(|e| matches!(e, crate::MotionEvent::Completed { token: 9, finished: true, .. })));
    assert_eq!(shown(&s), at(0.0, 180.0));
}

#[test]
fn a_turn_nobody_sees_yet_goes_on_from_where_the_old_path_is_by_then() {
    for spring in SPRINGS {
        for (when, late) in [(0.05, 0.0), (0.135, 0.15), (0.3, 0.02), (0.02, 1.5)] {
            let mut s = store();
            s.animate(N, prop::OFFSET, at(0.0, 180.0), Spring::new(0.65, 0.0));
            let old = s.path(N, prop::OFFSET, 0.0).unwrap();
            s.tick_at(1.0 + when);
            s.animate(N, prop::OFFSET, at(0.0, -40.0), spring);
            let seen = 1.0 + when + late;
            let new = old.turned(&s.path(N, prop::OFFSET, 0.0).unwrap(), &old, seen);
            assert!(far(new.at(seen), old.at(seen)) < 1e-3, "no jump: {spring:?} {when} {late}");
            assert!(far(new.velocity(seen), old.velocity(seen)) < 0.1, "no kink: {:?} {:?}", new.velocity(seen), old.velocity(seen));
            assert_eq!((new.at(new.end()), new.start()), (at(0.0, -40.0), seen));
            // And the store can go along with it.
            assert!(s.follow(N, prop::OFFSET, &new, late));
            s.tick_at(1.0 + when + 0.1);
            assert!(far(shown(&s), new.at(1.0 + when + 0.1 + late)) < 1e-3);
        }
    }
}

#[test]
fn a_turn_that_was_given_a_place_or_a_speed_keeps_it() {
    let mut s = store();
    s.animate(N, prop::OFFSET, at(0.0, 180.0), Spring::new(0.65, 0.0));
    let old = s.path(N, prop::OFFSET, 0.0).unwrap();
    s.tick_at(1.1);
    s.animate_with_velocity(N, prop::OFFSET, at(0.0, 0.0), at(0.0, -900.0), Spring::new(0.4, 0.0));
    let new = old.turned(&s.path(N, prop::OFFSET, 0.0).unwrap(), &old, 1.25);
    assert!((new.velocity(1.25).y + 900.0).abs() < 0.5 && far(new.at(1.25), old.at(1.25)) < 1e-3, "thrown: {:?}", new.velocity(1.25));
    s.set(N, prop::OFFSET, at(0.0, 70.0));
    s.animate(N, prop::OFFSET, at(0.0, 0.0), Spring::new(0.4, 0.0));
    let new = old.turned(&s.path(N, prop::OFFSET, 0.0).unwrap(), &old, 1.25);
    assert!(far(new.at(1.25), at(0.0, 70.0)) < 1e-3, "put there: {:?}", new.at(1.25));
}

#[test]
fn a_turn_after_one_nobody_saw_starts_from_what_they_did_see() {
    let mut s = store();
    s.animate(N, prop::OFFSET, at(0.0, 180.0), Spring::new(0.65, 0.0));
    let seen = s.path(N, prop::OFFSET, 0.0).unwrap();
    s.tick_at(1.05);
    s.animate(N, prop::OFFSET, at(0.0, -300.0), Spring::new(0.2, 0.0));
    let unseen = s.path(N, prop::OFFSET, 0.0).unwrap();
    s.tick_at(1.25);
    s.animate(N, prop::OFFSET, at(0.0, 90.0), Spring::new(0.4, 0.0));
    let new = seen.turned(&s.path(N, prop::OFFSET, 0.0).unwrap(), &unseen, 1.26);
    assert!(far(new.at(1.26), seen.at(1.26)) < 1e-3 && far(new.velocity(1.26), seen.velocity(1.26)) < 0.1);
}

#[test]
fn what_the_store_found_at_its_goal_still_has_to_get_there_on_the_screen() {
    let mut s = store();
    s.animate(N, prop::OFFSET, at(0.0, 180.0), Spring::new(0.3, 0.0));
    let shown = s.path(N, prop::OFFSET, 0.0).unwrap();
    s.set(N, prop::OFFSET, at(0.0, 40.0));
    assert_eq!(s.arrived(N, prop::OFFSET), None, "it was put there");
    s.animate(N, prop::OFFSET, at(0.0, 40.0 + 1e-4), Spring::new(0.3, 0.0));
    s.tick_at(1.1);
    assert_eq!(s.path(N, prop::OFFSET, 0.0), Err(NoPath::Still));
    let goal = s.arrived(N, prop::OFFSET).unwrap();
    let new = shown.turned(&goal, &shown, 1.15);
    assert!(far(new.at(1.15), shown.at(1.15)) < 1e-3 && far(new.at(9.0), at(0.0, 40.0)) < 1e-2);
    assert!(s.follow(N, prop::OFFSET, &new, 0.0));
    s.tick_at(1.2);
    assert!(far(s.get(N, prop::OFFSET).unwrap(), new.at(1.2)) < 1e-3, "and the store moves again");
}

#[test]
fn the_same_motion_is_known_at_another_time_and_a_turn_is_not_the_same() {
    let mut s = store();
    s.animate(N, prop::OFFSET, at(0.0, 180.0), Spring::new(0.65, 0.0));
    let path = s.path(N, prop::OFFSET, 0.0).unwrap();
    s.tick_at(1.2);
    s.animate(N, prop::OFFSET, at(0.0, 180.0), Spring::new(0.65, 0.0));
    assert!(s.path(N, prop::OFFSET, 3.0).unwrap().same_motion(&path), "asked again for the same place");
    s.animate(N, prop::OFFSET, at(0.0, 0.0), Spring::new(0.65, 0.0));
    assert!(!s.path(N, prop::OFFSET, 0.0).unwrap().same_motion(&path));
    assert!(!s.follow(N, prop::OFFSET, &path, 0.0), "a store that turned doesn't go back");
}

#[test]
fn its_extent_holds_every_place_it_takes_also_past_its_goal() {
    for spring in SPRINGS {
        let mut s = store();
        s.animate(N, prop::OFFSET, at(-25.0, 180.0), spring);
        let path = s.path(N, prop::OFFSET, 0.0).unwrap();
        for from in [0.0, 1.0, 1.08, 1.3, 9.0] {
            let (lo, hi) = path.extent(from);
            for k in 0..3000 {
                let v = path.at(from + f64::from(k) * 0.001);
                assert!(v.x >= lo.x - 0.1 && v.y >= lo.y - 0.1 && v.x <= hi.x + 0.1 && v.y <= hi.y + 0.1, "{spring:?} from {from}: {v:?} outside {lo:?} {hi:?}");
            }
        }
        assert!(spring.bounce() <= 0.0 || path.extent(1.0).1.y > 180.5, "it swings past");
    }
}

#[test]
fn between_whole_pixels_it_takes_the_same_way_less_than_a_pixel_off() {
    for spring in SPRINGS {
        let mut s = store();
        s.set(N, prop::OFFSET, at(0.3, 10.4));
        s.tick_at(1.0);
        s.animate(N, prop::OFFSET, at(0.3, 180.6), spring);
        let path = s.path(N, prop::OFFSET, 0.0).unwrap();
        let whole = path.between(at(0.0, 10.0), at(0.0, 181.0));
        assert_eq!((whole.at(path.start()), whole.at(whole.end())), (at(0.0, 10.0), at(0.0, 181.0)));
        for k in 0..2000 { let t = 1.0 + f64::from(k) * 0.001; assert!(far(whole.at(t), path.at(t)) < 1.0, "{spring:?} at {t}"); }
    }
}

#[test]
fn only_plain_springs_have_a_path() {
    let still = store();
    assert_eq!(still.path(N, prop::OFFSET, 0.0), Err(NoPath::Still));
    assert_eq!(still.path(NodeId(99), prop::OFFSET, 0.0), Err(NoPath::Still));
    let to = at(0.0, 90.0);
    let not = |what: &str, act: &dyn Fn(&mut AnimationStore)| {
        let mut s = store();
        act(&mut s);
        s.tick_at(1.01);
        assert_eq!(s.path(N, prop::OFFSET, 0.0), Err(NoPath::NotASpring), "{what}");
    };
    not("a tween", &|s| { s.animate(N, prop::OFFSET, to, Curve::tween(0.3, Easing::Linear)); });
    not("a delay", &|s| { s.animate(N, prop::OFFSET, to, Anim::from(Spring::new(0.4, 0.0)).delay(0.5)); });
    not("its own speed", &|s| { s.animate(N, prop::OFFSET, to, Spring::new(0.4, 0.0)); s.set_node_time_scale(N, 0.5); });
    not("motions added up", &|s| {
        s.animate(N, prop::OFFSET, to, Spring::new(0.4, 0.0));
        s.tick_at(1.005);
        s.animate(N, prop::OFFSET, at(9.0, 9.0), Anim::from(Spring::new(0.4, 0.0)).blend(Blend::Additive));
    });
}
