use super::theme::Theme;
use crate::client::ClientState;
use crate::config::BondingMode;
use crate::net::{InterfaceType, NetworkInterface};
use crate::scheduler::PathMetric;
use egui::{Color32, FontId, Pos2, Rect, Response, RichText, Rounding, Sense, Stroke, Ui, Vec2};

pub fn format_speed(bytes_per_sec: f64) -> String {
    let bits_per_sec = bytes_per_sec * 8.0;
    if bits_per_sec >= 1_000_000_000.0 {
        format!("{:.2} Gbps", bits_per_sec / 1_000_000_000.0)
    } else if bits_per_sec >= 1_000_000.0 {
        format!("{:.2} Mbps", bits_per_sec / 1_000_000.0)
    } else if bits_per_sec >= 1_000.0 {
        format!("{:.1} Kbps", bits_per_sec / 1_000.0)
    } else {
        format!("{:.0} bps", bits_per_sec)
    }
}

pub fn render_speed_counter(ui: &mut Ui, label: &str, bytes_per_sec: f64, icon: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon).size(16.0).color(color));
            ui.label(RichText::new(label).size(12.0).color(Theme::TEXT_MUTED));
        });
        ui.label(
            RichText::new(format_speed(bytes_per_sec))
                .size(24.0)
                .strong()
                .color(color),
        );
    });
}

pub fn render_status_badge(ui: &mut Ui, state: &ClientState) {
    let (text, bg_color, text_color) = match state {
        ClientState::Active => ("● BONDING ACTIVE", Color32::from_rgb(6, 78, 59), Theme::ACCENT_SUCCESS),
        ClientState::Connecting => ("◌ CONNECTING...", Color32::from_rgb(120, 53, 15), Theme::ACCENT_WARNING),
        ClientState::Reconnecting => ("◌ RECONNECTING...", Color32::from_rgb(120, 53, 15), Theme::ACCENT_WARNING),
        ClientState::Disconnected => ("○ DISCONNECTED", Color32::from_rgb(39, 39, 42), Theme::TEXT_MUTED),
        ClientState::Error(_) => ("⚠ ERROR", Color32::from_rgb(127, 29, 29), Theme::ACCENT_DANGER),
    };

    let padding = Vec2::new(10.0, 5.0);
    let rounding = Rounding::same(6.0);

    egui::Frame::none()
        .fill(bg_color)
        .rounding(rounding)
        .inner_margin(padding)
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).strong().color(text_color));
        });
}

pub fn render_interface_card(
    ui: &mut Ui,
    iface: &NetworkInterface,
    metric: Option<&PathMetric>,
    is_excluded: bool,
    on_toggle: impl FnOnce(bool),
) {
    let is_healthy = metric.map(|m| m.is_healthy).unwrap_or(iface.is_up);
    let rtt = metric.map(|m| m.rtt_ms).unwrap_or(0.0);
    let loss = metric.map(|m| m.loss_pct).unwrap_or(0.0);
    let tx_speed = metric.map(|m| m.tx_bytes_sec).unwrap_or(0.0);
    let rx_speed = metric.map(|m| m.rx_bytes_sec).unwrap_or(0.0);

    let border_color = if is_excluded {
        Theme::BORDER_SUBTLE
    } else if is_healthy {
        Theme::ACCENT_SUCCESS
    } else {
        Theme::ACCENT_WARNING
    };

    egui::Frame::none()
        .fill(Theme::BG_CARD)
        .stroke(Stroke::new(1.0_f32, border_color))
        .rounding(Rounding::same(8.0))
        .inner_margin(Vec2::new(14.0, 12.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // Icon & Type
                ui.label(RichText::new(iface.interface_type.display_icon()).size(24.0));

                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&iface.name).strong().size(14.0));
                        if is_excluded {
                            ui.label(RichText::new("[Excluded]").size(11.0).color(Theme::TEXT_DIMMED));
                        } else if is_healthy {
                            ui.label(RichText::new("● Active").size(11.0).color(Theme::ACCENT_SUCCESS));
                        } else {
                            ui.label(RichText::new("○ Degraded").size(11.0).color(Theme::ACCENT_WARNING));
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("IP: {}", iface.ip_addr)).size(11.0).color(Theme::TEXT_MUTED));
                        if let Some(gw) = iface.gateway {
                            ui.label(RichText::new(format!("GW: {}", gw)).size(11.0).color(Theme::TEXT_DIMMED));
                        }
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut enabled = !is_excluded;
                    if ui.checkbox(&mut enabled, "").changed() {
                        on_toggle(!enabled);
                    }

                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("↓ {}", format_speed(rx_speed))).size(12.0).color(Theme::ACCENT_PRIMARY));
                            ui.label(RichText::new(format!("↑ {}", format_speed(tx_speed))).size(12.0).color(Theme::ACCENT_PURPLE));
                        });

                        ui.horizontal(|ui| {
                            let rtt_color = if rtt <= 40.0 {
                                Theme::ACCENT_SUCCESS
                            } else if rtt <= 100.0 {
                                Theme::ACCENT_WARNING
                            } else {
                                Theme::ACCENT_DANGER
                            };

                            ui.label(RichText::new(format!("{:.0} ms", rtt)).size(11.0).color(rtt_color));
                            ui.label(RichText::new(format!("{:.1}% loss", loss)).size(11.0).color(
                                if loss > 1.0 { Theme::ACCENT_DANGER } else { Theme::TEXT_DIMMED }
                            ));
                        });
                    });
                });
            });
        });
}
