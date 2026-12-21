//! Colours, fonts and widgets of the VoxForge window: forge-dark surfaces with an ember accent.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::*;
use std::sync::{Arc, OnceLock};

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x10, 0x15);
pub const SIDE: Color32 = Color32::from_rgb(0x14, 0x15, 0x1C);
pub const PANEL: Color32 = Color32::from_rgb(0x1A, 0x1C, 0x24);
pub const PANEL2: Color32 = Color32::from_rgb(0x23, 0x26, 0x31);
pub const LINE: Color32 = Color32::from_rgb(0x2E, 0x32, 0x41);
pub const TEXT: Color32 = Color32::from_rgb(0xEC, 0xED, 0xF2);
pub const MUTED: Color32 = Color32::from_rgb(0x8E, 0x94, 0xA7);
pub const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x1A);
pub const OK: Color32 = Color32::from_rgb(0x4C, 0xD0, 0x8A);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xC2, 0x4B);
pub const DANGER: Color32 = Color32::from_rgb(0xE5, 0x48, 0x4D);
/// Text on an ember background.
pub const ON_EMBER: Color32 = Color32::from_rgb(0x1A, 0x10, 0x06);
pub const HOVER: Color32 = Color32::from_rgba_premultiplied(0x14, 0x14, 0x14, 0x14);

/// Glyphs of the Windows icon font.
pub mod icon {
    pub const VOICE: &str = "\u{E720}";
    pub const EFFECTS: &str = "\u{E9E9}";
    pub const SOUNDS: &str = "\u{E8D6}";
    pub const GLOBE: &str = "\u{E774}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const STOP: &str = "\u{E71A}";
    pub const PLUS: &str = "\u{E710}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const PEN: &str = "\u{E70F}";
    pub const BIN: &str = "\u{E74D}";
    pub const VOLUME: &str = "\u{E767}";
    pub const LINK: &str = "\u{E71B}";
    pub const SEARCH: &str = "\u{E721}";
    pub const BACK: &str = "\u{E72B}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const CHECK: &str = "\u{E73E}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const WAITING: &str = "\u{E895}";
    pub const FAILED: &str = "\u{E783}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const CLOSE: &str = "\u{E8BB}";
}

// ---------------------------------------------------------------- fonts and style

#[derive(Clone, Copy)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
    Icon,
}

pub fn font(size: f32, weight: Weight) -> FontId {
    let name = match weight {
        Weight::Regular => return FontId::proportional(size),
        Weight::Semibold => "semibold",
        Weight::Bold => "bold",
        Weight::Icon => "icons",
    };
    FontId::new(size, FontFamily::Name(name.into()))
}

/// Uses the fonts of the user's own Windows, mapped from their files: nothing is shipped or copied.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let folder = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut load = |file: &str| {
        let file_handle = std::fs::File::open(folder.join(file)).ok()?;
        // The fonts stay in use until the app ends.
        let data: &'static [u8] = Box::leak(Box::new(unsafe { memmap2::Mmap::map(&file_handle) }.ok()?));
        fonts.font_data.insert(file.into(), Arc::new(FontData::from_static(data)));
        Some(file.to_string())
    };
    let (regular, semibold, bold) = (load("segoeui.ttf"), load("seguisb.ttf"), load("segoeuib.ttf"));
    let icons = load("SegoeIcons.ttf").or_else(|| load("segmdl2.ttf"));
    // Sound names come from the whole world: symbols, Japanese, Korean, Chinese.
    let others: Vec<String> = ["seguisym.ttf", "YuGothM.ttc", "malgun.ttf", "msyh.ttc"].into_iter().filter_map(load).collect();

    let built_in = fonts.families[&FontFamily::Proportional].clone();
    let family = |first: &Option<String>| {
        let chain = first.iter().chain(regular.iter()).chain(&others).chain(&built_in);
        let mut unique: Vec<String> = Vec::new();
        chain.for_each(|f| {
            if !unique.contains(f) {
                unique.push(f.clone());
            }
        });
        unique
    };
    let families = [
        (FontFamily::Proportional, family(&regular)),
        (FontFamily::Name("semibold".into()), family(&semibold)),
        (FontFamily::Name("bold".into()), family(&bold)),
        (FontFamily::Name("icons".into()), family(&icons)),
    ];
    fonts.families.extend(families);
    fonts
}

