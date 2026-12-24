//! RustPlayer-family design system: palette, pill toggles, segmented controls, hairline
//! dividers, borderless menu rows, modal primitives and Windows IME helpers.

use egui::{
    Align2, Color32, Context, CornerRadius, Event, FontId, Id, ImeEvent, Margin, Pos2, Rect,
    RichText, Sense, Shape, Stroke, StrokeKind, Vec2,
};

// Clean Flat Neutral Dark Mode Palette
pub const BG_CANVAS: Color32 = Color32::from_rgb(9, 9, 11);
pub const BG_DOCK: Color32 = Color32::from_rgb(24, 24, 27);
pub const BG_SURFACE: Color32 = Color32::from_rgb(34, 34, 38);
pub const BG_HOVER: Color32 = Color32::from_rgb(46, 46, 52);
pub const BG_ACTIVE: Color32 = Color32::from_rgb(60, 60, 68);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(48, 48, 54);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(244, 244, 245);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(161, 161, 170);
pub const TEXT_DISABLED: Color32 = Color32::from_rgb(92, 92, 100);
pub const ICON_ON_WHITE: Color32 = Color32::from_rgb(18, 18, 20);
pub const ACCENT_WHITE: Color32 = Color32::from_rgb(244, 244, 245);
pub const ACCENT_ERR: Color32 = Color32::from_rgb(248, 113, 113);
pub const ACCENT_UPDATE_BG: Color32 = Color32::from_rgb(17, 30, 54);
pub const ACCENT_UPDATE_HOVER: Color32 = Color32::from_rgb(24, 44, 78);
pub const ACCENT_UPDATE_FG: Color32 = Color32::from_rgb(96, 165, 250);
pub const ACCENT_UPDATE_FG_HOVER: Color32 = Color32::from_rgb(147, 197, 253);
pub const ACCENT_UPDATE_BORDER: Color32 = Color32::from_rgb(37, 99, 235);
pub const BG_MODAL: Color32 = Color32::from_rgb(20, 20, 24);
pub const DIVIDER_HAIRLINE: Color32 = Color32::from_rgb(40, 40, 46);
pub const TOGGLE_ON: Color32 = Color32::from_rgb(59, 130, 246);
pub const TOGGLE_OFF: Color32 = Color32::from_rgb(56, 56, 64);

pub fn centered_text_button(
    ui: &mut egui::Ui,
    size: Vec2,
    text: &str,
    font_size: f32,
    fill: Color32,
    hover_fill: Color32,
    text_color: Color32,
    stroke: Stroke,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if response.is_pointer_button_down_on() {
            BG_ACTIVE
        } else if response.hovered() {
            hover_fill
        } else {
            fill
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(6), bg);
        if stroke.width > 0.0 {
            painter.rect_stroke(rect, CornerRadius::same(6), stroke, StrokeKind::Inside);
        }
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(font_size),
            text_color,
        );
    }
    response
}

pub fn icon_button(
    ui: &mut egui::Ui,
    size: Vec2,
    tooltip: &str,
    active: bool,
    enabled: bool,
    draw_icon: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if !enabled {
            Color32::TRANSPARENT
        } else if active {
            BG_ACTIVE
        } else if response.hovered() {
            BG_HOVER
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::same(6), bg);
        }
        let col = if !enabled {
            TEXT_DISABLED
        } else if active || response.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        draw_icon(painter, rect.center(), col);
    }
    response.on_hover_text(tooltip)
}

pub fn draw_prev_track_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let bar = Rect::from_center_size(Pos2::new(c.x - 5.5, c.y), Vec2::new(2.0, 11.0));
    painter.rect_filled(bar, CornerRadius::same(1), col);
    let pts = vec![
        Pos2::new(c.x - 3.5, c.y),
        Pos2::new(c.x + 5.5, c.y - 5.5),
        Pos2::new(c.x + 5.5, c.y + 5.5),
    ];
    painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
}

