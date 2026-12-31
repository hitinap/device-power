use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke, Vec2};
use tray_icon::TrayIcon;

use crate::model::{BatteryState, Device};
use crate::platform;
use crate::tray::{self, TrayAction};

fn background_color() -> Color32 {
    Color32::from_rgba_unmultiplied(20, 24, 32, 226)
}
fn card_color() -> Color32 {
    Color32::from_rgba_unmultiplied(39, 46, 60, 218)
}
const TEXT_MAIN: Color32 = Color32::from_rgb(238, 241, 247);
const TEXT_MUTED: Color32 = Color32::from_rgb(145, 154, 171);
const ACCENT: Color32 = Color32::from_rgb(91, 135, 255);
const GREEN: Color32 = Color32::from_rgb(91, 204, 151);
const AMBER: Color32 = Color32::from_rgb(232, 177, 86);

pub struct DevicePowerApp {
    devices: Vec<Device>,
    device_receiver: Receiver<Vec<Device>>,
    tray_receiver: Receiver<TrayAction>,
    _tray_icon: Option<TrayIcon>,
    refresh_requested: Arc<AtomicBool>,
    visible: bool,
    quitting: bool,
    last_shown: Option<Instant>,
    popup_animation: Option<(Instant, egui::Pos2, egui::Pos2)>,
    last_scan: Option<Instant>,
    tray_error: Option<String>,
}

impl DevicePowerApp {
    pub fn new(creation_context: &eframe::CreationContext<'_>) -> Self {
        configure_theme(&creation_context.egui_ctx);

        let (device_sender, device_receiver) = mpsc::channel();
        let refresh_requested = Arc::new(AtomicBool::new(true));
        start_device_monitor(
            device_sender,
            creation_context.egui_ctx.clone(),
            Arc::clone(&refresh_requested),
        );

        let (tray_icon, tray_receiver, tray_error) = match tray::create_tray(creation_context.egui_ctx.clone()) {
            Ok((icon, receiver)) => (Some(icon), receiver, None),
            Err(error) => {
                let (_sender, receiver) = mpsc::channel();
                (None, receiver, Some(error))
            }
        };

        let visible = std::env::args().any(|arg| arg == "--show") || tray_error.is_some();
        if visible {
            creation_context.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        creation_context.egui_ctx.request_repaint();

        Self {
            devices: Vec::new(),
            device_receiver,
            tray_receiver,
            _tray_icon: tray_icon,
            refresh_requested,
            visible,
            quitting: false,
            last_shown: if visible { Some(Instant::now()) } else { None },
            popup_animation: None,
            last_scan: None,
            tray_error,
        }
    }

    fn handle_background_messages(&mut self, ctx: &egui::Context) {
        while let Ok(devices) = self.device_receiver.try_recv() {
            self.devices = devices;
            self.last_scan = Some(Instant::now());
        }

        while let Ok(action) = self.tray_receiver.try_recv() {
            match action {
                TrayAction::ToggleWindow { tray_rect } => {
                    self.visible = !self.visible;
                    if self.visible {
                        let target = self.popup_position(ctx, tray_rect);
                        let start = target + egui::vec2(0.0, 10.0);
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(start));
                        self.popup_animation = Some((Instant::now(), start, target));
                        self.last_shown = Some(Instant::now());
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(self.visible));
                }
                TrayAction::ShowWindow => {
                    self.visible = true;
                    self.last_shown = Some(Instant::now());
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
                TrayAction::Refresh => {
                    self.refresh_requested.store(true, Ordering::Relaxed);
                }
                TrayAction::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    // Match the Windows calendar flyout placement, but return the final position
    // so the popup can animate into place with a subtle upward motion.
    fn popup_position(&self, ctx: &egui::Context, tray_rect: [f64; 4]) -> egui::Pos2 {
        let [tray_x, tray_y, _, _] = tray_rect;
        let scale = ctx.pixels_per_point() as f64;
        let popup_width = 390.0 * scale;
        let popup_height = 520.0 * scale;
        let (work_left, work_top, work_right, work_bottom) = monitor_work_area(tray_x, tray_y)
            .unwrap_or((0, 0, (tray_x + popup_width) as i32, (tray_y + popup_height) as i32));
        let x = (work_right as f64 - popup_width).max(work_left as f64);
        let y = (work_bottom as f64 - popup_height).max(work_top as f64);
        egui::pos2((x / scale) as f32, (y / scale) as f32)
    }

    fn render_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Мои устройства").size(23.0).strong().color(TEXT_MAIN));
                ui.label(RichText::new("Уровень заряда и состояние подключения").size(12.0).color(TEXT_MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = ui.add_sized(
                    Vec2::new(34.0, 34.0),
                    egui::Button::new(RichText::new("×").size(21.0).color(TEXT_MUTED))
                        .fill(Color32::from_rgb(38, 47, 65)),
                );
                if close.clicked() {
                    self.visible = false;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(false));
                }
                let refresh = ui.add_sized(
                    Vec2::new(38.0, 34.0),
                    egui::Button::new(RichText::new("↻").size(21.0).color(TEXT_MAIN))
                        .fill(Color32::from_rgb(38, 47, 65)),
                );
                if refresh.clicked() {
                    self.refresh_requested.store(true, Ordering::Relaxed);
                }
            });
        });
        ui.add_space(16.0);
        ui.separator();
        ui.add_space(10.0);
    }

