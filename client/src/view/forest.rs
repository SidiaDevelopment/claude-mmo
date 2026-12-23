//! The trees outside the border: the world visibly ends there.

use engine::Vec2;
use gamedata::MapDef;

use super::dressing::Placed;
use super::layout::Layout;
use super::plan::Object;
use super::props::Prop;

const COUNT: usize = 420;
/// Around a designed town, whose wall is no rectangle, there is more room.
const COUNT_DESIGNED: usize = 620;
/// The first trees stand this far from the border.
const FROM: f32 = 7.0;
/// And this far from the wall of a designed town, which is a high one.
const FROM_WALL: f32 = 3.5;

pub fn plant(map: &MapDef, layout: &Layout, surroundings: f32) -> Vec<Placed> {
    let mut random = layout.random(5);
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let mut trees: Vec<Placed> = Vec::new();
    let (count, from) = match layout.design {
        Some(_) => (COUNT_DESIGNED, FROM_WALL),
        None => (COUNT, FROM),
    };
    // A map without room for that many still gets done.
    for _ in 0..count * 40 {
        if trees.len() == count {
            break;
        }
        let at = Vec2::new(
            random.range(min.x - surroundings, max.x + surroundings),
            random.range(min.y - surroundings, max.y + surroundings),
        );
        let [keep, what, size] = [0; 3].map(|_| random.unit());
        let (yaw, light) = (random.angle(), random.range(0.82, 1.1));
        let outside = layout.outside(map, at);
        // Dense near the border, sparse far away.
        if outside < from || keep < outside / surroundings * 0.8 {
            continue;
        }
        let prop = kind(layout, at, what);
        let scale = match prop {
            Prop::Oak => 0.95 + 0.4 * size,
            Prop::Conifer => 1.0 + 0.8 * size,
            _ => 1.0 + 0.6 * size,
        };
        let close = |other: &Placed| other.at.distance(at) < 1.3 * (other.scale + scale);
        if layout.on_way(at) > -2.5 || trees.iter().any(close) {
            continue;
        }
        trees.push(Placed {
            prop,
            at,
            lift: 0.0,
            yaw,
            scale,
            light,
        });
    }
    trees
}

/// Firs keep to themselves; oaks are rare and stand anywhere. `what`: by chance,
/// from 0 to 1.
pub fn kind(layout: &Layout, at: Vec2, what: f32) -> Prop {
    let firs = layout.noise(at, 28.0, 51) + (what - 0.5) * 0.5;
    if what > 0.86 {
        Prop::Oak
    } else if firs > 0.45 {
        Prop::Conifer
    } else {
        Prop::Broadleaf
    }
}

/// Radius and height of what a tree covers, for a scale of 1.
pub fn extent(prop: Prop) -> (f32, f32) {
    match prop {
        Prop::Conifer => (2.0, 6.0),
        Prop::Oak => (3.0, 6.5),
        _ => (1.9, 5.0),
    }
}

/// Whether a tree hides the point `subject` from `eye`, or the camera is in it.
pub fn covers(tree: &Object, sight: &engine::Ray, distance: f32) -> bool {
    let (radius, height) = extent(tree.prop);
    let base = tree.transform.w_axis.truncate();
    super::raycast::cylinder(sight, base, radius * tree.scale, height * tree.scale)
        .is_some_and(|d| d < distance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mixed_forest_outside_the_border() {
        let data = crate::game::testing::lands();
        for map in data.maps.values() {
            let layout = crate::game::testing::layout(map);
            let trees = plant(map, &layout, 70.0);
            assert_eq!(trees.len(), COUNT);
            for kind in [Prop::Conifer, Prop::Broadleaf, Prop::Oak] {
                let share = trees.iter().filter(|t| t.prop == kind).count();
                assert!(share > COUNT / 12, "{kind:?}: {share} on {}", map.key);
            }
            for tree in &trees {
                let outside = (Vec2::from(map.min) - tree.at)
                    .max(tree.at - Vec2::from(map.max))
                    .max_element();
                // Crowns stay outside as well.
                assert!(outside > extent(tree.prop).0 * tree.scale, "{tree:?}");
            }
        }
    }

    #[test]
    fn around_a_designed_town_it_begins_behind_the_wall() {
        let map = crate::game::testing::designed();
        let layout = crate::game::testing::layout(&map);
        let trees = plant(&map, &layout, 70.0);
        assert!(trees.len() > COUNT, "{}", trees.len());
        for tree in &trees {
            let crown = extent(tree.prop).0 * tree.scale;
            assert!(layout.outside(&map, tree.at) > crown, "{tree:?}");
        }
    }
}
