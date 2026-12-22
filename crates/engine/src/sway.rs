//! Meshes that move in the wind.

/// How a mesh moves in the [`Wind`](crate::Wind): for trees, bushes and
/// flowers. Give it to [`Mesh::swaying`](crate::Mesh::swaying).
///
/// The higher a vertex is above the root, the further it moves. The wind is
/// the same as that of the grass, so a gust goes through both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sway {
    /// How far the top moves, as a part of its height above the root: 1 is as
    /// limp as grass, 0.5 suits flowers, 0.25 a bush, 0.1 the crown of a tree.
    pub strength: f32,
    /// How much of the movement is left to the top: 1 leans over evenly, 2
    /// bends, and with more only the top moves.
    pub stiffness: f32,
    /// Height in the model below which nothing moves. `None`: its lowest point.
    pub root: Option<f32>,
    /// Trembling of the leaves, in metres.
    pub flutter: f32,
    /// How much light of the sun comes through the leaves when they are seen
    /// against it: 0 none, 1 about as much as through grass.
    pub translucency: f32,
    /// What moves and lets light through.
    pub parts: SwayParts,
}

impl Default for Sway {
    /// For a bush.
    fn default() -> Self {
        Self {
            strength: 0.25,
            stiffness: 1.5,
            root: None,
            flutter: 0.015,
            translucency: 1.0,
            parts: SwayParts::Leaves,
        }
    }
}

/// Which triangles of a mesh have [`Sway`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SwayParts {
    All,
    /// Those whose material has holes
    /// ([`Material::alpha_cutoff`](crate::Material::alpha_cutoff)): the trunk in
    /// the same model stands still.
    #[default]
    Leaves,
}