pub fn draw_next_track_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let pts = vec![
        Pos2::new(c.x + 3.5, c.y),
        Pos2::new(c.x - 5.5, c.y - 5.5),
        Pos2::new(c.x - 5.5, c.y + 5.5),
    ];
    painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    let bar = Rect::from_center_size(Pos2::new(c.x + 5.5, c.y), Vec2::new(2.0, 11.0));
    painter.rect_filled(bar, CornerRadius::same(1), col);
}

pub fn draw_folder_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let body = Rect::from_center_size(Pos2::new(c.x, c.y + 1.0), Vec2::new(14.0, 10.0));
    painter.rect_stroke(
        body,
        CornerRadius::same(2),
        Stroke::new(1.4_f32, col),
        StrokeKind::Inside,
    );
    painter.line_segment(
        [
            Pos2::new(body.left() + 1.0, body.top()),
            Pos2::new(body.left() + 5.5, body.top()),
        ],
        Stroke::new(2.2_f32, col),
    );
}

pub fn draw_dots_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    for dx in [-4.5_f32, 0.0, 4.5] {
        painter.circle_filled(Pos2::new(c.x + dx, c.y), 1.5, col);
    }
}

pub fn draw_sidebar_toggle_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let box_rect = Rect::from_center_size(c, Vec2::new(15.0, 12.0));
    painter.rect_stroke(
        box_rect,
        CornerRadius::same(2),
        Stroke::new(1.4_f32, col),
        StrokeKind::Inside,
    );
    let split_x = box_rect.right() - 5.0;
    painter.line_segment(
        [
            Pos2::new(split_x, box_rect.top() + 1.0),
            Pos2::new(split_x, box_rect.bottom() - 1.0),
        ],
        Stroke::new(1.4_f32, col),
    );
}

pub fn apply_neutral_dark_theme(ctx: &Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_DOCK;
    visuals.panel_fill = BG_DOCK;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.selection.bg_fill = BG_ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_WHITE);
    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = BG_SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.active.bg_fill = BG_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_WHITE);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(150),
    };
    ctx.set_visuals(visuals);
}

pub fn modal_card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_MODAL)
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 64)))
        .inner_margin(Margin::same(20))
        .shadow(egui::Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 0,
            color: Color32::from_black_alpha(175),
        })
}

/// Dim translucent backdrop behind modals. Returns `true` if clicked (when `dismissible`).
pub fn draw_modal_backdrop(ctx: &Context, id_salt: &str, dismissible: bool) -> bool {
    let mut clicked = false;
    let screen = ctx.screen_rect();
    egui::Area::new(Id::new(id_salt))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 145),
            );
            if dismissible && resp.clicked() {
                clicked = true;
            }
        });
    clicked
}

pub fn modal_close_button(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if enabled && resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(6), BG_HOVER);
        }
        let col = if !enabled {
            TEXT_DISABLED
        } else if resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let c = rect.center();
        let d = 4.5;
        let st = Stroke::new(1.5_f32, col);
        p.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], st);
        p.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], st);
    }
    resp
}

pub fn draw_up_arrow_icon(p: &egui::Painter, c: Pos2, half: f32, col: Color32) {
    let st = Stroke::new(1.7_f32, col);
    let top = Pos2::new(c.x, c.y - half);
    let bot = Pos2::new(c.x, c.y + half);
    p.line_segment([bot, top], st);
    p.line_segment([top, Pos2::new(c.x - half * 0.72, c.y - half * 0.12)], st);
    p.line_segment([top, Pos2::new(c.x + half * 0.72, c.y - half * 0.12)], st);
}

pub fn draw_inline_pill(ui: &mut egui::Ui, text: &str, fill: Color32, fg: Color32, border: Color32) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(11.5).strong().color(fg));
        });
}

