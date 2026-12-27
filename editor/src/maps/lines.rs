//! Many lines and areas on the ground, drawn over the scene: as one mesh, so that also the
//! outlines of a whole town cost next to nothing.

use engine::egui::epaint::{Mesh, Vertex, WHITE_UV};
use engine::egui::{Color32, Painter, Rect, Shape};
use engine::{Vec2, Vec3};

use super::camera::Lens;
use super::gizmo::pos;

pub struct Lines<'a> {
    lens: &'a Lens,
    /// What is not in here is left out.
    seen: Rect,
    mesh: Mesh,
}

impl<'a> Lines<'a> {
    pub fn new(lens: &'a Lens, seen: Rect) -> Self {
        Self {
            lens,
            seen,
            mesh: Mesh::default(),
        }
    }

    pub fn lens(&self) -> &'a Lens {
        self.lens
    }

    fn corner(&mut self, at: Vec2, color: Color32) -> u32 {
        let index = self.mesh.vertices.len() as u32;
        self.mesh.vertices.push(Vertex {
            pos: pos(at),
            uv: WHITE_UV,
            color,
        });
        index
    }

    /// A line in the window, with soft edges.
    pub fn flat(&mut self, from: Vec2, to: Vec2, width: f32, color: Color32) {
        let around = Rect::from_two_pos(pos(from), pos(to)).expand(width);
        if !around.intersects(self.seen) {
            return;
        }
        let ahead = (to - from).normalize_or_zero();
        let aside = Vec2::new(-ahead.y, ahead.x);
        let half = (width - 1.0).max(0.0) * 0.5;
        let clear = Color32::TRANSPARENT;
        let across = [
            (half + 1.0, clear),
            (half, color),
            (-half, color),
            (-half - 1.0, clear),
        ];
        let first = self.mesh.vertices.len() as u32;
        for end in [from, to] {
            for (away, color) in across {
                self.corner(end + aside * away, color);
            }
        }
        for i in 0..3 {
            let (a, b) = (first + i, first + i + 4);
            self.mesh.add_triangle(a, a + 1, b);
            self.mesh.add_triangle(a + 1, b, b + 1);
        }
    }

    pub fn line(&mut self, from: Vec3, to: Vec3, width: f32, color: Color32) {
        if let Some([from, to]) = self.lens.line(from, to) {
            self.flat(from, to, width, color);
        }
    }

    pub fn path(&mut self, points: &[Vec3], width: f32, color: Color32) {
        for pair in points.windows(2) {
            self.line(pair[0], pair[1], width, color);
        }
    }

    pub fn dashed(&mut self, points: &[Vec3], width: f32, color: Color32) {
        for pair in points.windows(2).step_by(2) {
            self.line(pair[0], pair[1], width, color);
        }
    }

    /// An area without holes that bulges nowhere inwards.
    pub fn fill(&mut self, corners: &[Vec3], color: Color32) {
        let flat: Option<Vec<Vec2>> = corners.iter().map(|at| self.lens.on_window(*at)).collect();
        // A part of it behind the camera: its outline has to do.
        let Some(flat) = flat.filter(|flat| flat.len() > 2) else {
            return;
        };
        let around = Rect::from_points(&flat.iter().map(|at| pos(*at)).collect::<Vec<_>>());
        if !around.intersects(self.seen) {
            return;
        }
        let first = self.mesh.vertices.len() as u32;
        for at in &flat {
            self.corner(*at, color);
        }
        for i in 2..flat.len() as u32 {
            self.mesh.add_triangle(first, first + i - 1, first + i);
        }
    }

    pub fn triangle(&mut self, corners: [Vec3; 3], color: Color32) {
        self.fill(&corners, color);
    }

    /// Edges of a box that stands somewhere: bottom and top in the same order.
    pub fn block(&mut self, bottom: &[Vec3], top: &[Vec3], width: f32, color: Color32) {
        let next = |i: usize| (i + 1) % bottom.len();
        for i in 0..bottom.len() {
            self.line(bottom[i], bottom[next(i)], width, color);
            self.line(top[i], top[next(i)], width, color);
            self.line(bottom[i], top[i], width, color);
        }
    }

    pub fn paint(self, painter: &Painter) {
        if !self.mesh.is_empty() {
            painter.add(Shape::mesh(self.mesh));
        }
    }
}