    fn render_device(&self, ui: &mut egui::Ui, device: &Device) {
        egui::Frame::group(ui.style())
            .fill(card_color())
            .stroke(Stroke::new(1.0, Color32::from_rgb(42, 49, 63)))
            .inner_margin(egui::Margin::same(13))
            .show(ui, |ui| {
                // Force the card to fill the scroll area's content width so its
                // left and right outer margins are identical.
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::splat(42.0),
                        egui::Label::new(
                            RichText::new(device.kind.glyph())
                                .size(25.0)
                                .color(ACCENT),
                        )
                        .sense(egui::Sense::hover()),
                    );

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&device.name)
                                .size(14.0)
                                .strong()
                                .color(TEXT_MAIN),
                        );
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(device.kind.label()).size(11.0).color(TEXT_MUTED));
                            ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                            ui.label(RichText::new(device.connection.label()).size(11.0).color(TEXT_MUTED));
                        });
                    });
                });

                ui.add_space(11.0);
                match &device.battery {
                    BatteryState::Level(level) => {
                        let level = *level;
                        ui.horizontal(|ui| {
                            let label_color = if level <= 15 { AMBER } else { GREEN };
                            ui.label(RichText::new(format!("{level}%")).size(19.0).strong().color(label_color));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new("Заряд батареи").size(11.0).color(TEXT_MUTED));
                            });
                        });
                        let progress_color = if level <= 15 { AMBER } else { ACCENT };
                        ui.add(
                            egui::ProgressBar::new(level as f32 / 100.0)
                                .desired_height(7.0)
                                .fill(progress_color)
                                .corner_radius(egui::CornerRadius::same(4)),
                        );
                    }
                    BatteryState::Connected => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("●").size(12.0).color(GREEN));
                            ui.label(RichText::new("Подключено").size(13.0).strong().color(GREEN));
                        });
                    }
                    BatteryState::Unavailable => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("●").size(12.0).color(AMBER));
                            ui.label(RichText::new("Заряд недоступен").size(13.0).color(TEXT_MUTED));
                        });
                    }
                }
            });
    }

    fn render_empty_state(&self, ui: &mut egui::Ui) {
        ui.add_space(35.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("⌁").size(42.0).color(ACCENT));
            ui.add_space(8.0);
            ui.label(RichText::new("Устройства не найдены").size(16.0).strong().color(TEXT_MAIN));
            ui.add_space(5.0);
            ui.label(
                RichText::new("Подключите мышь, клавиатуру или наушники.")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            ui.label(
                RichText::new("Список обновится автоматически.")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
        });
    }
}