pub fn rounded_action_button(
    ui: &mut egui::Ui,
    size: Vec2,
    text: &str,
    font_size: f32,
    bold: bool,
    fill: Color32,
    hover_fill: Color32,
    text_color: Color32,
    stroke: Stroke,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let bg = if !enabled {
            fill
        } else if response.is_pointer_button_down_on() {
            if fill == ACCENT_UPDATE_FG {
                TOGGLE_ON
            } else {
                BG_ACTIVE
            }
        } else if response.hovered() {
            hover_fill
        } else {
            fill
        };
        let fg = if enabled && response.hovered() && text_color == TEXT_SECONDARY {
            TEXT_PRIMARY
        } else {
            text_color
        };
        let painter = ui.painter();
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::same(8), bg);
        }
        if stroke.width > 0.0 {
            let border = if enabled && response.hovered() {
                Stroke::new(stroke.width, Color32::from_rgb(82, 82, 92))
            } else {
                stroke
            };
            painter.rect_stroke(rect, CornerRadius::same(8), border, StrokeKind::Inside);
        }
        let mut job = egui::text::LayoutJob::default();
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(font_size),
                color: fg,
                ..Default::default()
            },
        );
        let galley = painter.layout_job(job);
        let pos = Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(pos, galley.clone(), fg);
        if bold {
            // Crisp faux-medium pass (0.35px horizontal offset) for clear CTA hierarchy
            painter.galley(Pos2::new(pos.x + 0.35, pos.y), galley, fg);
        }
    }
    response
}

/// Sleek capsule notification pill for the bottom dock (`↑ v0.4.1`).
pub fn update_dock_pill(ui: &mut egui::Ui, tag_name: &str, compact: bool) -> egui::Response {
    let painter = ui.painter();
    let font = FontId::monospace(11.0);
    let galley = if compact {
        None
    } else {
        Some(painter.layout_no_wrap(tag_name.to_string(), font, ACCENT_UPDATE_FG))
    };
    let pill_h = 26.0;
    let pill_w = match galley.as_ref() {
        Some(g) => (28.0 + g.size().x + 11.0).clamp(72.0, 124.0),
        None => 28.0,
    };

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hovered = resp.hovered();
        let bg = if resp.is_pointer_button_down_on() {
            Color32::from_rgb(30, 56, 98)
        } else if hovered {
            ACCENT_UPDATE_HOVER
        } else {
            ACCENT_UPDATE_BG
        };
        let border = if hovered {
            ACCENT_UPDATE_FG
        } else {
            ACCENT_UPDATE_BORDER
        };
        let radius = CornerRadius::same(13);
        p.rect_filled(rect, radius, bg);
        p.rect_stroke(rect, radius, Stroke::new(1.0_f32, border), StrokeKind::Inside);

        if let Some(g) = galley {
            let icon_center = Pos2::new(rect.left() + 14.0, rect.center().y);
            draw_up_arrow_icon(p, icon_center, 4.2, ACCENT_UPDATE_FG);
            let text_pos = Pos2::new(
                rect.left() + 24.0,
                rect.center().y - g.size().y * 0.5,
            );
            p.galley(text_pos, g, ACCENT_UPDATE_FG);
        } else {
            draw_up_arrow_icon(p, rect.center(), 4.5, ACCENT_UPDATE_FG);
        }
    }
    resp
}

pub fn menu_section_label(ui: &mut egui::Ui, label: &str) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(
            RichText::new(label)
                .size(10.0)
                .strong()
                .color(Color32::from_rgb(118, 118, 128)),
        );
    });
    ui.add_space(1.0);
}

pub fn menu_divider(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, DIVIDER_HAIRLINE);
    ui.add_space(4.0);
}