/// Small pictures stretched over shapes to fill them with a gradient.
struct Gradients {
    ember: TextureHandle,
    selected: TextureHandle,
    meter: TextureHandle,
}

static GRADIENTS: OnceLock<Gradients> = OnceLock::new();

#[derive(Clone, Copy)]
pub enum Fill {
    Ember,
    Selected,
    /// Green to red, over the width of the whole meter.
    Meter,
}

fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    let part = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(part(from.r(), to.r()), part(from.g(), to.g()), part(from.b(), to.b()))
}

const GRADIENT_SIZE: usize = 64;

pub fn install(ctx: &Context) {
    let picture = |name: &str, color: &dyn Fn(f32, f32) -> Color32| {
        let at = |i: usize| i as f32 / (GRADIENT_SIZE - 1) as f32;
        let pixels = (0..GRADIENT_SIZE * GRADIENT_SIZE).map(|i| color(at(i % GRADIENT_SIZE), at(i / GRADIENT_SIZE))).collect();
        ctx.load_texture(name, ColorImage::new([GRADIENT_SIZE; 2], pixels), TextureOptions::LINEAR)
    };
    let diagonal = |from, to| move |x: f32, y: f32| mix(from, to, (x + y) / 2.0);
    let _ = GRADIENTS.set(Gradients {
        ember: picture("ember", &diagonal(Color32::from_rgb(0xFF, 0xB3, 0x47), Color32::from_rgb(0xFF, 0x5A, 0x1F))),
        selected: picture("selected", &diagonal(Color32::from_rgb(0x3A, 0x2A, 0x1E), Color32::from_rgb(0x26, 0x1D, 0x19))),
        meter: picture("meter", &|x, _| {
            if x < 0.7 {
                mix(OK, WARN, x / 0.7)
            } else {
                mix(WARN, Color32::from_rgb(0xFF, 0x4D, 0x4D), (x - 0.7) / 0.3)
            }
        }),
    });

    ctx.set_fonts(fonts());
    ctx.set_theme(Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, font(11.5, Weight::Regular)),
            (TextStyle::Body, font(13.0, Weight::Regular)),
            (TextStyle::Button, font(13.0, Weight::Regular)),
            (TextStyle::Heading, font(26.0, Weight::Bold)),
            (TextStyle::Monospace, font(13.0, Weight::Regular)),
        ]
        .into();
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.5;
        let spacing = &mut style.spacing;
        spacing.item_spacing = Vec2::ZERO;
        spacing.button_padding = vec2(12.0, 8.0);
        spacing.menu_margin = Margin::same(5);
        spacing.tooltip_width = 360.0;
        spacing.scroll = style::ScrollStyle { bar_width: 7.0, floating_width: 4.0, ..style::ScrollStyle::floating() };

        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(TEXT);
        visuals.panel_fill = BG;
        visuals.window_fill = PANEL2;
        visuals.window_stroke = Stroke::new(1.0, LINE);
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.extreme_bg_color = PANEL2;
        visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        visuals.selection.stroke = Stroke::new(1.0, ACCENT);
        visuals.text_cursor.stroke = Stroke::new(1.5, TEXT);
        let widgets = &mut visuals.widgets;
        for (look, fill, line) in [
            (&mut widgets.noninteractive, PANEL2, LINE),
            (&mut widgets.inactive, PANEL2, LINE),
            (&mut widgets.hovered, LINE, Color32::from_rgb(0x5A, 0x3D, 0x2A)),
            (&mut widgets.active, LINE, ACCENT),
            (&mut widgets.open, PANEL2, ACCENT),
        ] {
            look.bg_fill = fill;
            look.weak_bg_fill = fill;
            look.bg_stroke = Stroke::new(1.0, line);
            look.fg_stroke = Stroke::new(1.5, MUTED);
            look.corner_radius = CornerRadius::same(9);
            look.expansion = 0.0;
        }
    });
}

// ---------------------------------------------------------------- painting

pub fn fill(painter: &Painter, rect: Rect, radius: f32, fill: Fill, opacity: f32) {
    fill_part(painter, rect, radius, fill, opacity, 1.0);
}

