//! The look that the game and the editor share: colours, the fonts of
//! titles, and the frames, bars and badges everything is made of.

use std::path::PathBuf;
use std::sync::Arc;

use engine::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Margin, Mesh, Painter, Pos2, Rect, Shadow, Shape, Stroke, StrokeKind, TextStyle,
};

/// Text sizes.
pub const BODY: f32 = 18.0;
pub const SMALL: f32 = 15.5;
pub const TINY: f32 = 13.5;
pub const TITLE_SIZE: f32 = 25.0;

pub const TEXT: Color32 = Color32::from_rgb(234, 226, 208);
pub const MUTED: Color32 = Color32::from_rgb(168, 158, 140);
pub const GOLD: Color32 = Color32::from_rgb(255, 214, 92);
/// Titles of windows.
pub const TITLE: Color32 = Color32::from_rgb(240, 206, 132);
pub const PROBLEM: Color32 = Color32::from_rgb(255, 138, 118);
pub const GAIN: Color32 = Color32::from_rgb(150, 226, 130);
pub const OWN_NAME: Color32 = Color32::from_rgb(170, 240, 170);
pub const PLAYER_NAME: Color32 = Color32::from_rgb(140, 200, 255);
pub const MONSTER_NAME: Color32 = Color32::from_rgb(255, 170, 140);
pub const NPC_NAME: Color32 = Color32::from_rgb(255, 226, 150);
pub const PORTAL_NAME: Color32 = Color32::from_rgb(150, 210, 255);
pub const MANA: Color32 = Color32::from_rgb(52, 108, 214);
pub const EXPERIENCE: Color32 = Color32::from_rgb(150, 98, 196);
pub const RED_BUTTON: Color32 = Color32::from_rgb(140, 40, 32);
pub const GREEN_BUTTON: Color32 = Color32::from_rgb(50, 110, 52);
pub const HEALTH: Color32 = Color32::from_rgb(70, 170, 62);
pub const ENEMY_HEALTH: Color32 = Color32::from_rgb(200, 52, 42);
/// The metal around frames, slots and buttons.
pub const TRIM: Color32 = Color32::from_rgb(134, 106, 62);
pub const TRIM_LIGHT: Color32 = Color32::from_rgb(214, 176, 104);
pub const TRIM_DARK: Color32 = Color32::from_rgb(84, 68, 44);
/// The outermost line of everything: almost black.
pub const EDGE: Color32 = Color32::from_rgb(9, 8, 7);
pub const PANEL_TOP: Color32 = Color32::from_rgba_premultiplied(42, 36, 29, 248);
pub const PANEL_BOTTOM: Color32 = Color32::from_rgba_premultiplied(19, 17, 15, 248);
/// Over the world while it cannot be used: black at 20 %.
pub const SHADE: Color32 = Color32::from_black_alpha(51);
/// Behind a page that fills the window. The world shines through, to see what
/// an option does.
pub const PAGE: Color32 = Color32::from_rgba_premultiplied(14, 15, 17, 165);

/// The family of titles and big numbers.
pub const DISPLAY: &str = "display";

/// Bold serif fonts that systems come with, best first. Without any of them
/// titles are set in the normal font.
const SERIFS: [&str; 9] = [
    "palab.ttf",
    "constanb.ttf",
    "georgiab.ttf",
    "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
    "/usr/share/fonts/dejavu/DejaVuSerif-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
    "/usr/share/fonts/liberation/LiberationSerif-Bold.ttf",
];

/// Gives a whole program the look of the game.
pub fn apply(ctx: &egui::Context) {
    fonts(ctx);
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(style);
}