/// Full-width hoverable row with a crisp macOS/iOS-style pill toggle switch on the right.
pub fn menu_toggle_row(ui: &mut egui::Ui, label: &str, value: &mut bool, tooltip: &str) -> bool {
    let row_h = 29.0;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *value = !*value;
        changed = true;
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(6), BG_HOVER);
        }
        let text_col = if resp.hovered() {
            TEXT_PRIMARY
        } else {
            Color32::from_rgb(228, 228, 232)
        };
        let galley = p.layout_no_wrap(label.to_string(), FontId::proportional(12.2), text_col);
        p.galley(
            Pos2::new(rect.left() + 7.0, rect.center().y - galley.size().y * 0.5),
            galley,
            text_col,
        );

        // Pill toggle switch (32 x 17)
        let sw_w = 32.0;
        let sw_h = 17.0;
        let sw_rect = Rect::from_min_size(
            Pos2::new(rect.right() - sw_w - 6.0, rect.center().y - sw_h * 0.5),
            Vec2::new(sw_w, sw_h),
        );
        let track_col = if *value { TOGGLE_ON } else { TOGGLE_OFF };
        p.rect_filled(sw_rect, CornerRadius::same(9), track_col);

        let thumb_r = 6.2;
        let thumb_x = if *value {
            sw_rect.right() - thumb_r - 2.4
        } else {
            sw_rect.left() + thumb_r + 2.4
        };
        let thumb_col = if *value {
            Color32::WHITE
        } else {
            Color32::from_rgb(196, 196, 204)
        };
        p.circle_filled(Pos2::new(thumb_x, sw_rect.center().y), thumb_r, thumb_col);
    }

    let _ = resp.on_hover_text(tooltip);
    changed
}

/// Full-width borderless menu action row with optional right-aligned subtle hint.
pub fn menu_action_row(
    ui: &mut egui::Ui,
    label: &str,
    right_hint: Option<&str>,
    fg_override: Option<Color32>,
    enabled: bool,
) -> egui::Response {
    let row_h = 28.0;
    let w = ui.available_width();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if enabled {
            if resp.is_pointer_button_down_on() {
                p.rect_filled(rect, CornerRadius::same(6), BG_ACTIVE);
            } else if resp.hovered() {
                p.rect_filled(rect, CornerRadius::same(6), BG_HOVER);
            }
        }
        let fg = fg_override.unwrap_or_else(|| {
            if !enabled {
                TEXT_DISABLED
            } else if resp.hovered() {
                TEXT_PRIMARY
            } else {
                Color32::from_rgb(228, 228, 232)
            }
        });
        let galley = p.layout_no_wrap(label.to_string(), FontId::proportional(12.2), fg);
        p.galley(
            Pos2::new(rect.left() + 7.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );

        if let Some(hint) = right_hint {
            let hint_col = if fg_override.is_some() {
                fg
            } else {
                TEXT_DISABLED
            };
            let hg = p.layout_no_wrap(hint.to_string(), FontId::monospace(11.0), hint_col);
            p.galley(
                Pos2::new(
                    rect.right() - hg.size().x - 8.0,
                    rect.center().y - hg.size().y * 0.5,
                ),
                hg,
                hint_col,
            );
        }
    }
    resp
}

/// Highlighted blue-tinted row inside the `•••` menu when an update is available.
pub fn menu_update_highlight_row(ui: &mut egui::Ui, label: &str, tag: &str) -> egui::Response {
    let row_h = 30.0;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if resp.hovered() {
            ACCENT_UPDATE_HOVER
        } else {
            ACCENT_UPDATE_BG
        };
        let border = if resp.hovered() {
            ACCENT_UPDATE_FG
        } else {
            ACCENT_UPDATE_BORDER
        };
        p.rect_filled(rect, CornerRadius::same(7), bg);
        p.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );

        let icon_c = Pos2::new(rect.left() + 14.0, rect.center().y);
        draw_up_arrow_icon(p, icon_c, 4.2, ACCENT_UPDATE_FG);

        let lg = p.layout_no_wrap(
            label.to_string(),
            FontId::proportional(12.2),
            ACCENT_UPDATE_FG,
        );
        p.galley(
            Pos2::new(rect.left() + 25.0, rect.center().y - lg.size().y * 0.5),
            lg,
            ACCENT_UPDATE_FG,
        );

        let tg = p.layout_no_wrap(tag.to_string(), FontId::monospace(10.5), ICON_ON_WHITE);
        let pill_w = tg.size().x + 12.0;
        let pill_h = 18.0;
        let pill_rect = Rect::from_min_size(
            Pos2::new(rect.right() - pill_w - 6.0, rect.center().y - pill_h * 0.5),
            Vec2::new(pill_w, pill_h),
        );
        p.rect_filled(pill_rect, CornerRadius::same(9), ACCENT_UPDATE_FG);
        p.galley(
            Pos2::new(
                pill_rect.center().x - tg.size().x * 0.5,
                pill_rect.center().y - tg.size().y * 0.5,
            ),
            tg,
            ICON_ON_WHITE,
        );
    }
    resp
}

