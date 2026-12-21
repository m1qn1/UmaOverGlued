//! The control window's look, matching UmaGluer's (`src/style.css`), which is styled after the
//! game's UI: turf-green striped title bars, white rounded panels on a pale green backdrop,
//! "pressable" pill buttons on a solid bottom edge, colored spark tags, gold stars and the
//! rounded M PLUS font.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Pos2, Rect, Response, RichText, Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui, Vec2,
    WidgetText, vec2,
};

pub const GREEN_50: Color32 = Color32::from_rgb(0xf1, 0xf9, 0xe8);
pub const GREEN_100: Color32 = Color32::from_rgb(0xe0, 0xf2, 0xcc);
pub const GREEN_300: Color32 = Color32::from_rgb(0xa5, 0xdd, 0x73);
pub const GREEN_400: Color32 = Color32::from_rgb(0x86, 0xcf, 0x4c);
pub const GREEN_500: Color32 = Color32::from_rgb(0x6c, 0xbf, 0x37);
pub const GREEN_600: Color32 = Color32::from_rgb(0x55, 0xa8, 0x26);
pub const GREEN_700: Color32 = Color32::from_rgb(0x3f, 0x8a, 0x19);

pub const PINK: Color32 = Color32::from_rgb(0xff, 0x5f, 0x9b);
pub const GOLD: Color32 = Color32::from_rgb(0xff, 0xc4, 0x2e);
pub const GOLD_DARK: Color32 = Color32::from_rgb(0xe0, 0x9a, 0x00);
pub const RED: Color32 = Color32::from_rgb(0xf0, 0x56, 0x56);
pub const RED_DARK: Color32 = Color32::from_rgb(0xc6, 0x35, 0x35);

pub const BG: Color32 = Color32::from_rgb(0xee, 0xf6, 0xe4);
pub const SURFACE: Color32 = Color32::WHITE;
pub const SURFACE_2: Color32 = Color32::from_rgb(0xf8, 0xf6, 0xf1);
pub const FG: Color32 = Color32::from_rgb(0x4a, 0x3f, 0x37);
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0x8f, 0x86);
pub const BORDER: Color32 = Color32::from_rgb(0xe6, 0xe0, 0xd6);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0xd4, 0xcc, 0xbf);
pub const STAR_OFF: Color32 = Color32::from_rgb(0xd5, 0xcd, 0xc2);

pub const WARN_BG: Color32 = Color32::from_rgb(0xff, 0xf7, 0xdc);
pub const WARN_BORDER: Color32 = Color32::from_rgb(0xf2, 0xc9, 0x4c);
pub const WARN_FG: Color32 = Color32::from_rgb(0x7a, 0x5a, 0x00);

pub const SPARK_BLUE: Color32 = Color32::from_rgb(0x3b, 0x98, 0xef);
pub const SPARK_PINK: Color32 = PINK;
pub const SPARK_WHITE: Color32 = Color32::from_rgb(0xa4, 0x9b, 0x91);

/// The heavy weight, for headings, buttons and names.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn bold_text(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(bold()).size(size)
}

/// Mixes `a` toward `b` by `t` (0 = a, 1 = b), like CSS `color-mix`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Fonts, light visuals and spacing. Called once when the window opens.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "mplus-medium".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../data/fonts/MPLUSRounded1c-Medium.ttf"
        ))),
    );
    fonts.font_data.insert(
        "mplus-extrabold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../data/fonts/MPLUSRounded1c-ExtraBold.ttf"
        ))),
    );
    // egui's own fonts stay behind as fallbacks for anything outside the Latin subset.
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "mplus-medium".into());
    let mut heavy = vec!["mplus-extrabold".to_string()];
    heavy.extend(fallback);
    fonts.families.insert(bold(), heavy);
    ctx.set_fonts(fonts);

    // Light only, like UmaGluer.
    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.5)),
            (TextStyle::Button, FontId::new(14.5, bold())),
            (TextStyle::Heading, FontId::new(19.0, bold())),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.combo_height = 320.0;
        style.spacing.icon_width = 18.0;
        style.spacing.icon_width_inner = 10.0;

        let v = &mut style.visuals;
        v.dark_mode = false;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = SURFACE;
        v.window_stroke = Stroke::new(2.0, GREEN_500);
        v.window_corner_radius = CornerRadius::same(16);
        v.window_shadow = Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(40),
        };
        v.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(30),
        };
        v.menu_corner_radius = CornerRadius::same(12);
        v.extreme_bg_color = SURFACE_2;
        v.text_edit_bg_color = Some(SURFACE_2);
        v.faint_bg_color = SURFACE_2;
        v.hyperlink_color = GREEN_700;
        v.warn_fg_color = WARN_FG;
        v.error_fg_color = RED_DARK;
        v.selection.bg_fill = GREEN_300;
        v.selection.stroke = Stroke::new(1.5, GREEN_700);
        v.weak_text_color = Some(MUTED);
        v.collapsing_header_frame = true;

        let w = &mut v.widgets;
        let r = CornerRadius::same(12);
        w.noninteractive.bg_fill = SURFACE;
        w.noninteractive.weak_bg_fill = SURFACE;
        w.noninteractive.bg_stroke = Stroke::new(1.5, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, FG);
        w.noninteractive.corner_radius = r;

        w.inactive.bg_fill = SURFACE_2;
        w.inactive.weak_bg_fill = SURFACE;
        w.inactive.bg_stroke = Stroke::new(2.0, BORDER);
        w.inactive.fg_stroke = Stroke::new(1.5, FG);
        w.inactive.corner_radius = r;

        w.hovered.bg_fill = SURFACE;
        w.hovered.weak_bg_fill = GREEN_50;
        w.hovered.bg_stroke = Stroke::new(2.0, GREEN_300);
        w.hovered.fg_stroke = Stroke::new(1.5, FG);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = GREEN_100;
        w.active.weak_bg_fill = GREEN_100;
        w.active.bg_stroke = Stroke::new(2.0, GREEN_500);
        w.active.fg_stroke = Stroke::new(1.5, GREEN_700);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;

        w.open.bg_fill = SURFACE;
        w.open.weak_bg_fill = SURFACE;
        w.open.bg_stroke = Stroke::new(2.0, GREEN_500);
        w.open.fg_stroke = Stroke::new(1.5, FG);
        w.open.corner_radius = r;
    });
}