/// Fills a shape with the left part of a gradient, as `share` of its width.
fn fill_part(painter: &Painter, rect: Rect, radius: f32, fill: Fill, opacity: f32, share: f32) {
    let Some(gradients) = GRADIENTS.get() else { return };
    let texture = match fill {
        Fill::Ember => &gradients.ember,
        Fill::Selected => &gradients.selected,
        Fill::Meter => &gradients.meter,
    };
    let edge = 0.5 / GRADIENT_SIZE as f32;
    let uv = Rect::from_min_max(pos2(edge, edge), pos2(edge + (1.0 - 2.0 * edge) * share, 1.0 - edge));
    let shape = epaint::RectShape::filled(rect, radius, Color32::WHITE.gamma_multiply(opacity));
    painter.add(shape.with_texture(texture.id(), uv));
}

fn outline(painter: &Painter, rect: Rect, radius: f32, width: f32, color: Color32) {
    painter.rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
}

/// Lays out text cut with "…" past `max_rows`.
pub fn layout(ctx: &Context, text: &str, font: FontId, color: Color32, max_width: f32, max_rows: usize) -> Arc<Galley> {
    let job = LayoutJob {
        wrap: TextWrapping { max_width, max_rows, break_anywhere: max_rows == 1, ..Default::default() },
        ..LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color))
    };
    ctx.fonts_mut(|f| f.layout_job(job))
}

/// Draws text at a point of a rectangle, such as its left centre.
pub fn text_in(ui: &Ui, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32, max_rows: usize) -> Rect {
    let galley = layout(ui.ctx(), text, font, color, rect.width(), max_rows);
    let at = align.align_size_within_rect(galley.size(), rect);
    ui.painter().galley(at.min, galley, color);
    at
}

/// The VoxForge logo: an ember tile holding a sound wave struck like an anvil spark.
pub fn logo(painter: &Painter, rect: Rect) {
    let scale = rect.width() / 48.0;
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
    fill(painter, rect, 8.0 * scale, Fill::Ember, 1.0);
    let wave = [(7, 26), (13, 26), (16, 17), (20, 35), (24, 10), (28, 38), (32, 19), (35, 26), (41, 26)];
    painter.line(wave.iter().map(|(x, y)| at(*x as f32, *y as f32)).collect(), Stroke::new(3.4 * scale, ON_EMBER));
    let spark = [(38.0, 6.0), (39.5, 10.0), (43.5, 11.5), (39.5, 13.0), (38.0, 17.0), (36.5, 13.0), (32.5, 11.5), (36.5, 10.0)];
    let mut mesh = Mesh::default();
    mesh.colored_vertex(at(38.0, 11.5), Color32::from_rgb(0xFF, 0xF4, 0xE0));
    for (i, (x, y)) in spark.iter().enumerate() {
        mesh.colored_vertex(at(*x, *y), Color32::from_rgb(0xFF, 0xF4, 0xE0));
        mesh.add_triangle(0, i as u32 + 1, (i as u32 + 1) % 8 + 1);
    }
    painter.add(mesh);
}

/// 0..1, smoothly following a hover or a selection.
fn ease(ui: &Ui, response: &Response, what: &str, on: bool, seconds: f32) -> f32 {
    ui.ctx().animate_bool_with_time_and_easing(response.id.with(what), on, seconds, emath::easing::cubic_out)
}

fn hover(ui: &Ui, response: &Response) -> f32 {
    ease(ui, response, "hover", response.hovered(), 0.15)
}

/// The shape of a pressed button shrinks a little.
fn pressed(ui: &Ui, response: &Response, rect: Rect, by: f32) -> Rect {
    let press = ease(ui, response, "press", response.is_pointer_button_down_on(), 0.09);
    rect.shrink2(rect.size() * by / 2.0 * press)
}

// ---------------------------------------------------------------- text

pub fn label(ui: &mut Ui, text: impl Into<String>, size: f32, weight: Weight, color: Color32) -> Response {
    ui.add(Label::new(RichText::new(text).font(font(size, weight)).color(color)).wrap())
}

/// Small explanation under a setting.
pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.add(Label::new(RichText::new(text).size(11.5).line_height(Some(17.0)).color(MUTED)).wrap());
}

pub fn section(ui: &mut Ui, text: &str) {
    label(ui, text, 15.0, Weight::Semibold, TEXT);
}