/// Compact segmented pill tray (used for Language JA|EN and Skip presets 1s|3s|5s|10s).
pub fn menu_segmented_control(
    ui: &mut egui::Ui,
    labels: &[&str],
    selected: usize,
    total_width: f32,
    height: f32,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let (tray_rect, _) = ui.allocate_exact_size(Vec2::new(total_width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(tray_rect, CornerRadius::same(6), BG_CANVAS);
    p.rect_stroke(
        tray_rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        StrokeKind::Inside,
    );

    let inner = tray_rect.shrink(2.0);
    let seg_w = inner.width() / labels.len() as f32;
    let mut clicked_idx = None;

    for (i, &lbl) in labels.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(inner.left() + seg_w * i as f32, inner.top()),
            Vec2::new(seg_w, inner.height()),
        );
        let resp = ui.interact(
            seg_rect,
            ui.id().with(("seg_item", lbl, i)),
            Sense::click(),
        );
        if resp.clicked() {
            clicked_idx = Some(i);
        }
        let active = i == selected;
        if active {
            p.rect_filled(seg_rect, CornerRadius::same(4), BG_ACTIVE);
        } else if resp.hovered() {
            p.rect_filled(seg_rect, CornerRadius::same(4), BG_SURFACE);
        }
        let col = if active {
            TEXT_PRIMARY
        } else if resp.hovered() {
            Color32::from_rgb(212, 212, 220)
        } else {
            TEXT_SECONDARY
        };
        p.text(
            seg_rect.center(),
            Align2::CENTER_CENTER,
            lbl,
            FontId::proportional(11.0),
            col,
        );
    }

    clicked_idx
}

/// Convert GitHub Markdown release notes into clean UI lines, hiding raw checksum blocks
/// (which are already verified automatically and shown via the `SHA-256 ✓` badge).
pub fn clean_release_notes(raw: &str) -> Vec<ReleaseNoteLine> {
    let mut out = Vec::new();
    let mut skip_section = false;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("### ") {
            let h = strip_inline_md(heading.trim());
            let lower = h.to_ascii_lowercase();
            if lower.contains("checksum") || lower.contains("sha-256") || lower.contains("sha256") {
                skip_section = true;
                continue;
            }
            skip_section = false;
            out.push(ReleaseNoteLine::Heading(h));
            continue;
        }
        if skip_section {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("exe-sha-256") || lower.contains("exe-sha256") {
            continue;
        }
        // Skip redundant top banner line like "RustViewer v0.4.1 (Windows x64 Portable)"
        if out.is_empty() && trimmed.starts_with("RustViewer v") {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let clean = strip_inline_md(rest.trim());
            if !clean.is_empty() {
                out.push(ReleaseNoteLine::Bullet(clean));
            }
        } else {
            let clean = strip_inline_md(trimmed);
            if !clean.is_empty() {
                out.push(ReleaseNoteLine::Text(clean));
            }
        }
    }
    out
}

pub fn strip_inline_md(s: &str) -> String {
    s.replace("**", "").replace('`', "")
}