/// The pale green backdrop with the soft diagonal stripes of the game's menus.
pub fn paint_backdrop(ui: &Ui, rect: Rect) {
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 0.0, BG);
    stripes(&p, rect, 22.0, Color32::from_white_alpha(110));
}

/// Diagonal (-45°) stripes `band` wide, every other band filled with `color`.
fn stripes(p: &egui::Painter, rect: Rect, band: f32, color: Color32) {
    let h = rect.height();
    let mut x = rect.left() - h;
    while x < rect.right() + band {
        let pts = vec![
            Pos2::new(x, rect.bottom()),
            Pos2::new(x + band, rect.bottom()),
            Pos2::new(x + band + h, rect.top()),
            Pos2::new(x + h, rect.top()),
        ];
        p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        x += band * 2.0;
    }
}

/// The striped green bar the game puts on top of menus and dialogs.
pub fn paint_title_bar(ui: &Ui, rect: Rect, corner: CornerRadius) {
    let p = ui.painter().with_clip_rect(rect);
    // Top-to-bottom gradient, green-500 → green-600.
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), GREEN_500);
    mesh.colored_vertex(rect.right_top(), GREEN_500);
    mesh.colored_vertex(rect.right_bottom(), GREEN_600);
    mesh.colored_vertex(rect.left_bottom(), GREEN_600);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    if corner == CornerRadius::ZERO {
        p.add(mesh);
    } else {
        p.rect_filled(rect, corner, GREEN_500);
    }
    stripes(&p, rect, 12.0, Color32::from_white_alpha(26));
}

/// White lettering with a green outline, like the game's logos.
pub fn outlined_text(ui: &Ui, pos: Pos2, text: &str, size: f32) -> Rect {
    let font = FontId::new(size, bold());
    let p = ui.painter();
    for d in [
        vec2(0.0, 2.0),
        vec2(2.0, 0.0),
        vec2(-2.0, 0.0),
        vec2(0.0, -1.0),
        vec2(1.5, 1.5),
        vec2(-1.5, 1.5),
    ] {
        p.text(pos + d, Align2::LEFT_TOP, text, font.clone(), GREEN_700);
    }
    p.text(pos, Align2::LEFT_TOP, text, font, Color32::WHITE)
}

/// A white rounded panel with a soft edge underneath.
pub fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(2.0, BORDER))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(16, 14))
        .shadow(Shadow {
            offset: [0, 2],
            blur: 0,
            spread: 0,
            color: BORDER,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    ui.add_space(12.0);
}

/// A section title: white text on a green pill.
pub fn section_title(ui: &mut Ui, text: &str) {
    let galley = WidgetText::from(bold_text(text, 13.5)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let size = galley.size() + vec2(28.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size + vec2(0.0, 2.0), Sense::hover());
    let pill = Rect::from_min_size(rect.min, size);
    let p = ui.painter();
    p.rect_filled(
        pill.translate(vec2(0.0, 2.0)),
        CornerRadius::same(99),
        GREEN_700,
    );
    p.rect_filled(pill, CornerRadius::same(99), GREEN_500);
    p.galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);
    ui.add_space(4.0);
}

pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).color(MUTED).size(13.0));
}

