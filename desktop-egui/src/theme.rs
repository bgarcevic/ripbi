//! Shared typography, surfaces and interaction states for both desktop themes.
use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke, TextStyle, vec2,
};

pub const RADIUS: u8 = 4;

pub fn styled(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let heading = FontFamily::Name("Plex SemiBold".into());
    // Keep the default fallback chain for symbols and unsupported scripts.
    fonts.families.insert(
        heading.clone(),
        fonts.families[&FontFamily::Proportional].clone(),
    );
    for (family, name, data) in [
        (
            FontFamily::Proportional,
            "Plex Sans",
            include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf").as_slice(),
        ),
        (
            heading.clone(),
            "Plex SemiBold",
            include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf").as_slice(),
        ),
        (
            FontFamily::Monospace,
            "Plex Mono",
            include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(data).into());
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, name.into());
    }
    ctx.set_fonts(fonts);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.text_styles.extend([
                (TextStyle::Heading, FontId::new(18.0, heading.clone())),
                (TextStyle::Body, FontId::proportional(14.0)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(12.0)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]);
            style.spacing.button_padding = vec2(9.0, 4.0);
            style.spacing.interact_size.y = 26.0;
            style.spacing.item_spacing = vec2(8.0, 4.0);
            style.animation_time = 0.12;
            palette(&mut style.visuals);
        });
    }
}

fn palette(v: &mut egui::Visuals) {
    let dark = v.dark_mode;
    let color = |light: [u8; 3], night: [u8; 3]| {
        let [r, g, b] = if dark { night } else { light };
        Color32::from_rgb(r, g, b)
    };
    let text = color([31, 40, 44], [222, 229, 232]);
    let muted = color([84, 99, 106], [164, 177, 184]);
    let line = color([212, 221, 224], [56, 66, 72]);
    let control = color([255, 255, 255], [42, 51, 57]);
    let hover = color([230, 237, 240], [54, 66, 73]);
    let accent = color([12, 104, 69], [128, 222, 174]);
    v.panel_fill = color([242, 246, 247], [26, 32, 36]);
    v.window_fill = color([255, 255, 255], [32, 39, 44]);
    v.window_stroke = Stroke::new(1.0, line);
    v.extreme_bg_color = color([255, 255, 255], [17, 22, 25]);
    v.text_edit_bg_color = Some(v.extreme_bg_color);
    v.code_bg_color = color([237, 242, 244], [19, 25, 29]);
    v.faint_bg_color = color([245, 248, 249], [35, 43, 48]);
    v.weak_text_color = Some(muted);
    v.disabled_alpha = 0.7;
    v.hyperlink_color = accent;
    v.selection.bg_fill = color([212, 241, 226], [29, 68, 54]);
    v.selection.stroke.color = accent;
    v.window_corner_radius = RADIUS.into();
    v.menu_corner_radius = RADIUS.into();
    let widgets = &mut v.widgets;
    for w in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        w.corner_radius = RADIUS.into();
        w.expansion = 0.0;
        w.fg_stroke.color = text;
        w.bg_stroke = Stroke::new(1.0, line);
    }
    widgets.noninteractive.bg_fill = v.panel_fill;
    widgets.inactive.bg_fill = control;
    widgets.inactive.weak_bg_fill = control;
    widgets.hovered.bg_fill = hover;
    widgets.hovered.weak_bg_fill = hover;
    widgets.hovered.bg_stroke.color = muted;
    for w in [&mut widgets.active, &mut widgets.open] {
        w.bg_fill = v.selection.bg_fill;
        w.weak_bg_fill = v.selection.bg_fill;
        w.bg_stroke.color = accent;
    }
}

pub fn emphasis(text: impl Into<String>) -> RichText {
    RichText::new(text).heading().size(14.0)
}

pub fn primary(label: &str) -> egui::Button<'static> {
    egui::Button::new(emphasis(label).color(Color32::WHITE)).fill(Color32::from_rgb(19, 116, 77))
}