/// Filter out stale `Preedit` / `Commit` events produced asynchronously right after a forced
/// `ImmNotifyIME(CPS_COMPLETE)` so they cannot overwrite or delete a newly clicked cursor/selection.
/// Ends discarding as soon as `ImeEvent::Disabled` (old session closed) or `ImeEvent::Enabled`
/// (fresh composition started) is observed.
pub fn filter_stale_ime_events(events: &mut Vec<Event>, discarding: &mut bool) {
    let mut kept = Vec::with_capacity(events.len());
    for ev in events.drain(..) {
        if *discarding {
            match &ev {
                Event::Ime(ImeEvent::Enabled) => {
                    *discarding = false;
                    kept.push(ev);
                }
                Event::Ime(ImeEvent::Disabled) => {
                    *discarding = false;
                    kept.push(ev);
                }
                Event::Ime(ImeEvent::Preedit(s)) if !s.is_empty() => {
                    *discarding = false;
                    kept.push(ev);
                }
                Event::Ime(ImeEvent::Preedit(_)) | Event::Ime(ImeEvent::Commit(_)) => {
                    // Drop stale empty-preedit / commit events for the old cursor location
                }
                _ => kept.push(ev),
            }
        } else {
            kept.push(ev);
        }
    }
    *events = kept;
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReleaseNoteLine {
    Heading(String),
    Bullet(String),
    Text(String),
}

/// Finalize (commit & close) any active Windows IME composition on the current window.
#[cfg(target_os = "windows")]
pub fn complete_windows_ime_composition() {
    const NI_COMPOSITIONSTR: u32 = 0x0015;
    const CPS_COMPLETE: u32 = 0x0001;

    #[link(name = "user32")]
    extern "system" {
        fn GetFocus() -> isize;
        fn GetActiveWindow() -> isize;
        fn GetForegroundWindow() -> isize;
    }

    #[link(name = "imm32")]
    extern "system" {
        fn ImmGetContext(hwnd: isize) -> isize;
        fn ImmNotifyIME(himc: isize, dw_action: u32, dw_index: u32, dw_value: u32) -> i32;
        fn ImmReleaseContext(hwnd: isize, himc: isize) -> i32;
    }

    unsafe {
        let mut hwnd = GetFocus();
        if hwnd == 0 {
            hwnd = GetActiveWindow();
        }
        if hwnd == 0 {
            hwnd = GetForegroundWindow();
        }
        if hwnd == 0 {
            return;
        }
        let himc = ImmGetContext(hwnd);
        if himc != 0 {
            ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
            ImmReleaseContext(hwnd, himc);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn complete_windows_ime_composition() {}

// ---------------------------------------------------------------------------
// RustViewer-specific vector icons
// ---------------------------------------------------------------------------

/// Quarter-circle arrow: counter-clockwise when `clockwise == false`.
pub fn draw_rotate_icon(p: &egui::Painter, c: Pos2, col: Color32, clockwise: bool) {
    let st = Stroke::new(1.5_f32, col);
    let r = 6.0_f32;
    let n = 14;
    // Arc from 200° to 470° (270° sweep), mirrored for CCW.
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let ang = (-200.0_f32 + 270.0 * t).to_radians();
        let x = if clockwise { ang.cos() } else { -ang.cos() };
        pts.push(Pos2::new(c.x + r * x, c.y + r * ang.sin()));
    }
    let tip = *pts.last().unwrap_or(&c);
    p.add(Shape::line(pts, st));
    let dir = if clockwise { 1.0 } else { -1.0 };
    let head = vec![
        Pos2::new(tip.x - 3.6 * dir, tip.y - 2.6),
        Pos2::new(tip.x + 1.2 * dir, tip.y + 0.6),
        Pos2::new(tip.x - 3.2 * dir, tip.y + 3.4),
    ];
    p.add(Shape::convex_polygon(head, col, Stroke::NONE));
}

/// 2x2 checkerboard glyph for the transparency toggle.
pub fn draw_checker_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = 5.5;
    let r = Rect::from_center_size(c, Vec2::splat(s * 2.0));
    p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.3_f32, col), StrokeKind::Inside);
    p.rect_filled(Rect::from_min_size(r.min, Vec2::splat(s)), CornerRadius::ZERO, col);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(r.min.x + s, r.min.y + s), Vec2::splat(s)),
        CornerRadius::ZERO,
        col,
    );
}

pub fn draw_play_icon(p: &egui::Painter, c: Pos2, col: Color32, playing: bool) {
    if playing {
        for dx in [-3.0_f32, 3.0] {
            p.rect_filled(
                Rect::from_center_size(Pos2::new(c.x + dx, c.y), Vec2::new(2.6, 11.0)),
                CornerRadius::same(1),
                col,
            );
        }
    } else {
        let pts = vec![
            Pos2::new(c.x - 4.0, c.y - 6.0),
            Pos2::new(c.x - 4.0, c.y + 6.0),
            Pos2::new(c.x + 6.0, c.y),
        ];
        p.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    }
}