/// The widgets of the game on a dark style of egui. For a program with a
/// look of its own that shows a part of the game, [`fonts`] must have been
/// called.
pub fn style(style: &mut egui::Style) {
    {
        let display = FontFamily::Name(DISPLAY.into());
        for (kind, font) in [
            (TextStyle::Body, FontId::proportional(BODY)),
            (TextStyle::Button, FontId::proportional(BODY)),
            (TextStyle::Heading, FontId::new(TITLE_SIZE, display)),
            (TextStyle::Small, FontId::proportional(SMALL)),
            (TextStyle::Monospace, FontId::monospace(15.0)),
        ] {
            style.text_styles.insert(kind, font);
        }
        let spacing = &mut style.spacing;
        spacing.item_spacing = vec2(10.0, 8.0);
        spacing.button_padding = vec2(15.0, 7.0);
        spacing.interact_size = vec2(48.0, 32.0);
        spacing.icon_width = 22.0;
        spacing.icon_width_inner = 12.0;
        spacing.slider_width = 220.0;
        spacing.slider_rail_height = 8.0;
        spacing.scroll.bar_width = 9.0;
        spacing.menu_margin = Margin::symmetric(12, 9);
        spacing.tooltip_width = 460.0;
        // Labels in a game are not for copying.
        style.interaction.selectable_labels = false;

        let v = &mut style.visuals;
        v.override_text_color = Some(TEXT);
        v.window_fill = PANEL_BOTTOM;
        v.panel_fill = PANEL_BOTTOM;
        v.window_stroke = Stroke::new(1.0, TRIM);
        v.window_corner_radius = CornerRadius::same(4);
        v.menu_corner_radius = CornerRadius::same(4);
        v.window_shadow = Shadow::NONE;
        v.popup_shadow = Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(150),
        };
        v.extreme_bg_color = Color32::from_rgb(13, 11, 10);
        v.faint_bg_color = Color32::from_rgb(34, 30, 25);
        v.selection.bg_fill = Color32::from_rgb(126, 92, 38);
        v.selection.stroke = Stroke::new(1.0, TRIM_LIGHT);
        v.slider_trailing_fill = true;
        v.hyperlink_color = GOLD;

        let round = CornerRadius::same(3);
        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0, TRIM_DARK);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = round;
        for (state, fill, edge, text) in [
            (&mut w.inactive, (54, 46, 37), TRIM_DARK, TEXT),
            (&mut w.hovered, (80, 66, 46), TRIM_LIGHT, Color32::WHITE),
            (&mut w.active, (118, 88, 40), GOLD, Color32::WHITE),
            (&mut w.open, (98, 76, 40), TRIM_LIGHT, Color32::WHITE),
        ] {
            let fill = Color32::from_rgb(fill.0, fill.1, fill.2);
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, edge);
            state.fg_stroke = Stroke::new(1.5, text);
            state.corner_radius = round;
            // Nothing may grow under the mouse.
            state.expansion = 0.0;
        }
    }
}

/// Registers the display family: a serif of the system if there is one, then
/// the normal fonts.
pub fn fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let normal = fonts.families.get(&FontFamily::Proportional);
    let mut names = normal.cloned().unwrap_or_default();
    let folder = std::env::var_os("WINDIR").map(|dir| PathBuf::from(dir).join("Fonts"));
    let serif = SERIFS.iter().find_map(|name| {
        let path = match &folder {
            Some(folder) if !name.starts_with('/') => folder.join(name),
            _ => PathBuf::from(name),
        };
        std::fs::read(path).ok()
    });
    if let Some(bytes) = serif {
        let data = Arc::new(FontData::from_owned(bytes));
        fonts.font_data.insert("serif".to_owned(), data);
        names.insert(0, "serif".to_owned());
    }
    let family = FontFamily::Name(DISPLAY.into());
    fonts.families.insert(family, names);
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(DISPLAY), true));
}

/// The font of titles. A context that [`apply`] has not seen (in tests) does
/// not know the family, and using it there would panic.
pub fn display(ctx: &egui::Context, size: f32) -> FontId {
    let known = ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(DISPLAY)));
    if known == Some(true) {
        FontId::new(size, FontFamily::Name(DISPLAY.into()))
    } else {
        FontId::proportional(size)
    }
}

/// A rectangle that goes from one colour at the top to another at the bottom.
pub fn gradient(rect: Rect, top: Color32, bottom: Color32) -> Shape {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    Shape::mesh(mesh)
}

/// A rectangle that goes from one colour at the left to another at the right.
pub fn sideways(rect: Rect, left: Color32, right: Color32) -> Shape {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), left);
    mesh.colored_vertex(rect.right_top(), right);
    mesh.colored_vertex(rect.right_bottom(), right);
    mesh.colored_vertex(rect.left_bottom(), left);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    Shape::mesh(mesh)
}

