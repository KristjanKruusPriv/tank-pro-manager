use eframe::egui::{self, CursorIcon, ResizeDirection, ViewportCommand};

pub fn controls(ui: &mut egui::Ui) {
    let maximized = ui.input(|input| input.viewport().maximized == Some(true));
    let (size_label, size_symbol) = if maximized { ("Restore", "▣") } else { ("Maximize", "□") };
    let controls = [
        ("Close", "×", ViewportCommand::Close),
        (size_label, size_symbol, ViewportCommand::Maximized(!maximized)),
        ("Minimize", "−", ViewportCommand::Minimized(true)),
    ];
    for (label, symbol, action) in &controls {
        let response = ui.add_sized([30.0, 30.0], egui::Button::new(egui::RichText::new(*symbol).size(15.0)).frame(false))
            .on_hover_text(*label);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        if response.clicked() {
            ui.ctx().send_viewport_cmd(action.clone());
        }
    }
    let response = ui.menu_button("Menu", |ui| {
        for (label, _, action) in controls.iter().rev() {
            if ui.button(*label).clicked() {
                ui.ctx().send_viewport_cmd(action.clone());
                ui.close_menu();
            }
        }
    }).response.on_hover_text("System menu");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "System"));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
    });
}

pub fn drag_area(ui: &mut egui::Ui) {
    let desired = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let drag = ui.allocate_response(desired, egui::Sense::click_and_drag());
    if drag.double_clicked() {
        let maximized = ui.input(|input| input.viewport().maximized == Some(true));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if drag.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub fn resize_from_edge(ctx: &egui::Context) {
    let (pointer, pressed, maximized) = ctx.input(|input| {
        (input.pointer.hover_pos(), input.pointer.primary_pressed(), input.viewport().maximized == Some(true))
    });
    let Some(pointer) = pointer.filter(|_| !maximized) else { return };
    let bounds = ctx.screen_rect();
    let edge = 5.0;
    let x = if pointer.x < bounds.left() + edge { -1 }
        else if pointer.x > bounds.right() - edge { 1 } else { 0 };
    let y = if pointer.y < bounds.top() + edge { -1 }
        else if pointer.y > bounds.bottom() - edge { 1 } else { 0 };
    let (direction, cursor) = match (x, y) {
        (-1, -1) => (ResizeDirection::NorthWest, CursorIcon::ResizeNwSe),
        (1, -1) => (ResizeDirection::NorthEast, CursorIcon::ResizeNeSw),
        (-1, 1) => (ResizeDirection::SouthWest, CursorIcon::ResizeNeSw),
        (1, 1) => (ResizeDirection::SouthEast, CursorIcon::ResizeNwSe),
        (-1, _) => (ResizeDirection::West, CursorIcon::ResizeHorizontal),
        (1, _) => (ResizeDirection::East, CursorIcon::ResizeHorizontal),
        (_, -1) => (ResizeDirection::North, CursorIcon::ResizeVertical),
        (_, 1) => (ResizeDirection::South, CursorIcon::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}