// ---------------------------------------------------------------- buttons

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    Primary,
    Ghost,
}

pub struct Button<'a> {
    icon: &'a str,
    text: &'a str,
    kind: Kind,
    size: f32,
    padding: Vec2,
    min_width: f32,
    left: bool,
    enabled: bool,
    tip: &'a str,
    color: Option<Color32>,
}

pub fn button<'a>(icon: &'a str, text: &'a str) -> Button<'a> {
    Button {
        icon,
        text,
        kind: Kind::Normal,
        size: 13.0,
        padding: vec2(14.0, 8.0),
        min_width: 0.0,
        left: false,
        enabled: true,
        tip: "",
        color: None,
    }
}

impl<'a> Button<'a> {
    pub fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self.padding = vec2(16.0, 9.0);
        self
    }

    pub fn ghost(mut self) -> Self {
        self.kind = Kind::Ghost;
        self.padding = vec2(10.0, 7.0);
        self
    }

    pub fn small(mut self) -> Self {
        self.size = 12.0;
        self.padding = vec2(12.0, 6.0);
        self
    }

    pub fn large(mut self) -> Self {
        self.size = 14.0;
        self.padding = vec2(22.0, 12.0);
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn left(mut self) -> Self {
        self.left = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }

    /// Text shown when the pointer rests on the button; names an icon-only button for screen readers too.
    pub fn tip(mut self, tip: &'a str) -> Self {
        self.tip = tip;
        self
    }

    /// True when clicked.
    pub fn show(self, ui: &mut Ui) -> bool {
        let (color, weight) = match self.kind {
            Kind::Primary => (ON_EMBER, Weight::Bold),
            _ => (self.color.unwrap_or(TEXT), Weight::Regular),
        };
        let icon = layout(ui.ctx(), self.icon, font(self.size, Weight::Icon), color, f32::INFINITY, 1);
        let text = layout(ui.ctx(), self.text, font(self.size, weight), color, f32::INFINITY, 1);
        let gap = if self.icon.is_empty() || self.text.is_empty() { 0.0 } else { 9.0 };
        let content = icon.size().x + gap + text.size().x;
        let height = ui.ctx().fonts_mut(|f| f.row_height(&font(self.size, weight)));
        let size = vec2((content + 2.0 * self.padding.x).max(self.min_width), height + 2.0 * self.padding.y);
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        let name = if self.text.is_empty() { self.tip } else { self.text };
        response.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, name));

        if ui.is_rect_visible(rect) {
            let glow = if self.enabled { hover(ui, &response) } else { 0.0 };
            let shape = pressed(ui, &response, rect, 0.04);
            let mut painter = ui.painter().clone();
            if !self.enabled {
                painter.multiply_opacity(0.38);
            }
            match self.kind {
                Kind::Primary => fill(&painter, shape, 9.0, Fill::Ember, 1.0),
                Kind::Normal => _ = painter.rect_filled(shape, 9.0, PANEL2),
                Kind::Ghost => {}
            }
            painter.rect_filled(shape, 9.0, HOVER.gamma_multiply(glow));
            if self.kind == Kind::Normal {
                outline(&painter, shape, 9.0, 1.0, LINE);
                outline(&painter, shape, 9.0, 1.0, ACCENT.gamma_multiply(glow));
            }
            let x = if self.left { rect.left() + self.padding.x } else { rect.center().x - content / 2.0 };
            let middle = |galley: &Galley| rect.center().y - galley.size().y / 2.0;
            let text_x = x + icon.size().x + gap;
            painter.galley(pos2(x, middle(&icon)), icon, color);
            painter.galley(pos2(text_x, middle(&text)), text, color);
        }
        let response = if self.enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
        let clicked = response.clicked();
        if !self.tip.is_empty() {
            response.on_hover_text(self.tip);
        }
        clicked
    }
}