/// Brighter (`by` above 1) or darker.
pub fn shade(color: Color32, by: f32) -> Color32 {
    // Premultiplied: no part may be more than the opacity.
    let part = |c: u8| ((f32::from(c) * by).min(255.0) as u8).min(color.a());
    let (r, g, b) = (part(color.r()), part(color.g()), part(color.b()));
    Color32::from_rgba_premultiplied(r, g, b, color.a())
}

/// The frame of every window: dark leather with a metal rim, reinforced
/// corners and a shadow on the world.
pub fn panel_shapes(rect: Rect) -> Vec<Shape> {
    let shadow = Shadow {
        offset: [0, 5],
        blur: 22,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    let inside = rect.shrink(2.0);
    let light = Stroke::new(1.0, Color32::from_white_alpha(15));
    let mut shapes = vec![
        shadow.as_shape(rect, 4.0).into(),
        Shape::rect_filled(rect, 4.0, EDGE),
        gradient(inside, PANEL_TOP, PANEL_BOTTOM),
        Shape::rect_stroke(
            rect.shrink(1.0),
            3.0,
            Stroke::new(1.0, TRIM),
            StrokeKind::Inside,
        ),
        Shape::rect_stroke(
            inside,
            2.0,
            Stroke::new(1.0, Color32::from_black_alpha(120)),
            StrokeKind::Inside,
        ),
        // Light from above.
        Shape::line_segment(
            [
                inside.left_top() + vec2(10.0, 1.5),
                inside.right_top() + vec2(-10.0, 1.5),
            ],
            light,
        ),
    ];
    let reach = 11.0_f32.min(rect.height() * 0.3);
    for (corner, x, y) in [
        (rect.left_top(), 1.0, 1.0),
        (rect.right_top(), -1.0, 1.0),
        (rect.right_bottom(), -1.0, -1.0),
        (rect.left_bottom(), 1.0, -1.0),
    ] {
        let at = corner + vec2(x, y);
        let points = vec![at + vec2(x * reach, 0.0), at, at + vec2(0.0, y * reach)];
        shapes.push(Shape::line(points, Stroke::new(2.0, TRIM_LIGHT)));
    }
    shapes
}

/// A dark plate without a rim, for lines of text over the world.
pub fn plate(painter: &Painter, rect: Rect, opacity: f32) {
    let dark = |alpha: u8| Color32::from_black_alpha((f32::from(alpha) * opacity) as u8);
    painter.rect_filled(rect, 3.0, dark(150));
    let rim = Stroke::new(1.0, dark(120));
    painter.rect_stroke(rect, 3.0, rim, StrokeKind::Outside);
}

/// Text with a dark shadow, readable on anything.
pub fn shadowed(
    painter: &Painter,
    at: Pos2,
    anchor: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let dark = Color32::from_black_alpha((f32::from(color.a()) * 0.8) as u8);
    let offset = (font.size * 0.06).clamp(1.0, 3.0);
    painter.text(at + vec2(offset, offset), anchor, text, font.clone(), dark);
    painter.text(at, anchor, text, font, color)
}

/// A bar in its groove. `part` is how much of it is filled, 0..1.
pub fn bar(painter: &Painter, rect: Rect, part: f32, color: Color32) {
    let round = (rect.height() * 0.25).min(3.0);
    painter.rect_filled(rect.expand(1.5), round + 1.0, EDGE);
    let groove = (Color32::from_rgb(9, 8, 7), Color32::from_rgb(32, 28, 24));
    painter.add(gradient(rect, groove.0, groove.1));
    let part = part.clamp(0.0, 1.0);
    if part > 0.0 {
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height()));
        painter.add(gradient(filled, shade(color, 1.3), shade(color, 0.62)));
        let gloss = filled.with_max_y(filled.top() + filled.height() * 0.42);
        painter.rect_filled(gloss, 0.0, Color32::from_white_alpha(30));
        if part < 1.0 && filled.width() > 2.0 {
            let end = Stroke::new(1.0, Color32::from_white_alpha(110));
            painter.vline(filled.right() - 0.5, filled.y_range(), end);
        }
    }
    let rim = Stroke::new(1.0, TRIM_DARK);
    painter.rect_stroke(rect.expand(1.5), round + 1.0, rim, StrokeKind::Outside);
}

