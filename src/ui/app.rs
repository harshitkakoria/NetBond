use super::components::*;
use super::theme::Theme;
use crate::client::{ClientEngine, ClientState};
use crate::config::{BondingMode, ClientConfig, OperationMode};
use crate::crypto::CryptoEngine;
use crate::local::{LocalMultiWanEngine, ProxyStats};
use crate::net::{discover_physical_interfaces, NetworkInterface, SystemProxyManager};
use egui::{
    Align, Button, CentralPanel, Color32, Layout, RichText, Rounding, ScrollArea, Stroke, TopBottomPanel,
    Vec2, Window,
};
use egui_plot::{Line, Plot, PlotPoints};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct NetBondApp {
    config: ClientConfig,
    // VPS Tunnel Mode engine
    engine: Arc<ClientEngine>,
    // Local Multi-WAN Mode engine
    local_engine: LocalMultiWanEngine,
    physical_interfaces: Vec<NetworkInterface>,
    logs: VecDeque<String>,
    history_rx: Vec<[f64; 2]>,
    history_tx: Vec<[f64; 2]>,
    start_time: Instant,
    last_interface_scan: Instant,
    show_settings: bool,
    show_help: bool,
    temp_key_input: String,
}

impl NetBondApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: ClientConfig) -> Self {
        Theme::apply_to_context(&cc.egui_ctx);

        let engine = Arc::new(ClientEngine::new(config.clone()));
        let local_engine = LocalMultiWanEngine::new(
            config.local_proxy_port,
            config.excluded_interfaces.clone(),
        );
        let interfaces = discover_physical_interfaces();
        let key_copy = config.encryption_key.clone();

        Self {
            config,
            engine,
            local_engine,
            physical_interfaces: interfaces,
            logs: VecDeque::with_capacity(200),
            history_rx: Vec::new(),
            history_tx: Vec::new(),
            start_time: Instant::now(),
            last_interface_scan: Instant::now(),
            show_settings: false,
            show_help: false,
            temp_key_input: key_copy,
        }
    }

    fn refresh_interfaces(&mut self) {
        self.physical_interfaces = discover_physical_interfaces();
        self.last_interface_scan = Instant::now();
        self.local_engine.refresh_interfaces();
    }

    fn is_any_engine_running(&self) -> bool {
        match self.config.operation_mode {
            OperationMode::LocalMultiWan => self.local_engine.is_running(),
            OperationMode::VpsTunnel => self.engine.is_running(),
        }
    }
}