/// A round choice in a row of choices.
pub fn chip(ui: &mut Ui, text: &str, count: Option<usize>, selected: bool) -> bool {
    let count = count.map(|c| c.to_string()).unwrap_or_default();
    let weight = if count.is_empty() { Weight::Regular } else { Weight::Semibold };
    let name = layout(ui.ctx(), text, font(13.0, weight), Color32::PLACEHOLDER, f32::INFINITY, 1);
    let number = layout(ui.ctx(), &count, font(13.0, Weight::Regular), Color32::PLACEHOLDER, f32::INFINITY, 1);
    let gap = if count.is_empty() { 0.0 } else { 7.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(28.0 + name.size().x + gap + number.size().x, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, text));
    let on = ease(ui, &response, "on", selected, 0.2);
    let painter = ui.painter();
    painter.rect_filled(rect, 16.0, PANEL2);
    fill(painter, rect, 16.0, Fill::Ember, on);
    painter.rect_filled(rect, 16.0, HOVER.gamma_multiply(hover(ui, &response)));
    let color = if selected { ON_EMBER } else { MUTED };
    let x = rect.left() + 14.0;
    let (next, top) = (x + name.size().x + gap, rect.center().y - name.size().y / 2.0);
    painter.galley(pos2(x, top), name, color);
    painter.galley(pos2(next, top), number, color.gamma_multiply(0.65));
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A line of a list, with a bar on the selected one. The caller draws the content in the returned rectangle.
pub fn row(ui: &mut Ui, name: &str, height: f32, selected: bool) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, name));
    let on = ease(ui, &response, "on", selected, 0.25);
    let painter = ui.painter();
    painter.rect_filled(rect, 10.0, PANEL2.gamma_multiply(on));
    painter.rect_filled(rect, 10.0, HOVER.gamma_multiply(hover(ui, &response)));
    let bar = Rect::from_center_size(pos2(rect.left() + 3.5, rect.center().y), vec2(3.0, 18.0 * (0.2 + 0.8 * on)));
    painter.rect_filled(bar, 1.5, ACCENT.gamma_multiply(on));
    (rect, response.on_hover_cursor(CursorIcon::PointingHand))
}

/// A card to click on, glowing while `live`. The caller draws the content in the returned rectangle.
pub fn tile(ui: &mut Ui, name: &str, size: Vec2, live: bool) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, live, name));
    if ui.is_rect_visible(rect) {
        let shape = pressed(ui, &response, rect, 0.05);
        let on = ease(ui, &response, "live", live, 0.25);
        surface(ui.painter(), shape, 12.0, on);
        ui.painter().rect_filled(shape, 12.0, HOVER.gamma_multiply(hover(ui, &response)));
    }
    (rect, response.on_hover_cursor(CursorIcon::PointingHand))
}

/// Background of a card, warming up as `on` goes from 0 to 1.
pub fn surface(painter: &Painter, rect: Rect, radius: f32, on: f32) {
    painter.rect_filled(rect, radius, PANEL);
    outline(painter, rect, radius, 1.0, LINE);
    if on > 0.0 {
        fill(painter, rect, radius, Fill::Selected, on);
        outline(painter, rect, radius, 1.5, ACCENT.gamma_multiply(on));
    }
}

// ---------------------------------------------------------------- switches, sliders, meters