/// A yellow note box (UmaGluer's `.filter-warning`).
pub fn note(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(WARN_BG)
        .stroke(Stroke::new(2.0, WARN_BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().visuals.override_text_color = Some(WARN_FG);
            add(ui)
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// Glossy turf green with a white rim: the main action.
    Primary,
    /// White with a grey rim.
    Ghost,
}

/// A pill button sitting on a solid edge: lifts on hover, sinks into the edge when pressed.
pub fn button(ui: &mut Ui, kind: Btn, text: &str) -> Response {
    button_sized(ui, kind, text, 14.5, true)
}

pub fn small_button(ui: &mut Ui, kind: Btn, text: &str) -> Response {
    button_sized(ui, kind, text, 13.0, true)
}

pub fn button_enabled(ui: &mut Ui, kind: Btn, text: &str, enabled: bool) -> Response {
    button_sized(ui, kind, text, 14.5, enabled)
}

fn button_sized(ui: &mut Ui, kind: Btn, text: &str, size: f32, enabled: bool) -> Response {
    let (fill_top, fill_bottom, rim, edge, fg) = match kind {
        Btn::Primary => (
            GREEN_400,
            GREEN_600,
            Color32::WHITE,
            GREEN_700,
            Color32::WHITE,
        ),
        Btn::Ghost => (SURFACE, SURFACE, BORDER_STRONG, BORDER_STRONG, FG),
    };
    let galley = WidgetText::from(bold_text(text, size)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let pad = vec2(size * 1.1, size * 0.45);
    let edge_h = 3.0;
    let face = galley.size() + pad * 2.0;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(face + vec2(0.0, edge_h + 1.0), sense);
    if ui.is_rect_visible(rect) {
        let pressed = enabled && resp.is_pointer_button_down_on();
        let hovered = enabled && resp.hovered();
        let lift = if pressed {
            edge_h
        } else if hovered {
            -1.0
        } else {
            0.0
        };
        let face_rect = Rect::from_min_size(rect.min + vec2(0.0, 1.0 + lift), face);
        let r = CornerRadius::same(99);
        let alpha = if enabled { 1.0 } else { 0.45 };
        let a = |c: Color32| c.gamma_multiply(alpha);
        let p = ui.painter();
        if !pressed {
            p.rect_filled(face_rect.translate(vec2(0.0, edge_h)), r, a(edge));
        }
        // Vertical gradient face: two halves.
        let (top, bottom) = if hovered && kind == Btn::Ghost {
            (GREEN_50, GREEN_50)
        } else {
            (fill_top, fill_bottom)
        };
        p.rect_filled(face_rect, r, a(bottom));
        let upper = Rect::from_min_max(
            face_rect.min,
            Pos2::new(face_rect.max.x, face_rect.center().y + 2.0),
        );
        p.rect_filled(
            upper,
            CornerRadius {
                nw: 99,
                ne: 99,
                sw: 0,
                se: 0,
            },
            a(mix(top, bottom, 0.3)),
        );
        if kind == Btn::Primary {
            // Top gloss.
            let gloss = Rect::from_min_size(
                face_rect.min + vec2(face.y * 0.45, 2.0),
                vec2(face.x - face.y * 0.9, face.y * 0.38),
            );
            p.rect_filled(gloss, r, Color32::from_white_alpha((70.0 * alpha) as u8));
        }
        let rim_color = if hovered && kind == Btn::Ghost {
            GREEN_300
        } else {
            rim
        };
        p.rect_stroke(
            face_rect,
            r,
            Stroke::new(2.0, a(rim_color)),
            StrokeKind::Inside,
        );
        if kind == Btn::Primary {
            p.rect_stroke(
                face_rect.expand(0.5),
                r,
                Stroke::new(1.0, a(GREEN_600)),
                StrokeKind::Outside,
            );
        }
        let text_pos = face_rect.center() - galley.size() / 2.0;
        if kind == Btn::Primary {
            p.galley(
                text_pos + vec2(0.0, 1.0),
                galley.clone(),
                Color32::from_black_alpha((46.0 * alpha) as u8),
            );
        }
        p.galley(text_pos, galley, a(fg));
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A round "×" button, gray until hovered, then red.
pub fn close_button(ui: &mut Ui, tooltip: &str) -> Response {
    let d = 24.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(d, d + 2.0), Sense::click());
    let hovered = resp.hovered();
    let circle = Rect::from_min_size(rect.min, vec2(d, d));
    let c = circle.center();
    let p = ui.painter();
    let (fill, rim, edge, fg) = if hovered {
        (RED, Color32::WHITE, RED_DARK, Color32::WHITE)
    } else {
        (SURFACE, BORDER_STRONG, BORDER_STRONG, MUTED)
    };
    p.circle_filled(c + vec2(0.0, 2.0), d / 2.0, edge);
    p.circle_filled(c, d / 2.0, fill);
    p.circle_stroke(c, d / 2.0 - 1.0, Stroke::new(2.0, rim));
    let s = 4.0;
    let stroke = Stroke::new(2.2, fg);
    p.line_segment([c + vec2(-s, -s), c + vec2(s, s)], stroke);
    p.line_segment([c + vec2(-s, s), c + vec2(s, -s)], stroke);
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An on/off switch (UmaGluer's `input.switch`).
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let size = vec2(42.0, 24.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let p = ui.painter();
    let track = mix(Color32::from_rgb(0xdd, 0xd6, 0xcb), GREEN_500, t);
    p.rect_filled(rect, CornerRadius::same(99), track);
    let r = size.y / 2.0 - 3.0;
    let x = egui::lerp((rect.left() + 3.0 + r)..=(rect.right() - 3.0 - r), t);
    let knob = Pos2::new(x, rect.center().y);
    p.circle_filled(knob + vec2(0.0, 1.5), r, Color32::from_black_alpha(40));
    p.circle_filled(knob, r, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A star of the game's gold (on) or grey (off), `d` across.
pub fn paint_star(p: &egui::Painter, center: Pos2, d: f32, on: bool) {
    let (outer, inner, light) = if on {
        (
            Color32::from_rgb(0xcc, 0x8a, 0x10),
            GOLD,
            Color32::from_rgb(0xff, 0xe7, 0x76),
        )
    } else {
        (
            Color32::from_rgb(0xb0, 0xa6, 0x98),
            STAR_OFF,
            Color32::from_rgb(0xef, 0xea, 0xe4),
        )
    };
    let points = |r_out: f32| -> Vec<Pos2> {
        (0..10)
            .map(|i| {
                let a = std::f32::consts::PI * (i as f32) / 5.0 - std::f32::consts::FRAC_PI_2;
                let r = if i % 2 == 0 { r_out } else { r_out * 0.45 };
                center + vec2(a.cos(), a.sin()) * r
            })
            .collect()
    };
    let r = d / 2.0;
    // A star isn't convex: draw it as triangles fanned from the center.
    let fan = |pts: &[Pos2], color: Color32| {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, color);
        for &q in pts {
            mesh.colored_vertex(q, color);
        }
        for i in 0..pts.len() as u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % pts.len() as u32);
        }
        mesh
    };
    p.add(fan(&points(r), outer));
    p.add(fan(&points(r - 1.6), inner));
    // Lighter upper-left facets.
    let top = points(r - 1.6);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, light);
    mesh.colored_vertex(top[0], light);
    mesh.colored_vertex(top[9], light);
    mesh.colored_vertex(top[8], light);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}

/// 1…`max` stars to click, like UmaGluer's star picker.
pub fn star_picker(ui: &mut Ui, value: &mut i64, max: i64) -> Response {
    let d = 22.0;
    let (rect, mut resp) = ui.allocate_exact_size(
        vec2(d * max as f32 + 2.0 * (max - 1) as f32, d),
        Sense::click(),
    );
    let hover = resp
        .hover_pos()
        .map(|pos| (((pos.x - rect.left()) / (d + 2.0)).floor() as i64 + 1).clamp(1, max));
    if resp.clicked()
        && let Some(h) = hover
    {
        *value = h;
        resp.mark_changed();
    }
    let shown = hover.unwrap_or(*value);
    let p = ui.painter();
    for i in 0..max {
        let c = rect.left_center() + vec2(d / 2.0 + i as f32 * (d + 2.0), 0.0);
        let grow = if hover == Some(i + 1) { 2.0 } else { 0.0 };
        paint_star(p, c, d + grow, i < shown);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small colored tag ("BLUE", "PINK", "SKILL"…).
pub fn tag(ui: &mut Ui, text: &str, color: Color32) {
    let galley = WidgetText::from(bold_text(text.to_uppercase(), 10.5)).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let size = vec2((galley.size().x + 16.0).max(58.0), galley.size().y + 4.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(99), color);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// A rounded row tinted with `color` (spark rows, chips).
pub fn tinted(ui: &mut Ui, color: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(mix(color, Color32::WHITE, 0.92))
        .stroke(Stroke::new(2.0, mix(color, Color32::WHITE, 0.75)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin {
            left: 6,
            right: 8,
            top: 5,
            bottom: 5,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

/// A filled dot, for status lines (the default fonts have no "●").
pub fn dot(ui: &mut Ui, color: Color32, text: impl Into<WidgetText>) {
    ui.horizontal(|ui| {
        let size = ui.text_style_height(&TextStyle::Body);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), size * 0.32, Color32::WHITE);
        ui.painter()
            .circle_filled(rect.center(), size * 0.26, color);
        // Wrap: a long status line must not widen the window's layout (it can't be resized).
        ui.add(egui::Label::new(text).wrap());
    });
}
