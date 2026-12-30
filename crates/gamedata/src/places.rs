//! What stories need of a map: areas to enter and objects to use.

use ids::{AreaId, ObjectId};
use serde::{Deserialize, Serialize};

/// An area of a map. Areas may overlap.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub id: AreaId,
    pub key: String,
    /// As it stands in a sentence: "the old mill".
    pub name: String,
    pub shape: Shape,
    /// No fighting in it, as on a map that is safe as a whole.
    #[serde(default)]
    pub safe: bool,
}

/// `{ "circle": { "center": [x, z], "radius": 6 } }` or
/// `{ "polygon": [[x, z], [x, z], [x, z]] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Circle {
        center: [f32; 2],
        radius: f32,
    },
    /// Its corners in order; from the last a side leads back to the first.
    Polygon(Vec<[f32; 2]>),
}

impl Shape {
    pub fn contains(&self, [x, z]: [f32; 2]) -> bool {
        match self {
            Self::Circle { center, radius } => (x - center[0]).hypot(z - center[1]) <= *radius,
            Self::Polygon(corners) => {
                // Inside is what has an odd number of sides to one side of it.
                let next = corners.iter().cycle().skip(1);
                let crossed = corners.iter().zip(next).filter(|(a, b)| {
                    (a[1] > z) != (b[1] > z)
                        && x < (b[0] - a[0]) * (z - a[1]) / (b[1] - a[1]) + a[0]
                });
                crossed.count() % 2 == 1
            }
        }
    }

    pub(crate) fn is_valid(&self, inside: impl Fn([f32; 2]) -> bool) -> bool {
        match self {
            Self::Circle { center, radius } => {
                inside(*center) && radius.is_finite() && *radius > 0.0
            }
            Self::Polygon(corners) => corners.len() >= 3 && corners.iter().all(|c| inside(*c)),
        }
    }
}

impl Area {
    pub fn contains(&self, position: [f32; 2]) -> bool {
        self.shape.contains(position)
    }
}

/// An object of a map: players can use it. It is not solid; what should be belongs to a
/// thing, whose component is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectDef {
    pub id: ObjectId,
    pub key: String,
    /// As it stands in a sentence: "the old trap" for "Use the old trap".
    pub name: String,
    /// Path under `assets/`, used by the client only. None: something that
    /// stands there anyway, as a part of the scenery.
    #[serde(default)]
    pub model: Option<String>,
    /// [x, z]
    pub position: [f32; 2],
    /// 0 looks along +z, 90 along +x.
    #[serde(default)]
    pub yaw_degrees: f32,
}