impl eframe::App for DevicePowerApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_background_messages(ctx);
        // Behave like a native popup: dismiss it when focus moves to another window.
        // A short grace period prevents the opening click itself from dismissing it.
        if self.visible
            && self.last_shown.is_some_and(|shown| shown.elapsed() > Duration::from_millis(250))
            && ctx.input(|input| input.viewport().focused) == Some(false)
        {
            self.visible = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        // A short 150 ms slide-up gives the flyout a restrained native-Windows
        // feel. Position is animated in logical points and remains DPI-aware.
        if let Some((started, from, to)) = self.popup_animation {
            let progress = (started.elapsed().as_secs_f32() / 0.15).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - progress).powi(3);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(from.lerp(to, eased)));
            if progress >= 1.0 {
                self.popup_animation = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        // eframe continues to call logic while the root window is hidden if a
        // repaint is requested. This keeps tray clicks and background scans alive.
        ctx.request_repaint_after(Duration::from_secs(2));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.visible = false;
        }

        egui::Frame::new()
            .fill(background_color())
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                self.render_header(ui);

                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("УСТРОЙСТВА · {}", self.devices.len()))
                        .size(10.0)
                        .strong()
                        .color(TEXT_MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("АВТООБНОВЛЕНИЕ").size(9.0).color(TEXT_MUTED));
                    });
                });
                ui.add_space(10.0);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.devices.is_empty() {
                            self.render_empty_state(ui);
                        } else {
                            for device in &self.devices {
                                self.render_device(ui, device);
                                ui.add_space(9.0);
                            }
                        }
                    });

                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(8.0);
                    if let Some(error) = &self.tray_error {
                        ui.label(RichText::new(format!("Не удалось создать значок в трее: {error}"))
                            .size(10.0)
                            .color(AMBER));
                    }
                    ui.label(RichText::new("Device Power · работает в системном трее")
                        .size(10.0)
                        .color(TEXT_MUTED));
                });
            });
    }
}

#[cfg(target_os = "windows")]
fn monitor_work_area(x: f64, y: f64) -> Option<(i32, i32, i32, i32)> {
    use std::ffi::c_void;
    type Hmonitor = *mut c_void;
    #[repr(C)]
    struct Point { x: i32, y: i32 }
    #[repr(C)]
    struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
    #[repr(C)]
    struct MonitorInfo { cb_size: u32, rc_monitor: Rect, rc_work: Rect, dw_flags: u32 }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromPoint(point: Point, flags: u32) -> Hmonitor;
        fn GetMonitorInfoW(monitor: Hmonitor, info: *mut MonitorInfo) -> i32;
    }
    let point = Point { x: x as i32, y: y as i32 };
    let monitor = unsafe { MonitorFromPoint(point, 2) }; // MONITOR_DEFAULTTONEAREST
    if monitor.is_null() { return None; }
    let mut info = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        rc_monitor: Rect { left: 0, top: 0, right: 0, bottom: 0 },
        rc_work: Rect { left: 0, top: 0, right: 0, bottom: 0 },
        dw_flags: 0,
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return None; }
    Some((info.rc_work.left, info.rc_work.top, info.rc_work.right, info.rc_work.bottom))
}

#[cfg(not(target_os = "windows"))]
fn monitor_work_area(_x: f64, _y: f64) -> Option<(i32, i32, i32, i32)> { None }

fn configure_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = background_color();
    visuals.window_fill = background_color();
    visuals.override_text_color = Some(TEXT_MAIN);
    visuals.widgets.noninteractive.bg_fill = card_color();
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(34, 41, 54);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 61, 84);
    visuals.widgets.active.bg_fill = Color32::from_rgb(54, 83, 145);
    visuals.selection.bg_fill = ACCENT;
    ctx.set_visuals(visuals);
    // Keep egui default spacing for compatibility across eframe versions.
}

fn start_device_monitor(
    sender: mpsc::Sender<Vec<Device>>,
    repaint_context: egui::Context,
    refresh_requested: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let mut next_scan = Instant::now();
        loop {
            let force_refresh = refresh_requested.swap(false, Ordering::Relaxed);
            if force_refresh || Instant::now() >= next_scan {
                let devices = platform::scan_devices();
                if sender.send(devices).is_err() {
                    break;
                }
                repaint_context.request_repaint();
                next_scan = Instant::now() + Duration::from_secs(6);
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}