impl eframe::App for NetBondApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Request 20 FPS repaint for smooth speed graphs
        ctx.request_repaint_after(Duration::from_millis(50));

        // Auto-refresh network adapters every 5 seconds if not running
        if !self.is_any_engine_running() && self.last_interface_scan.elapsed() > Duration::from_secs(5) {
            self.refresh_interfaces();
        }

        // Drain log messages from both engines
        while let Ok(msg) = self.engine.log_receiver().try_recv() {
            if self.logs.len() >= 200 { self.logs.pop_front(); }
            self.logs.push_back(msg);
        }
        while let Ok(msg) = self.local_engine.log_receiver().try_recv() {
            if self.logs.len() >= 200 { self.logs.pop_front(); }
            self.logs.push_back(msg);
        }

        // Gather stats based on current mode
        let current_time_sec = self.start_time.elapsed().as_secs_f64();
        let (rx_bytes_sec, tx_bytes_sec, active_count) = match self.config.operation_mode {
            OperationMode::LocalMultiWan => {
                let ps = self.local_engine.stats();
                (ps.total_rx_bytes_sec, ps.total_tx_bytes_sec, ps.total_active_connections)
            }
            OperationMode::VpsTunnel => {
                let es = self.engine.stats();
                (es.total_rx_bytes_sec, es.total_tx_bytes_sec, es.active_interfaces_count)
            }
        };

        let rx_mbps = (rx_bytes_sec * 8.0) / 1_000_000.0;
        let tx_mbps = (tx_bytes_sec * 8.0) / 1_000_000.0;

        self.history_rx.push([current_time_sec, rx_mbps]);
        self.history_tx.push([current_time_sec, tx_mbps]);

        let cutoff = current_time_sec - 60.0;
        self.history_rx.retain(|p| p[0] >= cutoff);
        self.history_tx.retain(|p| p[0] >= cutoff);

        // ═══════════════════════ TOP HEADER ═══════════════════════
        TopBottomPanel::top("top_panel")
            .frame(egui::Frame::none().fill(Theme::BG_SECONDARY).inner_margin(Vec2::new(16.0, 12.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🌐 NetBond").size(20.0).strong().color(Theme::TEXT_PRIMARY));
                    let mode_label = match self.config.operation_mode {
                        OperationMode::LocalMultiWan => "Local Multi-WAN",
                        OperationMode::VpsTunnel => "VPS Tunnel",
                    };
                    ui.label(RichText::new(mode_label).size(12.0).color(Theme::TEXT_MUTED));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(RichText::new("⚙ Settings").size(12.0)).clicked() {
                            self.show_settings = true;
                        }
                        if ui.button(RichText::new("❓ Help").size(12.0)).clicked() {
                            self.show_help = true;
                        }
                        if ui.button(RichText::new("🔄 Refresh").size(12.0)).clicked() {
                            self.refresh_interfaces();
                        }

                        // Status Badge
                        match self.config.operation_mode {
                            OperationMode::LocalMultiWan => {
                                let (text, bg, fg) = if self.local_engine.is_running() {
                                    ("● PROXY ACTIVE", Color32::from_rgb(6, 78, 59), Theme::ACCENT_SUCCESS)
                                } else {
                                    ("○ PROXY STOPPED", Color32::from_rgb(39, 39, 42), Theme::TEXT_MUTED)
                                };
                                egui::Frame::none()
                                    .fill(bg)
                                    .rounding(Rounding::same(6.0))
                                    .inner_margin(Vec2::new(10.0, 5.0))
                                    .show(ui, |ui| {
                                        ui.label(RichText::new(text).size(12.0).strong().color(fg));
                                    });
                            }
                            OperationMode::VpsTunnel => {
                                render_status_badge(ui, &self.engine.state());
                            }
                        }
                    });
                });
            });

        // ═══════════════════════ MAIN BODY ═══════════════════════
        CentralPanel::default().show(ctx, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(10.0);

                // ─────────── Operation Mode Selector ───────────
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Select Operation Mode:").strong().size(14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let active_label = match self.config.operation_mode {
                            OperationMode::LocalMultiWan => "Current: ⚡ Local Multi-WAN",
                            OperationMode::VpsTunnel => "Current: 🌐 VPS Tunnel",
                        };
                        ui.label(RichText::new(active_label).size(12.0).color(Theme::ACCENT_PRIMARY).strong());
                    });
                });
                ui.add_space(6.0);

                ui.columns(2, |cols| {
                    // Left Card: Local Multi-WAN (Clickable Button)
                    let is_local = self.config.operation_mode == OperationMode::LocalMultiWan;
                    let local_border = if is_local { Theme::ACCENT_PRIMARY } else { Theme::BORDER_SUBTLE };
                    let local_bg = if is_local { Theme::BG_CARD_HOVER } else { Theme::BG_CARD };
                    let local_btn_text = if is_local {
                        "⚡ Local Multi-WAN Mode  ● SELECTED\n• No VPS Required (100% Free & Local)\n• Multi-Socket connection balancing"
                    } else {
                        "⚡ Local Multi-WAN Mode\n• No VPS Required (100% Free & Local)\n• Click to switch to this mode"
                    };

                    let btn_local = Button::new(
                        RichText::new(local_btn_text)
                            .size(12.0)
                            .color(if is_local { Theme::ACCENT_PRIMARY } else { Theme::TEXT_PRIMARY }),
                    )
                    .fill(local_bg)
                    .stroke(Stroke::new(if is_local { 2.0_f32 } else { 1.0_f32 }, local_border))
                    .rounding(Rounding::same(8.0))
                    .min_size(Vec2::new(cols[0].available_width(), 64.0));

                    if cols[0].add(btn_local).clicked() && !is_local {
                        if self.engine.is_running() {
                            self.engine.stop();
                        }
                        self.config.operation_mode = OperationMode::LocalMultiWan;
                        self.history_rx.clear();
                        self.history_tx.clear();
                        let _ = self.config.save();
                    }

                    // Right Card: VPS Tunnel (Clickable Button)
                    let is_vps = self.config.operation_mode == OperationMode::VpsTunnel;
                    let vps_border = if is_vps { Theme::ACCENT_PRIMARY } else { Theme::BORDER_SUBTLE };
                    let vps_bg = if is_vps { Theme::BG_CARD_HOVER } else { Theme::BG_CARD };
                    let vps_btn_text = if is_vps {
                        "🌐 VPS Tunnel Mode  ● SELECTED\n• Kernel Wintun adapter (Full OS)\n• Bonds packets via companion VPS"
                    } else {
                        "🌐 VPS Tunnel Mode\n• Requires Linux VPS server\n• Click to switch to this mode"
                    };

                    let btn_vps = Button::new(
                        RichText::new(vps_btn_text)
                            .size(12.0)
                            .color(if is_vps { Theme::ACCENT_PRIMARY } else { Theme::TEXT_PRIMARY }),
                    )
                    .fill(vps_bg)
                    .stroke(Stroke::new(if is_vps { 2.0_f32 } else { 1.0_f32 }, vps_border))
                    .rounding(Rounding::same(8.0))
                    .min_size(Vec2::new(cols[1].available_width(), 64.0));

                    if cols[1].add(btn_vps).clicked() && !is_vps {
                        if self.local_engine.is_running() {
                            self.local_engine.stop();
                            SystemProxyManager::disable();
                        }
                        self.config.operation_mode = OperationMode::VpsTunnel;
                        self.history_rx.clear();
                        self.history_tx.clear();
                        let _ = self.config.save();
                    }
                });

                ui.add_space(14.0);

                // ─────────── Speed Dashboard ───────────
                egui::Frame::none()
                    .fill(Theme::BG_CARD)
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Vec2::new(18.0, 16.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            render_speed_counter(ui, "DOWNLOAD", rx_bytes_sec, "↓", Theme::ACCENT_PRIMARY);
                            ui.add_space(40.0);
                            render_speed_counter(ui, "UPLOAD", tx_bytes_sec, "↑", Theme::ACCENT_PURPLE);
                            ui.add_space(40.0);
                            ui.vertical(|ui| {
                                let count_label = match self.config.operation_mode {
                                    OperationMode::LocalMultiWan => "ACTIVE CONNECTIONS",
                                    OperationMode::VpsTunnel => "BONDED LINKS",
                                };
                                ui.label(RichText::new(count_label).size(12.0).color(Theme::TEXT_MUTED));
                                ui.label(
                                    RichText::new(format!("{}", active_count))
                                        .size(24.0)
                                        .strong()
                                        .color(Theme::ACCENT_SUCCESS),
                                );
                            });
                        });

                        ui.add_space(12.0);

                        let rx_line = Line::new(PlotPoints::from(self.history_rx.clone()))
                            .color(Theme::ACCENT_PRIMARY)
                            .name("Download (Mbps)")
                            .stroke(Stroke::new(2.0_f32, Theme::ACCENT_PRIMARY));

                        let tx_line = Line::new(PlotPoints::from(self.history_tx.clone()))
                            .color(Theme::ACCENT_PURPLE)
                            .name("Upload (Mbps)")
                            .stroke(Stroke::new(2.0_f32, Theme::ACCENT_PURPLE));

                        Plot::new("speed_plot")
                            .height(100.0)
                            .show_x(false)
                            .allow_boxed_zoom(false)
                            .allow_drag(false)
                            .allow_scroll(false)
                            .show(ui, |plot_ui| {
                                plot_ui.line(rx_line);
                                plot_ui.line(tx_line);
                            });
                    });

                ui.add_space(14.0);

                // ─────────── Controls Section ───────────
                egui::Frame::none()
                    .fill(Theme::BG_CARD)
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Vec2::new(18.0, 16.0))
                    .show(ui, |ui| {
                        match self.config.operation_mode {
                            OperationMode::LocalMultiWan => {
                                // Proxy Info Bar
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Proxy:").strong().size(13.0));
                                    let proxy_url = format!("127.0.0.1:{}", self.config.local_proxy_port);
                                    ui.label(RichText::new(&proxy_url).size(13.0).color(Theme::ACCENT_PRIMARY).monospace());
                                    ui.label(RichText::new("SOCKS5 & HTTP CONNECT").size(11.0).color(Theme::TEXT_MUTED));
                                    if ui.button(RichText::new("📋 Copy").size(11.0)).clicked() {
                                        ctx.output_mut(|o| o.copied_text = proxy_url);
                                    }
                                    if SystemProxyManager::is_enabled() {
                                        ui.label(RichText::new("✓ System Proxy Active").size(11.0).color(Theme::ACCENT_SUCCESS));
                                    }
                                });
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Instant Test:").size(12.0).color(Theme::TEXT_MUTED));
                                    if ui.button(RichText::new("🚀 Launch Bonded Chrome").size(11.0)).clicked() {
                                        let temp_dir = std::env::temp_dir().to_string_lossy().to_string();
                                        let user_dir_arg = format!("--user-data-dir={}\\NetBond_ChromeProfile", temp_dir);
                                        let proxy_arg = format!("--proxy-server=http=127.0.0.1:{};https=127.0.0.1:{};socks=127.0.0.1:{}", self.config.local_proxy_port, self.config.local_proxy_port, self.config.local_proxy_port);
                                        let _ = std::process::Command::new("cmd")
                                            .args(&["/c", "start", "chrome", &user_dir_arg, &proxy_arg, "https://fast.com"])
                                            .spawn();
                                    }
                                    if ui.button(RichText::new("🚀 Launch Bonded Edge").size(11.0)).clicked() {
                                        let temp_dir = std::env::temp_dir().to_string_lossy().to_string();
                                        let user_dir_arg = format!("--user-data-dir={}\\NetBond_EdgeProfile", temp_dir);
                                        let proxy_arg = format!("--proxy-server=http=127.0.0.1:{};https=127.0.0.1:{};socks=127.0.0.1:{}", self.config.local_proxy_port, self.config.local_proxy_port, self.config.local_proxy_port);
                                        let _ = std::process::Command::new("cmd")
                                            .args(&["/c", "start", "msedge", &user_dir_arg, &proxy_arg, "https://fast.com"])
                                            .spawn();
                                    }
                                });
                                ui.add_space(12.0);
                            }
                            OperationMode::VpsTunnel => {
                                // Bonding Mode Selector
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Bonding Mode:").strong().size(14.0));
                                    let mut current_mode = self.config.bonding_mode;
                                    egui::ComboBox::from_id_source("bonding_mode_combo")
                                        .selected_text(RichText::new(current_mode.display_name()).strong())
                                        .show_ui(ui, |ui| {
                                            for mode in BondingMode::all() {
                                                if ui.selectable_value(&mut current_mode, mode, mode.display_name()).clicked() {
                                                    self.config.bonding_mode = mode;
                                                    self.engine.set_bonding_mode(mode);
                                                    let _ = self.config.save();
                                                }
                                            }
                                        });
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new(self.config.bonding_mode.description())
                                            .size(12.0)
                                            .color(Theme::TEXT_MUTED),
                                    );
                                });
                                ui.add_space(16.0);
                            }
                        }

                        // Giant Start/Stop Button
                        let is_active = self.is_any_engine_running();
                        let (btn_text, btn_bg) = match self.config.operation_mode {
                            OperationMode::LocalMultiWan => {
                                if is_active {
                                    ("⏹ STOP MULTI-WAN", Theme::ACCENT_DANGER)
                                } else {
                                    ("▶ START MULTI-WAN", Theme::ACCENT_SUCCESS)
                                }
                            }
                            OperationMode::VpsTunnel => {
                                if is_active {
                                    ("⏹ STOP BONDING", Theme::ACCENT_DANGER)
                                } else {
                                    ("▶ START BONDING", Theme::ACCENT_SUCCESS)
                                }
                            }
                        };

                        let btn = Button::new(RichText::new(btn_text).size(18.0).strong().color(Color32::WHITE))
                            .fill(btn_bg)
                            .rounding(Rounding::same(8.0))
                            .min_size(Vec2::new(ui.available_width(), 48.0));

                        if ui.add(btn).clicked() {
                            match self.config.operation_mode {
                                OperationMode::LocalMultiWan => {
                                    if is_active {
                                        self.local_engine.stop();
                                        SystemProxyManager::disable();
                                        self.logs.push_back("[INFO] Local Multi-WAN proxy stopped.".to_string());
                                    } else {
                                        self.local_engine.set_excluded_interfaces(self.config.excluded_interfaces.clone());
                                        match self.local_engine.start() {
                                            Ok(_) => {
                                                if self.config.auto_configure_system_proxy {
                                                    if let Err(e) = SystemProxyManager::enable(self.config.local_proxy_port) {
                                                        self.logs.push_back(format!("[WARN] Could not set system proxy: {}", e));
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                self.logs.push_back(format!("[ERROR] {}", e));
                                            }
                                        }
                                    }
                                }
                                OperationMode::VpsTunnel => {
                                    if is_active {
                                        self.engine.stop();
                                    } else {
                                        if let Err(e) = self.engine.start() {
                                            self.logs.push_back(format!("[ERROR] {}", e));
                                        }
                                    }
                                }
                            }
                        }
                    });

                ui.add_space(14.0);

                // ─────────── Interface Cards ───────────
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Available Physical Connections").strong().size(15.0));
                    ui.label(
                        RichText::new(format!("({} detected)", self.physical_interfaces.len()))
                            .size(12.0)
                            .color(Theme::TEXT_MUTED),
                    );
                });

                ui.add_space(6.0);

                if self.physical_interfaces.is_empty() {
                    ui.label(RichText::new("No physical network adapters found.").color(Theme::TEXT_MUTED));
                } else {
                    match self.config.operation_mode {
                        OperationMode::LocalMultiWan => {
                            let proxy_stats = self.local_engine.stats();
                            for iface in &self.physical_interfaces {
                                let is_excluded = self.config.excluded_interfaces.contains(&iface.guid);
                                let guid = iface.guid.clone();
                                let pstat = proxy_stats.interfaces.iter().find(|p| p.path_id == iface.id);

                                egui::Frame::none()
                                    .fill(Theme::BG_CARD)
                                    .stroke(Stroke::new(1.0_f32, if is_excluded { Theme::BORDER_SUBTLE } else { Theme::ACCENT_SUCCESS }))
                                    .rounding(Rounding::same(8.0))
                                    .inner_margin(Vec2::new(14.0, 12.0))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(iface.interface_type.display_icon()).size(24.0));
                                            ui.vertical(|ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(&iface.name).strong().size(14.0));
                                                    if is_excluded {
                                                        ui.label(RichText::new("[Excluded]").size(11.0).color(Theme::TEXT_DIMMED));
                                                    } else if iface.is_up {
                                                        ui.label(RichText::new("● Active").size(11.0).color(Theme::ACCENT_SUCCESS));
                                                    }
                                                });
                                                ui.label(RichText::new(format!("IP: {}", iface.ip_addr)).size(11.0).color(Theme::TEXT_MUTED));
                                            });
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let mut enabled = !is_excluded;
                                                if ui.checkbox(&mut enabled, "").changed() {
                                                    if !enabled {
                                                        if !self.config.excluded_interfaces.contains(&guid) {
                                                            self.config.excluded_interfaces.push(guid);
                                                        }
                                                    } else {
                                                        self.config.excluded_interfaces.retain(|g| g != &guid);
                                                    }
                                                    let _ = self.config.save();
                                                }
                                                ui.vertical(|ui| {
                                                    if let Some(ps) = pstat {
                                                        ui.horizontal(|ui| {
                                                            ui.label(RichText::new(format!("↓ {}", format_speed(ps.rx_bytes_sec))).size(12.0).color(Theme::ACCENT_PRIMARY));
                                                            ui.label(RichText::new(format!("↑ {}", format_speed(ps.tx_bytes_sec))).size(12.0).color(Theme::ACCENT_PURPLE));
                                                        });
                                                        ui.label(RichText::new(format!("{} active conns", ps.active_connections)).size(11.0).color(Theme::TEXT_MUTED));
                                                    } else {
                                                        ui.label(RichText::new("No traffic").size(11.0).color(Theme::TEXT_DIMMED));
                                                    }
                                                });
                                            });
                                        });
                                    });
                                ui.add_space(6.0);
                            }
                        }
                        OperationMode::VpsTunnel => {
                            let stats = self.engine.stats();
                            for iface in &self.physical_interfaces {
                                let metric = stats.path_metrics.iter().find(|m| m.path_id == iface.id);
                                let is_excluded = self.config.excluded_interfaces.contains(&iface.guid);
                                let guid = iface.guid.clone();

                                render_interface_card(ui, iface, metric, is_excluded, |exclude| {
                                    if exclude {
                                        if !self.config.excluded_interfaces.contains(&guid) {
                                            self.config.excluded_interfaces.push(guid);
                                        }
                                    } else {
                                        self.config.excluded_interfaces.retain(|g| g != &guid);
                                    }
                                    let _ = self.config.save();
                                });
                                ui.add_space(6.0);
                            }
                        }
                    }
                }

                ui.add_space(14.0);

                // ─────────── Activity Log ───────────
                ui.horizontal(|ui| {
                    ui.label(RichText::new("📋 Activity & Status Log").strong().size(14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Clear Log").clicked() {
                            self.logs.clear();
                        }
                    });
                });

                ui.add_space(6.0);

                egui::Frame::none()
                    .fill(Color32::from_rgb(12, 14, 18))
                    .stroke(Stroke::new(1.0_f32, Theme::BORDER_SUBTLE))
                    .rounding(Rounding::same(6.0))
                    .inner_margin(Vec2::new(12.0, 10.0))
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .max_height(140.0)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                if self.logs.is_empty() {
                                    let hint = match self.config.operation_mode {
                                        OperationMode::LocalMultiWan => "Ready. Click 'Start Multi-WAN' to distribute connections.",
                                        OperationMode::VpsTunnel => "Ready. Click 'Start Bonding' to aggregate connections.",
                                    };
                                    ui.label(RichText::new(hint).size(12.0).color(Theme::TEXT_DIMMED));
                                } else {
                                    for line in &self.logs {
                                        let color = if line.contains("ERROR") || line.contains("Error") {
                                            Theme::ACCENT_DANGER
                                        } else if line.contains("WARN") || line.contains("Warning") {
                                            Theme::ACCENT_WARNING
                                        } else if line.contains("Active") || line.contains("success") || line.contains("listening") {
                                            Theme::ACCENT_SUCCESS
                                        } else {
                                            Theme::TEXT_PRIMARY
                                        };
                                        ui.label(RichText::new(line).size(11.0).monospace().color(color));
                                    }
                                }
                            });
                    });
            });
        });

        // ═══════════════════════ SETTINGS MODAL ═══════════════════════
        if self.show_settings {
            Window::new("⚙ NetBond Settings")
                .collapsible(false)
                .resizable(false)
                .min_width(450.0)
                .show(ctx, |ui| {
                    ui.add_space(8.0);

                    match self.config.operation_mode {
                        OperationMode::LocalMultiWan => {
                            ui.label(RichText::new("Local Multi-WAN Proxy Settings").strong().size(14.0));
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label("Proxy Listen Port:");
                                let mut port_str = self.config.local_proxy_port.to_string();
                                if ui.text_edit_singleline(&mut port_str).changed() {
                                    if let Ok(p) = port_str.parse() {
                                        self.config.local_proxy_port = p;
                                    }
                                }
                            });

                            ui.horizontal(|ui| {
                                let mut auto_proxy = self.config.auto_configure_system_proxy;
                                if ui.checkbox(&mut auto_proxy, "Auto-configure Windows System Proxy on Start").changed() {
                                    self.config.auto_configure_system_proxy = auto_proxy;
                                }
                            });

                            ui.add_space(6.0);
                            ui.label(RichText::new("How to use manually:").size(12.0).color(Theme::TEXT_MUTED));
                            ui.label(RichText::new("  SOCKS5: 127.0.0.1:PORT").size(11.0).monospace().color(Theme::TEXT_MUTED));
                            ui.label(RichText::new("  HTTP Proxy: 127.0.0.1:PORT").size(11.0).monospace().color(Theme::TEXT_MUTED));
                            ui.label(RichText::new("  Configure your browser or download manager to use this proxy.").size(11.0).color(Theme::TEXT_DIMMED));
                        }
                        OperationMode::VpsTunnel => {
                            ui.label(RichText::new("Remote Server Configuration").strong().size(14.0));
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label("Server Host / IP:");
                                ui.text_edit_singleline(&mut self.config.server_host);
                            });

                            ui.horizontal(|ui| {
                                ui.label("Server UDP Port:");
                                let mut port_str = self.config.server_port.to_string();
                                if ui.text_edit_singleline(&mut port_str).changed() {
                                    if let Ok(p) = port_str.parse() {
                                        self.config.server_port = p;
                                    }
                                }
                            });

                            ui.add_space(10.0);
                            ui.label(RichText::new("Encryption (ChaCha20-Poly1305)").strong().size(14.0));
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label("Secret Key:");
                                ui.text_edit_singleline(&mut self.config.encryption_key);
                            });

                            ui.horizontal(|ui| {
                                if ui.button("🎲 Generate Random 256-bit Key").clicked() {
                                    self.config.encryption_key = CryptoEngine::generate_key_hex();
                                }
                                if ui.button("📋 Copy Key").clicked() {
                                    ctx.output_mut(|o| o.copied_text = self.config.encryption_key.clone());
                                }
                            });

                            ui.add_space(10.0);
                            ui.label(RichText::new("Tunnel Networking").strong().size(14.0));
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label("Virtual IP:");
                                ui.text_edit_singleline(&mut self.config.tun_ip);
                                ui.label("Gateway:");
                                ui.text_edit_singleline(&mut self.config.tun_gateway);
                            });

                            ui.horizontal(|ui| {
                                ui.label("MTU:");
                                let mut mtu_str = self.config.tun_mtu.to_string();
                                if ui.text_edit_singleline(&mut mtu_str).changed() {
                                    if let Ok(m) = mtu_str.parse() {
                                        self.config.tun_mtu = m;
                                    }
                                }
                                ui.label("Jitter Timeout (ms):");
                                let mut jb_str = self.config.jitter_buffer_timeout_ms.to_string();
                                if ui.text_edit_singleline(&mut jb_str).changed() {
                                    if let Ok(j) = jb_str.parse() {
                                        self.config.jitter_buffer_timeout_ms = j;
                                    }
                                }
                            });
                        }
                    }

                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Save & Close").strong()).clicked() {
                            let _ = self.config.save();
                            self.show_settings = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_settings = false;
                        }
                    });
                });
        }

        // ═══════════════════════ HELP MODAL ═══════════════════════
        if self.show_help {
            Window::new("❓ NetBond Quick Guide")
                .collapsible(false)
                .resizable(false)
                .min_width(500.0)
                .show(ctx, |ui| {
                    ui.label(RichText::new("Two Modes of Operation").strong().size(14.0));
                    ui.add_space(6.0);

                    ui.label(RichText::new("⚡ Local Multi-WAN Mode (No VPS Required)").strong().size(13.0).color(Theme::ACCENT_PRIMARY));
                    ui.label("Runs a local SOCKS5/HTTP proxy that distributes outbound TCP connections across all your physical adapters (Wi-Fi, Ethernet, Mobile Hotspot) using round-robin scheduling.");
                    ui.label(RichText::new("Best for: Multi-connection downloads, browsers with many tabs, Steam/game launchers, download managers, torrents.").size(11.0).color(Theme::TEXT_MUTED));
                    ui.label(RichText::new("Note: Each individual TCP connection still uses one adapter. Multiple connections are spread across adapters.").size(11.0).color(Theme::ACCENT_WARNING));
                    ui.add_space(8.0);

                    ui.label(RichText::new("🌐 VPS Tunnel Mode (Full Packet-Level Bonding)").strong().size(13.0).color(Theme::ACCENT_PRIMARY));
                    ui.label("Creates a kernel-level virtual network adapter (Wintun) that captures ALL OS traffic and multiplexes it across your physical connections through a remote VPS server.");
                    ui.label(RichText::new("Best for: True bandwidth aggregation of single connections, gaming, VoIP, streaming.").size(11.0).color(Theme::TEXT_MUTED));
                    ui.add_space(8.0);

                    ui.label(RichText::new("Requirements:").strong());
                    ui.label("1. Connect your PC to 2+ different network sources (e.g., Wi-Fi + Phone Hotspot).");
                    ui.label("2. For Local Multi-WAN: No server needed. Just start and configure your apps to use the proxy.");
                    ui.label("3. For VPS Tunnel: Deploy the NetBond server on a Linux VPS. Run as Administrator.");
                    ui.add_space(12.0);
                    if ui.button("Close").clicked() {
                        self.show_help = false;
                    }
                });
        }
    }
}
