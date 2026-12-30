use std::sync::{Arc, mpsc};

use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    ToggleWindow { tray_rect: [f64; 4] },
    ShowWindow,
    Refresh,
    Quit,
}

pub fn create_tray(
    repaint_context: eframe::egui::Context,
) -> Result<(TrayIcon, mpsc::Receiver<TrayAction>), String> {
    let (sender, receiver) = mpsc::channel::<TrayAction>();

    let open_item = MenuItem::new("Открыть", true, None);
    let refresh_item = MenuItem::new("Обновить", true, None);
    let quit_item = MenuItem::new("Выход", true, None);
    let open_id = open_item.id().clone();
    let refresh_id = refresh_item.id().clone();
    let quit_id = quit_item.id().clone();

    let menu = Menu::new();
    menu.append(&open_item).map_err(|error| error.to_string())?;
    menu.append(&refresh_item).map_err(|error| error.to_string())?;
    menu.append(&quit_item).map_err(|error| error.to_string())?;

    let click_sender = sender.clone();
    let click_context = repaint_context.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            rect,
            button: tray_icon::MouseButton::Left,
            button_state: tray_icon::MouseButtonState::Up,
            ..
        } = event
        {
            let _ = click_sender.send(TrayAction::ToggleWindow {
                tray_rect: [
                    rect.position.x,
                    rect.position.y,
                    rect.size.width as f64,
                    rect.size.height as f64,
                ],
            });
            click_context.request_repaint();
        }
    }));

    let menu_sender = sender.clone();
    let menu_context = repaint_context;
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let action = if event.id == open_id {
            Some(TrayAction::ShowWindow)
        } else if event.id == refresh_id {
            Some(TrayAction::Refresh)
        } else if event.id == quit_id {
            Some(TrayAction::Quit)
        } else {
            None
        };
        if let Some(action) = action {
            let _ = menu_sender.send(action);
            menu_context.request_repaint();
        }
    })));

    let icon = make_tray_icon().map_err(|error| error.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("Device Power — заряд подключённых устройств")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()
        .map_err(|error| error.to_string())?;

    Ok((tray, receiver))
}

fn make_tray_icon() -> Result<Icon, tray_icon::BadIcon> {
    // 32×32 blue tile with a simple white battery glyph.
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];

    for y in 0..size {
        for x in 0..size {
            let rounded = (x >= 4 && x <= 27 && y >= 4 && y <= 27)
                || ((x >= 3 && x <= 28) && (y >= 7 && y <= 24));
            if rounded {
                let offset = (y * size + x) * 4;
                rgba[offset..offset + 4].copy_from_slice(&[62, 112, 235, 255]);
            }
        }
    }

    // Battery outline and terminal.
    for y in 9..24 {
        for x in 9..23 {
            if x == 9 || x == 22 || y == 9 || y == 23 {
                set_pixel(&mut rgba, size, x, y, [255, 255, 255, 255]);
            }
        }
    }
    for y in 13..20 {
        for x in 23..26 {
            set_pixel(&mut rgba, size, x, y, [255, 255, 255, 255]);
        }
    }
    for y in 12..21 {
        for x in 12..20 {
            set_pixel(&mut rgba, size, x, y, [255, 255, 255, 255]);
        }
    }

    Icon::from_rgba(rgba, size as u32, size as u32)
}

fn set_pixel(buffer: &mut [u8], size: usize, x: usize, y: usize, color: [u8; 4]) {
    let offset = (y * size + x) * 4;
    buffer[offset..offset + 4].copy_from_slice(&color);
}