/// An on/off switch, with its label. True when clicked.
pub fn switch(ui: &mut Ui, text: &str, on: bool) -> bool {
    let color = Color32::PLACEHOLDER;
    let galley = layout(ui.ctx(), text, font(13.0, Weight::Regular), color, (ui.available_width() - 48.0).max(0.0), 2);
    let width = if text.is_empty() { 38.0 } else { 48.0 + galley.size().x };
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y.max(20.0)), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, on, text));
    let t = ease(ui, &response, "on", on, 0.2);
    let track = Rect::from_min_size(pos2(rect.left(), rect.center().y - 10.0), vec2(38.0, 20.0));
    let painter = ui.painter();
    painter.rect_filled(track, 10.0, LINE);
    fill(painter, track, 10.0, Fill::Ember, t);
    painter.circle_filled(pos2(track.left() + 10.0 + 18.0 * t, track.center().y), 7.0, Color32::WHITE);
    painter.galley(pos2(rect.left() + 48.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Returns the new value while the user moves it.
pub fn slider(ui: &mut Ui, name: &str, width: f32, (min, max): (f64, f64), value: f64) -> Option<f64> {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::slider(true, value, name));
    let rail = Rect::from_center_size(rect.center(), vec2(width - 14.0, 4.0));
    let share = ((value - min) / (max - min)).clamp(0.0, 1.0) as f32;
    let knob = pos2(rail.left() + rail.width() * share, rail.center().y);
    let painter = ui.painter();
    painter.rect_filled(rail, 2.0, LINE);
    if share > 0.0 {
        fill(painter, Rect::from_min_max(rail.min, pos2(knob.x, rail.bottom())), 2.0, Fill::Ember, 1.0);
    }
    let held = ease(ui, &response, "held", response.hovered() || response.dragged(), 0.12);
    painter.circle_filled(knob, 9.0, ACCENT.gamma_multiply(0.3 * held));
    painter.circle_filled(knob, 6.0, Color32::WHITE);
    let pointer = if response.is_pointer_button_down_on() { response.interact_pointer_pos() } else { None };
    response.on_hover_cursor(CursorIcon::PointingHand);
    let share = ((pointer?.x - rail.left()) / rail.width()).clamp(0.0, 1.0);
    Some(min + (max - min) * share as f64)
}

pub fn meter(painter: &Painter, rect: Rect, value: f32, with: Fill) {
    let radius = rect.height() / 2.0;
    painter.rect_filled(rect, radius, LINE);
    let value = value.clamp(0.0, 1.0);
    if value * rect.width() >= 1.0 {
        let share = if matches!(with, Fill::Meter) { value } else { 1.0 };
        fill_part(painter, rect.with_max_x(rect.left() + rect.width() * value), radius, with, 1.0, share);
    }
}

// ---------------------------------------------------------------- containers

pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new().fill(PANEL).corner_radius(14).inner_margin(20);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui)
    });
    ui.add_space(16.0);
    shown.inner
}

/// A framed line of text to type in, outlined while in use. `icon` may be empty.
pub fn input(ui: &mut Ui, id: Id, width: f32, icon: &str, placeholder: &str, text: &mut String) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
    let left = if icon.is_empty() { 12.0 } else { 38.0 };
    ui.painter().rect_filled(rect, 9.0, PANEL2);
    let line = TextEdit::singleline(text)
        .id(id)
        .frame(Frame::NONE)
        .font(font(14.0, Weight::Regular))
        .hint_text(RichText::new(placeholder).size(13.0).color(MUTED))
        .desired_width(rect.width() - left - 12.0);
    let inside = Rect::from_min_max(pos2(rect.left() + left, rect.center().y - 10.0), pos2(rect.right() - 12.0, rect.center().y + 10.0));
    let response = ui.place(inside, line);
    outline(ui.painter(), rect, 9.0, 1.0, if response.has_focus() { ACCENT } else { LINE });
    if !icon.is_empty() {
        let at = Rect::from_min_size(rect.min + vec2(13.0, 0.0), vec2(20.0, rect.height()));
        text_in(ui, at, Align2::LEFT_CENTER, icon, font(13.0, Weight::Icon), MUTED, 1);
    }
    response
}

/// A drop-down list. Returns the position chosen.
pub fn choice(ui: &mut Ui, id: &str, width: f32, current: &str, names: &[&str]) -> Option<usize> {
    let mut chosen = None;
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 36.0;
        ui.spacing_mut().icon_width = 12.0;
        ComboBox::from_id_salt(id).width(width).truncate().height(320.0).selected_text(current).show_ui(ui, |ui| {
            ui.spacing_mut().interact_size.y = 32.0;
            for (i, name) in names.iter().enumerate() {
                let color = if *name == current { ACCENT } else { TEXT };
                if menu_item(ui, name, color) {
                    chosen = Some(i);
                }
            }
        });
    });
    chosen
}

/// The menu opened by a right click.
pub fn menu(response: &Response, content: impl FnOnce(&mut Ui)) {
    response.context_menu(|ui| {
        ui.set_width(190.0);
        content(ui);
    });
}

/// A line of a drop-down or context menu. Closes the menu when clicked.
pub fn menu_item(ui: &mut Ui, text: &str, color: Color32) -> bool {
    let galley = layout(ui.ctx(), text, font(13.0, Weight::Regular), color, f32::INFINITY, 1);
    let width = (galley.size().x + 24.0).max(ui.available_width());
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, text));
    if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, LINE);
    }
    ui.painter().galley(pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0), galley, color);
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        ui.close();
        return true;
    }
    false
}

pub fn menu_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, LINE));
}
