use egui::{Color32, Stroke, Visuals};

pub struct Theme;

impl Theme {
    pub const BG_PRIMARY: Color32 = Color32::from_rgb(18, 20, 26);
    pub const BG_SECONDARY: Color32 = Color32::from_rgb(26, 30, 39);
    pub const BG_CARD: Color32 = Color32::from_rgb(33, 38, 50);
    pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(42, 48, 64);

    pub const ACCENT_PRIMARY: Color32 = Color32::from_rgb(0, 195, 255); // Cyan
    pub const ACCENT_SUCCESS: Color32 = Color32::from_rgb(16, 185, 129); // Emerald
    pub const ACCENT_WARNING: Color32 = Color32::from_rgb(245, 158, 11); // Amber
    pub const ACCENT_DANGER: Color32 = Color32::from_rgb(239, 68, 68); // Red
    pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(168, 85, 247); // Purple

    pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 244, 248);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);
    pub const TEXT_DIMMED: Color32 = Color32::from_rgb(100, 116, 139);

    pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(45, 52, 68);

    pub fn apply_to_context(ctx: &egui::Context) {
        let mut visuals = Visuals::dark();
        visuals.override_text_color = Some(Self::TEXT_PRIMARY);
        visuals.panel_fill = Self::BG_PRIMARY;
        visuals.window_fill = Self::BG_SECONDARY;
        visuals.widgets.noninteractive.bg_fill = Self::BG_SECONDARY;
        visuals.widgets.inactive.bg_fill = Self::BG_CARD;
        visuals.widgets.hovered.bg_fill = Self::BG_CARD_HOVER;
        visuals.widgets.active.bg_fill = Self::BG_CARD;

        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Self::BORDER_SUBTLE);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Self::BORDER_SUBTLE);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Self::ACCENT_PRIMARY);

        ctx.set_visuals(visuals);
    }
}