/// The hollow that holds an item or a skill. `lit`: chosen, with a golden rim.
pub fn slot(painter: &Painter, rect: Rect, hovered: bool, lit: bool) {
    painter.rect_filled(rect, 4.0, EDGE);
    let inside = rect.shrink(1.5);
    let floor = if hovered {
        Color32::from_rgb(66, 55, 40)
    } else {
        Color32::from_rgb(41, 36, 30)
    };
    painter.add(gradient(inside, Color32::from_rgb(15, 13, 11), floor));
    let edge = if lit {
        Stroke::new(2.0, GOLD)
    } else if hovered {
        Stroke::new(1.5, TRIM_LIGHT)
    } else {
        Stroke::new(1.0, TRIM_DARK)
    };
    painter.rect_stroke(rect.shrink(0.5), 4.0, edge, StrokeKind::Inside);
}

/// A key of the keyboard, as a small cap with its letter.
pub fn keycap(painter: &Painter, rect: Rect, key: &str) {
    painter.rect_filled(rect, 4.0, EDGE);
    let face = rect.shrink(1.0).with_max_y(rect.bottom() - 3.0);
    painter.add(gradient(
        face,
        Color32::from_rgb(92, 78, 56),
        Color32::from_rgb(56, 47, 35),
    ));
    let rim = Stroke::new(1.0, TRIM_LIGHT);
    painter.rect_stroke(face, 3.0, rim, StrokeKind::Inside);
    let font = FontId::proportional((rect.height() * 0.58).max(11.0));
    painter.text(face.center(), Align2::CENTER_CENTER, key, font, GOLD);
}

/// A golden coin, `size` across.
pub fn coin(painter: &Painter, center: Pos2, size: f32) {
    let radius = size * 0.5;
    painter.circle_filled(center, radius, Color32::from_rgb(120, 84, 22));
    painter.circle_filled(
        center - vec2(0.0, radius * 0.08),
        radius * 0.86,
        Color32::from_rgb(244, 196, 70),
    );
    let ring = Stroke::new(size * 0.09, Color32::from_rgb(170, 122, 34));
    painter.circle_stroke(center - vec2(0.0, radius * 0.08), radius * 0.5, ring);
    painter.circle_filled(
        center + vec2(-radius * 0.3, -radius * 0.42),
        radius * 0.16,
        Color32::from_rgb(255, 240, 180),
    );
}

/// [`bar_row`] at a place of one's own choosing.
pub fn bar_at(painter: &Painter, rect: Rect, part: f32, text: &str, color: Color32) {
    bar(painter, rect, part, color);
    if !text.is_empty() {
        let font = FontId::proportional((rect.height() - 5.0).clamp(11.0, 16.0));
        let at = rect.center();
        shadowed(
            painter,
            at,
            Align2::CENTER_CENTER,
            text,
            font,
            Color32::WHITE,
        );
    }
}

/// A round badge with a number in it, as for a level.
pub fn medallion(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    number: &str,
    caption: Option<&str>,
) {
    medallion_plate(painter, center, radius);
    let font = display(painter.ctx(), radius * 0.88);
    let lift = if caption.is_some() {
        radius * 0.14
    } else {
        0.0
    };
    let at = center - vec2(0.0, lift);
    shadowed(painter, at, Align2::CENTER_CENTER, number, font, GOLD);
    if let Some(caption) = caption {
        painter.text(
            center + vec2(0.0, radius * 0.46),
            Align2::CENTER_CENTER,
            caption,
            FontId::proportional((radius * 0.24).max(9.0)),
            TRIM_LIGHT,
        );
    }
}