/// Eyedropper / pixel color picker icon.
pub fn draw_eyedropper_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let st = Stroke::new(1.5_f32, col);
    // Diagonal barrel + tip (bottom-left) + bulb (top-right)
    p.line_segment([Pos2::new(c.x - 5.5, c.y + 5.5), Pos2::new(c.x + 2.0, c.y - 2.0)], st);
    p.line_segment([Pos2::new(c.x - 0.5, c.y - 4.5), Pos2::new(c.x + 4.5, c.y + 0.5)], st);
    p.circle_filled(Pos2::new(c.x + 4.2, c.y - 4.2), 2.5, col);
    p.circle_filled(Pos2::new(c.x - 5.8, c.y + 5.8), 1.2, col);
}

/// Split / 2-image compare icon.
pub fn draw_compare_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let st = Stroke::new(1.4_f32, col);
    let r = Rect::from_center_size(c, Vec2::new(13.0, 11.0));
    p.rect_stroke(r, CornerRadius::same(2), st, StrokeKind::Inside);
    p.line_segment(
        [Pos2::new(c.x, r.top() - 1.5), Pos2::new(c.x, r.bottom() + 1.5)],
        Stroke::new(1.6_f32, col),
    );
    // Subtle filled left half indicator
    let left = Rect::from_min_max(Pos2::new(r.left() + 2.0, r.top() + 2.0), Pos2::new(c.x - 1.5, r.bottom() - 2.0));
    p.rect_filled(left, CornerRadius::same(1), col.linear_multiply(0.45));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_ime_events_are_dropped_until_disabled_or_new_enabled() {
        let mut events = vec![
            Event::Ime(ImeEvent::Preedit(String::new())),
            Event::Ime(ImeEvent::Commit("テスト".into())),
            Event::Ime(ImeEvent::Disabled),
            Event::Ime(ImeEvent::Enabled),
            Event::Ime(ImeEvent::Preedit("あ".into())),
        ];
        let mut discarding = true;
        filter_stale_ime_events(&mut events, &mut discarding);
        assert!(!discarding);
        assert_eq!(events.len(), 3);
        assert!(matches!(events[0], Event::Ime(ImeEvent::Disabled)));
        assert!(matches!(events[1], Event::Ime(ImeEvent::Enabled)));
        assert!(matches!(&events[2], Event::Ime(ImeEvent::Preedit(s)) if s == "あ"));

        let mut events2 = vec![
            Event::Ime(ImeEvent::Preedit(String::new())),
            Event::Ime(ImeEvent::Enabled),
            Event::Ime(ImeEvent::Preedit("新".into())),
        ];
        let mut discarding2 = true;
        filter_stale_ime_events(&mut events2, &mut discarding2);
        assert!(!discarding2);
        assert_eq!(events2.len(), 2);
        assert!(matches!(events2[0], Event::Ime(ImeEvent::Enabled)));
    }

    #[test]
    fn clean_release_notes_strips_markdown_and_checksums() {
        let raw = "\
RustViewer v0.1.0 (Windows x64 Portable)

### What's New in v0.1.0
- **Instant prefetch**: next 2 + previous 1 in `•••`
  - Supports 1-click restart

### Checksums (SHA-256)
- `RustViewer-v0.1.0-win-x64.zip`: `abcd`
- EXE-SHA-256: `1234`
";
        let lines = clean_release_notes(raw);
        assert_eq!(
            lines,
            vec![
                ReleaseNoteLine::Heading("What's New in v0.1.0".to_string()),
                ReleaseNoteLine::Bullet("Instant prefetch: next 2 + previous 1 in ••• ".trim_end().to_string()),
                ReleaseNoteLine::Bullet("Supports 1-click restart".to_string()),
            ]
        );
    }
}