/// The round plate of a badge, without what is written on it.
pub fn medallion_plate(painter: &Painter, center: Pos2, radius: f32) {
    painter.circle_filled(
        center + vec2(0.0, 2.0),
        radius + 3.0,
        Color32::from_black_alpha(120),
    );
    painter.circle_filled(center, radius + 1.5, EDGE);
    painter.circle_filled(center, radius, TRIM);
    let light = Stroke::new(1.5, TRIM_LIGHT);
    painter.circle_stroke(center, radius - 1.0, light);
    painter.circle_filled(center, radius - 4.5, EDGE);
    painter.circle_filled(center, radius - 5.5, Color32::from_rgb(34, 29, 24));
    let lower = Color32::from_rgb(22, 19, 16);
    painter.circle_filled(center + vec2(0.0, radius * 0.14), radius * 0.8, lower);
}

/// The line of a divider, `width` wide around `center`.
pub fn ornament(painter: &Painter, center: Pos2, width: f32, opacity: f32) {
    let metal = TRIM.gamma_multiply(opacity);
    let half = width * 0.5;
    let gap = 9.0;
    let line = |from: f32, to: f32| {
        Rect::from_min_max(
            pos2(center.x + from.min(to), center.y - 0.5),
            pos2(center.x + from.max(to), center.y + 0.5),
        )
    };
    painter.add(sideways(line(-half, -gap), Color32::TRANSPARENT, metal));
    painter.add(sideways(line(gap, half), metal, Color32::TRANSPARENT));
    let reach = 4.0;
    let diamond = vec![
        center - vec2(reach, 0.0),
        center - vec2(0.0, reach),
        center + vec2(reach, 0.0),
        center + vec2(0.0, reach),
    ];
    let fill = TRIM_LIGHT.gamma_multiply(opacity);
    painter.add(Shape::convex_polygon(diamond, fill, Stroke::NONE));
}

/// The text size of the main button of a window.
pub const MAIN_BUTTON_TEXT: f32 = 19.0;

/// The face of the main button of a window: gold, with its words.
pub fn main_face(painter: &Painter, rect: Rect, text: &str, down: bool, hovered: bool) {
    let (top, bottom) = if down {
        ((112, 78, 30), (150, 108, 44))
    } else if hovered {
        ((206, 156, 70), (128, 90, 36))
    } else {
        ((176, 130, 56), (104, 72, 28))
    };
    painter.rect_filled(rect, 4.0, EDGE);
    let face = rect.shrink(1.5);
    painter.add(gradient(
        face,
        Color32::from_rgb(top.0, top.1, top.2),
        Color32::from_rgb(bottom.0, bottom.1, bottom.2),
    ));
    let rim = Stroke::new(1.0, Color32::from_rgb(240, 204, 128));
    painter.rect_stroke(face, 3.0, rim, StrokeKind::Inside);
    let inner = Stroke::new(1.0, Color32::from_black_alpha(70));
    painter.rect_stroke(face.shrink(1.0), 2.0, inner, StrokeKind::Inside);
    let color = Color32::from_rgb(255, 244, 214);
    let font = display(painter.ctx(), MAIN_BUTTON_TEXT);
    let at = rect.center() + vec2(0.0, middle_shift(painter, &font));
    shadowed(painter, at, Align2::CENTER_CENTER, text, font, color);
}

/// How far down a line of text has to move for its capital letters to stand
/// in the middle of a button. A line is centred by its whole height, and
/// fonts leave different room above and below the letters (a serif much
/// more below), so the words would sit too high or too low.
pub fn middle_shift(painter: &Painter, font: &FontId) -> f32 {
    let capital = painter.layout_no_wrap("H".to_owned(), font.clone(), Color32::WHITE);
    let ink = capital.mesh_bounds;
    if !ink.is_finite() || ink.height() <= 0.0 {
        return 0.0;
    }
    capital.rect.center().y - ink.center().y
}

/// The face of the small button that closes a window.
pub fn close_face(painter: &Painter, rect: Rect, hovered: bool) {
    slot(painter, rect, hovered, false);
    let color = if hovered { GOLD } else { MUTED };
    let reach = (rect.size().min_elem() * 0.2).max(3.0);
    for side in [-1.0, 1.0] {
        let arm = vec2(reach, reach * side);
        let ends = [rect.center() - arm, rect.center() + arm];
        painter.line_segment(ends, Stroke::new(2.0, color));
    }
}
