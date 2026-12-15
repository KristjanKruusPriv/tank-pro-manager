use super::*;
use egui::{pos2, vec2, Align2, FontId, Pos2, Rect, Sense, StrokeKind};

fn accent(index: usize) -> Color32 {
    let [r,g,b] = [
        [255,54,133], [220,74,255], [172,106,255], [255,103,55], [25,207,231],
        [82,151,255], [39,213,188], [224,94,219], [255,195,52], [58,188,255],
    ][index];
    Color32::from_rgb(r,g,b)
}

fn symbol(p: &egui::Painter, rect: Rect, index: usize, active: bool) {
    let color = if active { accent(index) } else { Color32::from_rgb(105,115,142) };
    let tint = |alpha| Color32::from_rgba_unmultiplied(color.r(),color.g(),color.b(),alpha);
    let bg = if active { tint(11) } else { SURFACE };
    let s = rect.width()/64.0;
    let c = rect.center();
    let at = |x,y| c + vec2(x,y)*s;
    let stroke = Stroke::new(1.7*s, color);
    p.rect(rect, 11, bg, Stroke::new(1.0_f32, tint(85)), StrokeKind::Inside);
    match index {
        0 => {
            p.add(egui::Shape::closed_line(vec![at(-8.,-16.),at(8.,-16.),at(6.,16.),at(-6.,16.)],stroke));
            for y in -4..=4 {
                p.line_segment([at(-4.,y as f32*3.),at(4.,y as f32*3.)],stroke);
            }
        }
        1 | 2 => {
            let points = (0..96).map(|i| {
                let t = std::f32::consts::TAU*i as f32/96.;
                c + Vec2::angled(t)*s*(15. + (t*10.).sin()*1.1)
            }).collect();
            p.add(egui::Shape::closed_line(points,stroke));
            p.circle_stroke(c,15.*s,stroke);
        }
        3 => for x in [-11.,0.,11.] {
            for y in [-6.,6.] { p.circle_filled(at(x,y),3.2*s,color); }
        }
        4 => for x in [-11.,-4.,3.,10.] {
            p.circle_filled(at(x,0.),2.4*s,color);
            if x == -11. { p.line_segment([at(x,-4.),at(x,4.)],Stroke::new(3.*s,color)); }
        }
        5 => {
            p.rect_stroke(Rect::from_center_size(c,vec2(21.,32.)*s), 6, stroke, StrokeKind::Inside);
            p.circle_stroke(at(0.,-7.),3.8*s,stroke);
            p.circle_stroke(at(0.,6.),5.*s,stroke);
        }
        6 => for (x,y) in [(-11.,-9.), (0.,9.), (11.,-9.)] {
            p.line_segment([at(x,-16.),at(x,y-3.)],stroke);
            p.circle_stroke(at(x,y),3.*s,stroke);
            p.line_segment([at(x,y+3.),at(x,16.)],stroke);
        }
        7 => for x in [-5.,5.] { p.circle_stroke(at(x,0.),15.*s,stroke); }
        _ => for i in 0..4 {
            let center = if index == 8 { at(-12.+10.*i as f32,0.) } else { c };
            let radius = (15.-3.*i as f32)*s;
            if (index == 8 && i == 0) || (index == 9 && i == 3) {
                p.circle_stroke(center,radius,stroke);
            } else {
                for j in 0..20 {
                    p.circle_filled(center+Vec2::angled(j as f32*std::f32::consts::TAU/20.)*radius,0.8*s,color);
                }
            }
        }
    }
}

const ART: [&[u8]; EFFECTS.len()] = [
    include_bytes!("../assets/wah.png"), include_bytes!("../assets/fx1.png"),
    include_bytes!("../assets/fx2.png"), include_bytes!("../assets/drive.png"),
    include_bytes!("../assets/nam.png"), include_bytes!("../assets/cab.png"),
    include_bytes!("../assets/eq.png"), include_bytes!("../assets/mod.png"),
    include_bytes!("../assets/delay.png"), include_bytes!("../assets/reverb.png"),
];

pub(super) fn load_images(ctx: &egui::Context) -> [egui::TextureHandle; EFFECTS.len()] {
    std::array::from_fn(|index| {
        let rgba = image::load_from_memory(ART[index]).expect("valid bundled module image").into_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        ctx.load_texture(EFFECTS[index].0, egui::ColorImage::from_rgba_unmultiplied(size, &rgba), egui::TextureOptions::LINEAR)
    })
}

#[derive(Clone, Copy)]
struct BlockDrag { slot: u16, block: usize }

fn paint_image(painter: &egui::Painter, texture: &egui::TextureHandle, area: Rect, tint: Color32) -> Rect {
    let size = texture.size_vec2();
    let scale = (area.width() / size.x).min(area.height() / size.y);
    let rect = Rect::from_center_size(area.center(), size * scale);
    painter.image(texture.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), tint);
    rect
}

// Firmware 40 model order. Each control holds its label, minimum, maximum and default.
#[derive(Deserialize)]
pub(super) struct Model(String, Vec<(String, i16, i16, i16)>);

impl Model {
    pub(super) fn defaults(&self) -> [i16; 12] {
        std::array::from_fn(|i| self.1.get(i).map_or(0, |param| param.3))
    }
}

pub(super) fn models(block: usize) -> &'static [Model] {
    static CATALOG: std::sync::LazyLock<Vec<Vec<Model>>> = std::sync::LazyLock::new(||
        serde_json::from_str(include_str!("../../tankpro/effects.json")).expect("valid effect catalog"));
    &CATALOG[if block == 2 { 1 } else { block }]
}

pub(super) fn knob(ui: &mut egui::Ui, (short,label): (&str,&str), value: &mut i16,
    (min,max): (i16,i16), c: Pos2, radius: f32, color: Color32) -> egui::Response {
    let id = ui.id().with((short, label));
    let fader = short == "EQ";
    let cut = short == "Cuts";
    let logarithmic = cut || (label == "Freq" && min == 20);
    let size = if fader { vec2(36.,radius*2.+14.) } else { Vec2::splat(radius*2.0+5.0) };
    let hit = Rect::from_center_size(c, size);
    let mut response = ui.interact(hit, id, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeVertical)
        .on_hover_text(if cut {
            format!("{label}   ·   20 Hz to 20 kHz   ·   Drag vertically or use ↑ and ↓. Double-click to turn off.")
        } else { format!("{label}   {min} … {max}   ·   Drag vertically or use ↑ and ↓") });
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), format!("{short} {label}")));
    if response.drag_started() { ui.data_mut(|d| d.insert_temp(id, *value)); }
    let old = *value;
    if cut && response.double_clicked() {
        *value = if min == 19 { min } else { max };
    } else if fader && (response.clicked() || response.dragged()) {
        if let Some(pos) = response.interact_pointer_pos() {
            *value = egui::remap_clamp(pos.y, c.y-radius..=c.y+radius, max as f32..=min as f32).round() as i16;
        }
    } else if response.dragged() {
        let start = ui.data(|d| d.get_temp::<i16>(id)).unwrap_or(old);
        let delta = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).map_or(0.0, |(a,b)| a.y-b.y));
        let next = if logarithmic {
            start as f32 * 1000.0f32.powf(delta/220.0)
        } else {
            start as f32 + delta * f32::from(max-min)/130.0
        };
        *value = next.round().clamp(min as f32, max as f32) as i16;
    } else if response.clicked() && min == 0 && max == 1 {
        *value = i16::from(old == 0);
    } else if response.has_focus() && response.enabled() {
        let step = ui.input(|i| i16::from(i.key_pressed(egui::Key::ArrowUp)) - i16::from(i.key_pressed(egui::Key::ArrowDown)));
        if step != 0 { *value = old.saturating_add(step).clamp(min,max); }
    }
    let display = match label {
        _ if cut && (*value == 19 || *value == 20001) => "Off".to_owned(),
        _ if cut => value.to_string(),
        "Freq" if *value >= 1000 => format!("{:.1}k", *value as f32/1000.0),
        "Q" if short.starts_with('P') => format!("{:.1}", *value as f32/10.0),
        "Gain" if short.starts_with('P') => format!("{value}dB"),
        "Detect" if *value == 0 => "Input".to_owned(),
        "Detect" if *value == 1 => "FX".to_owned(),
        "Sync" => if *value == 0 { "Off" } else { "On" }.to_owned(),
        "High Cut" => format!("{:.1}k", *value as f32 / 10.0),
        "Speed" if min == 1 => format!("{:.1}", *value as f32 / 10.0),
        "Time" => format!("{}ms", *value),
        _ if short == "EQ" => format!("{:.1}", *value as f32 / 2.0),
        _ => value.to_string(),
    };
    let t = if logarithmic { (*value as f32/20.0).log10()/3.0 }
        else { (f32::from(*value)-min as f32) / f32::from(max-min) };
    let hover = response.has_focus() || response.hovered();
    if fader {
        let p = ui.painter();
        let top = c.y-radius;
        let bottom = c.y+radius;
        p.vline(c.x,top..=bottom,Stroke::new(5.0_f32,Color32::BLACK));
        let thumb = Rect::from_center_size(pos2(c.x,bottom-2.*radius*t),vec2(28.,14.));
        p.rect(thumb,3,Color32::from_gray(65),Stroke::new(1.0_f32,if hover { TEXT } else { MUTED }),StrokeKind::Inside);
        p.hline(thumb.x_range().shrink(2.),thumb.center().y,Stroke::new(2.0_f32,color));
        p.text(pos2(c.x,top-12.),Align2::CENTER_CENTER,label,FontId::proportional(11.),TEXT);
        p.text(pos2(c.x,bottom+16.),Align2::CENTER_CENTER,display,FontId::monospace(12.),color);
    } else {
        dial(ui.painter(), c, radius, color, t, &display, label, hover);
    }
    if old != *value { response.mark_changed(); }
    response
}

fn dial(p: &egui::Painter, c: Pos2, r: f32, color: Color32, t: f32, display: &str, label: &str, hover: bool) {
    let point = |fraction:f32| c + Vec2::angled(std::f32::consts::PI * (0.75 + 1.5*fraction))*r;
    let arc = |end:f32, ink| {
        let points = (0..=48).map(|i| point(end*i as f32/48.0)).collect();
        p.add(egui::Shape::line(points, Stroke::new(4.0_f32, ink)));
    };
    if r > 20.0 {
        for step in 0..=20 {
            let edge = point(step as f32 / 20.0);
            let dir = (edge-c).normalized();
            let major = step%5 == 0;
            p.line_segment([edge+dir*4.0,edge+dir*if major { 8.0 } else { 6.0 }],
                Stroke::new(1.0_f32, if major { MUTED } else { Color32::from_gray(72) }));
        }
    }
    p.circle_filled(c+vec2(0.0, 2.0), r-1.0, BACKGROUND);
    p.circle(c, r-4.0, SURFACE, Stroke::new(1.0_f32, if hover { TEXT } else { Color32::from_gray(57) }));
    arc(1.0, Color32::from_rgb(50,56,74));
    arc(t.clamp(0.0,1.0), color);
    p.circle_filled(point(t.clamp(0.0,1.0)), 3.0, color);
    if r > 22.0 {
        let dir = (point(t.clamp(0.0,1.0))-c).normalized();
        p.line_segment([c+dir*(r-5.0),c+dir*(r-10.0)],Stroke::new(2.0_f32,TEXT));
    }
    let font = FontId::proportional(if r < 22.0 || display.len() > 5 { 10.0 } else { 13.0 });
    p.text(c, Align2::CENTER_CENTER, display, font, TEXT);
    p.text(c+vec2(0.0,r+10.0), Align2::CENTER_CENTER, label, FontId::proportional(12.0), TEXT);
}

pub(super) fn tap_tempo(ui: &mut egui::Ui, tap: &mut Option<std::time::Instant>, bpm: &mut i16) -> bool {
    if !ui.add_sized([46.0,28.0],egui::Button::new("TAP")).clicked() { return false; }
    let now = std::time::Instant::now();
    let Some(last) = tap.replace(now) else { return false };
    let seconds = (now-last).as_secs_f32();
    if !(0.25..=1.5).contains(&seconds) { return false; }
    let previous = *bpm;
    *bpm = (60.0/seconds).round() as i16;
    *bpm != previous
}

pub(super) fn bar(ui: &mut egui::Ui, label: &str, value: &mut i16, min: i16, max: i16, width: f32) -> bool {
    let old = *value;
    let (rect, _) = ui.allocate_exact_size(vec2(width,28.0), Sense::hover());
    let id = ui.id().with(label);
    let track = rect.shrink2(vec2(28.0,0.0));
    let response = ui.interact(track, id, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(old), label));
    let p = ui.painter();
    p.rect_filled(rect, 6, SURFACE);
    for (x, sign, step) in [(rect.left()+14.0,"−",-1),(rect.right()-14.0,"+",1)] {
        let c = pos2(x,rect.center().y);
        let hit = ui.interact(Rect::from_center_size(c,Vec2::splat(28.0)),id.with(step),Sense::click());
        hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), format!("{label} {sign}")));
        if hit.clicked() { *value = old.saturating_add(step).clamp(min,max); }
        p.text(c,Align2::CENTER_CENTER,sign,FontId::proportional(18.0),if hit.hovered() || hit.has_focus() { TEXT } else { ACCENT });
    }
    if response.dragged() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            *value = egui::remap_clamp(pos.x,track.x_range(),min as f32..=max as f32).round() as i16;
        }
    }
    if response.has_focus() && response.enabled() {
        let step = ui.input(|i| i16::from(i.key_pressed(egui::Key::ArrowRight)) - i16::from(i.key_pressed(egui::Key::ArrowLeft)));
        if step != 0 { *value = old.saturating_add(step).clamp(min,max); }
    }
    let fraction = ((f32::from(*value)-min as f32)/f32::from(max-min)).clamp(0.0,1.0);
    p.rect_filled(track.split_left_right_at_fraction(fraction).0,0,Color32::from_rgb(34,99,91));
    p.text(track.left_center()+vec2(9.0,0.0),Align2::LEFT_CENTER,label,FontId::proportional(13.0),TEXT);
    let display = match (label, *value) {
        ("Pan", 0) => "C".to_owned(),
        ("Pan", v) if v < 0 => format!("L{}", v.unsigned_abs()),
        ("Pan", v) => format!("R{v}"),
        _ => value.to_string(),
    };
    p.text(track.right_center()-vec2(9.0,0.0),Align2::RIGHT_CENTER,display,FontId::monospace(13.0),TEXT);
    if response.drag_started() { ui.data_mut(|d| d.insert_temp(id, old)); }
    if response.drag_stopped() {
        return ui.data(|d| d.get_temp::<i16>(id)).is_some_and(|start| start != *value);
    }
    old != *value && !response.dragged()
}

impl App {
    pub(super) fn chain(&mut self, ui: &mut egui::Ui) {
        let step = (ui.available_width()/10.).min(96.);
        let size = step*0.72;
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(),size+44.), Sense::hover());
        let mut drop = None;
        for (i,index) in self.draft.order.into_iter().enumerate() {
            let x = row.center().x + (i as f32 - 4.5)*step;
            let tile = Rect::from_min_size(pos2(x-size/2.,row.top()+10.), vec2(size,size+26.));
            if i > 0 {
                let start = pos2(x-step*0.57,tile.top()+size/2.);
                ui.painter().arrow(start,vec2(step*0.14,0.),Stroke::new(1.5_f32,Color32::from_gray(88)));
            }
            if let Some(insertion) = self.block_tile(ui, tile, index, step-size) {
                drop = Some(insertion);
            }
        }
        if let Some((source, target, after)) = drop {
            self.insert_block(source, target, after);
        }
        if let Some(drag) = egui::DragAndDrop::payload::<BlockDrag>(ui.ctx()) {
            if let Some(pointer) = ui.ctx().input(|input| input.pointer.interact_pos()) {
                let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.id().with("module ghost")));
                let area = Rect::from_center_size(pointer - vec2(0.,36.), Vec2::splat(56.));
                painter.rect_filled(area,11,SHELL);
                symbol(&painter,area,drag.block,self.draft.enabled[drag.block]);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        }
    }

    fn block_tile(&mut self, ui: &mut egui::Ui, tile: Rect, index: usize, gap: f32) -> Option<(usize, usize, bool)> {
        let (short, title) = EFFECTS[index];
        let on = self.draft.enabled[index];
        let selected = index == self.active_effect;
        let (art, footer) = tile.split_top_bottom_at_y(tile.bottom() - 26.0);
        let body = ui.interact(art, ui.id().with(("module", index)), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(format!("{title}   ·   Drag to reorder   ·   Right-click to toggle"));
        body.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,
            body.enabled(), selected, format!("{title} block")));
        body.dnd_set_drag_payload(BlockDrag { slot: self.slot, block: index });
        if body.clicked() {
            self.active_effect = index;
        }
        if body.has_focus() && body.enabled() {
            let position = self.draft.order.iter().position(|&block| block == index).unwrap();
            if position > 0 && ui.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowLeft)) {
                self.insert_block(index, self.draft.order[position - 1], false);
            } else if position + 1 < self.draft.order.len() && ui.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowRight)) {
                self.insert_block(index, self.draft.order[position + 1], true);
            }
        }

        let painter = ui.painter();
        if selected || body.hovered() || body.has_focus() {
            let border = if selected || body.has_focus() { ACCENT } else { MUTED };
            painter.rect_stroke(art.expand(4.), 14, Stroke::new(1.6_f32,border), StrokeKind::Inside);
        }
        symbol(painter,art,index,on);
        let toggle = ui.interact(footer, ui.id().with(("module bypass", index)), Sense::click())
            .on_hover_text(if on { "Bypass this block" } else { "Enable this block" });
        toggle.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, toggle.enabled(), on, format!("{title} enabled")));
        if toggle.clicked() || body.secondary_clicked() {
            self.active_effect = index;
            self.draft.enabled[index] = !on;
            self.live_edit();
        }
        let ink = if toggle.hovered() || toggle.has_focus() { TEXT } else if on { accent(index) } else { MUTED };
        painter.text(footer.center()+vec2(0.,3.), Align2::CENTER_CENTER, short, FontId::proportional(13.), ink);

        let drag = egui::DragAndDrop::payload::<BlockDrag>(ui.ctx())?;
        if !ui.is_enabled() || drag.slot != self.slot || drag.block == index
            || !ui.rect_contains_pointer(tile.expand2(vec2(gap / 2.0, 0.0))) {
            return None;
        }
        let pointer = ui.input(|input| input.pointer.interact_pos())?;
        let after = pointer.x > tile.center().x;
        let edge = if after { tile.right() + gap / 2.0 } else { tile.left() - gap / 2.0 };
        painter.vline(edge, tile.y_range().shrink(4.0), Stroke::new(2.5_f32, ACCENT));
        if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary)) {
            egui::DragAndDrop::take_payload::<BlockDrag>(ui.ctx());
            Some((drag.block, index, after))
        } else {
            None
        }
    }

    fn insert_block(&mut self, source: usize, target: usize, after: bool) {
        let order = &mut self.draft.order;
        let Some(from) = order.iter().position(|&block| block == source) else { return };
        let Some(target) = order.iter().position(|&block| block == target) else { return };
        let boundary = target + usize::from(after);
        let to = boundary - usize::from(from < boundary);
        if from < to {
            order[from..=to].rotate_left(1);
        } else if from > to {
            order[to..=from].rotate_right(1);
        } else {
            return;
        }
        self.active_effect = source;
        self.order_changed = true;
        self.live_edit();
    }

    pub(super) fn preset_levels(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 72.0) / 3.0;
            let mut vol = i16::from(self.draft.volume);
            if bar(ui, "Preset Vol", &mut vol, 0, 100, width) {
                self.live_edit();
            }
            self.draft.volume = vol as u8;
            if bar(ui, "Pan", &mut self.draft.pan, -100, 100, width) {
                self.pan_changed = true;
                self.live_edit();
            }
            let mut changed = bar(ui, "BPM", &mut self.draft.bpm, 40, 240, width);
            changed |= tap_tempo(ui, &mut self.tap, &mut self.draft.bpm);
            if changed {
                self.tempo_changed = true;
                self.live_edit();
            }
        });
    }

    pub(super) fn effect_details(&mut self, ui: &mut egui::Ui) {
        let index = self.active_effect;
        let model = self.draft.models[index];
        let (short, title) = EFFECTS[index];
        let color = accent(index);
        let stored = matches!(index, 3..=5);
        let choices = models(index);
        let selected = choices.get(if stored { 0 } else { usize::from(model) });
        let labels = selected.map_or(&[][..], |spec| spec.1.as_slice());
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(),42.), Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(header, 8, SHELL);
        let top = header.center().y;
        let left = header.left()+16.;
        painter.text(pos2(left, top), Align2::LEFT_CENTER, short, FontId::monospace(17.0), color);
        painter.text(header.right_center()-vec2(16.,0.),Align2::RIGHT_CENTER,
            if self.draft.enabled[index] { "ON" } else { "BYPASS" }, FontId::monospace(13.),
            if self.draft.enabled[index] { color } else { MUTED });
        let area = Rect::from_min_size(pos2(left+51.0, top-14.0), vec2(300.0, 28.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            if stored {
                self.hardware_model(ui, index, 232.0);
                return;
            }
            let mut choice = model;
            let current = selected.map_or_else(|| format!("{title} {}", u16::from(model)+1), |m| m.0.clone());
            egui::ComboBox::from_id_salt(("effect",index)).width(232.0).selected_text(&current).show_ui(ui, |ui| {
                for (id, item) in choices.iter().enumerate() {
                    ui.selectable_value(&mut choice, id as u8, &item.0);
                }
            }).response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), &current));
            if choice != model {
                self.draft.models[index] = choice;
                self.draft.parameters[index] = choices[usize::from(choice)].defaults();
                self.changed_models.insert(index,choice);
                self.knobs.retain(|key,_| *key/12 != index);
                for i in 0..choices[usize::from(choice)].1.len() {
                    self.knobs.insert(index*12+i,(choice,self.draft.parameters[index][i]));
                }
                self.live_edit();
            }
        });
        if self.draft.models[index] != model { return; }
        let labels = if labels.last().is_some_and(|p| p.0 == "S-Bpm") && self.draft.parameters[index][labels.len()-2] == 0 {
            &labels[..labels.len()-1]
        } else { labels };
        let height = ui.input(|i| (i.screen_rect().height()-406.).clamp(186.,432.));
        let rack = matches!(index,4..=6 | 8);
        let rows = if (!rack && labels.len()>4) || (index == 8 && labels.len()>6) { 2 } else { 1 };
        let height = if rows == 2 { height.max(272.) } else { height };
        let (stage, _) = ui.allocate_exact_size(vec2(ui.available_width(),height+16.), Sense::hover());
        let columns = labels.len().div_ceil(rows).max(1);
        let width = match index {
            0 => height*0.4 + (columns as f32*96.+48.).max(285.),
            4..=6 | 8 => (height*2.15).clamp(570.,850.),
            _ => (height*0.68).max(columns as f32*86.+40.),
        }.min(stage.width()-16.);
        let height = if index == 6 { height.min(width*0.33) } else if rack { height.min(width*0.49) } else { height };
        let face = Rect::from_center_size(stage.center(),vec2(width,height));
        let image = &self.module_images[index];
        let raised = |rect: Rect| painter.rect_filled(rect.translate(vec2(0.,3.)), 9, Color32::from_black_alpha(160));
        let (strip,switch) = match index {
            0 => {
                let (treadle,bank) = face.split_left_right_at_x(face.left()+height*0.4);
                let treadle = paint_image(&painter,image,treadle,Color32::WHITE);
                if let Some((name,min,max,_)) = labels.first().filter(|p| p.0 == "Value") {
                    let hit = ui.interact(treadle,ui.id().with("wah treadle"),Sense::click_and_drag())
                        .on_hover_cursor(egui::CursorIcon::ResizeVertical).on_hover_text("Drag to sweep the wah");
                    let track = treadle.y_range().shrink(18.);
                    let value = &mut self.draft.parameters[index][0];
                    hit.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), format!("Wah treadle {name}")));
                    if hit.dragged() || hit.clicked() {
                        if let Some(pos) = hit.interact_pointer_pos() {
                            *value = egui::remap_clamp(pos.y,track,*max as f32..=*min as f32).round() as i16;
                            self.knobs.insert(0,(model,*value));
                            self.dirty = true;
                        }
                    }
                    let y = egui::remap_clamp(*value as f32,*min as f32..=*max as f32,track.max..=track.min);
                    painter.hline(treadle.x_range().shrink(treadle.width()*0.16), y, Stroke::new(2.5_f32,color));
                    if hit.drag_stopped() || hit.clicked() { self.live_edit(); }
                }
                let bank = bank.shrink2(vec2(8.,height*0.04));
                raised(bank);
                painter.rect(bank,10,Color32::from_rgb(35,34,36),Stroke::new(2.0_f32,Color32::from_rgb(153,129,106)),StrokeKind::Inside);
                let (strip,base) = bank.split_top_bottom_at_y(bank.bottom()-(height*0.3).max(66.));
                (strip.shrink(5.), base.center())
            }
            4 | 5 => {
                let (grille,controls) = face.split_top_bottom_at_y(face.bottom()-(height*0.31).clamp(80.,120.));
                paint_image(&painter,image,grille,Color32::WHITE);
                let panel = Rect::from_center_size(controls.center(),vec2(width.min((columns as f32*115.+125.).max(505.)),controls.height()));
                raised(panel);
                let rim = if index == 4 { Color32::from_rgb(190,151,98) } else { MUTED };
                painter.rect(panel,7,Color32::from_rgb(32,31,31),Stroke::new(2.0_f32,rim),StrokeKind::Inside);
                let (strip,end) = panel.split_left_right_at_x(panel.right()-80.);
                (strip.shrink(6.),end.center())
            }
            _ => {
                painter.image(image.id(),face,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),Color32::WHITE);
                if index == 6 {
                    let (strip,end) = face.shrink2(vec2(width*0.065,height*0.18)).split_left_right_at_x(face.right()-width*0.065-68.);
                    (strip,end.center())
                } else {
                    let pad = if matches!(index, 3 | 8) { width*0.115 } else { width*0.075 };
                    let (strip,base) = face.shrink2(vec2(pad, height*0.06)).split_top_bottom_at_y(face.bottom()-(height*0.33).max(80.));
                    if index != 8 || rows > 1 {
                        painter.rect(strip,8,Color32::from_black_alpha(201),Stroke::new(1.0_f32,Color32::from_white_alpha(40)),StrokeKind::Inside);
                    }
                    (strip.shrink(5.),base.center())
                }
            }
        };
        let on = self.draft.enabled[index];
        let label_color = if matches!(index,1 | 2) { BACKGROUND } else { TEXT };
        if !matches!(index,4..=6) && height > 350. {
            let name = selected.map_or(title, |m| m.0.as_str());
            painter.text(pos2(switch.x,strip.bottom()+16.),Align2::CENTER_CENTER,name.to_uppercase(),FontId::monospace(14.),label_color);
        }
        let response = ui.interact(Rect::from_center_size(switch, vec2(76.0, 82.0)), ui.id().with(("foot",index)), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), on, format!("{short} footswitch")));
        if response.clicked() {
            self.draft.enabled[index] = !on;
            self.live_edit();
        }
        let light = switch - vec2(0.0, 27.0);
        if on { painter.circle_filled(light, 9.0, color.gamma_multiply(0.25)); }
        painter.circle_filled(light, 4.0, if on { color } else { Color32::from_gray(60) });
        painter.circle(switch, 17.0, Color32::from_gray(72), Stroke::new(2.0_f32, if response.hovered() || response.has_focus() { color } else { MUTED }));
        painter.circle(switch-vec2(0.0,1.0), 11.5, Color32::from_gray(179), Stroke::new(1.5_f32, TEXT));
        let row_height = strip.height()/rows as f32;
        let pitch = (strip.width()/columns as f32).min(118.);
        for (i, &(ref name, min, max, _)) in labels.iter().enumerate() {
            let label = name.as_str();
            let count = (labels.len()-i/columns*columns).min(columns);
            let x = (i%columns) as f32 - (count as f32 - 1.)/2.;
            let c = pos2(strip.center().x+x*pitch,strip.top()+row_height*(0.5+(i/columns) as f32)-6.);
            let value = &mut self.draft.parameters[index][i];
            let radius = (pitch*0.36).min(row_height*0.5-13.).clamp(14.,35.);
            let radius = if index == 6 { row_height/2.-24. } else if index == 8 && rows == 1 { radius.min(height*0.095) } else { radius };
            let response = knob(ui, (short,label), value, (min,max), c, radius, color);
            if response.changed() {
                self.knobs.insert(index*12+i, (model, *value));
                self.dirty = true;
            }
            if (response.drag_stopped() && self.knobs.contains_key(&(index*12+i))) || (response.changed() && !response.dragged()) {
                self.live_edit();
            }
        }
    }

    fn hardware_model(&mut self, ui: &mut egui::Ui, index: usize, width: f32) {
        let names = rows(if index == 4 { &self.state["amp_names"] } else { &self.models[index.to_string().as_str()] });
        let slots = preset_files::MODEL_SLOTS.iter().find(|&&(effect, _)| effect == index).map(|&(_, count)| count);
        let offline = !self.connected() && self.draft_raw.is_some();
        let original = self.draft.models[index];
        let mut model = original;
        let label = |slot: u8| {
            if names.is_empty() { format!("Model slot {}", u16::from(slot) + 1) } else { model_name(names, slot) }
        };
        let count = if offline { slots.map(usize::from).unwrap_or(0) } else { names.len().min(256) };
        if count > 0 {
            egui::ComboBox::from_id_salt(("hardware model", index)).width(width.min(232.0)).truncate()
                .selected_text(label(model)).show_ui(ui, |ui| {
                    for slot in 0..count {
                        ui.selectable_value(&mut model, slot as u8, label(slot as u8));
                    }
                }).response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), label(model))
                });
        } else if self.connected() {
            ui.label(RichText::new(label(model)).color(MUTED));
        } else if slots.is_some() {
            ui.label(RichText::new("Connect the pedal to select a model.").color(MUTED));
        }
        if model != original {
            self.draft.models[index] = model;
            for (key, (expected, _)) in &mut self.knobs {
                if *key / 12 == index { *expected = model; }
            }
            if offline {
                self.dirty = true;
            } else {
                self.changed_models.insert(index, model);
                self.live_edit();
            }
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
        use eframe::App as _;
        ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(820.0, 550.0))),
            events,
            ..Default::default()
        }, |ctx| app.update(ctx, &mut eframe::Frame::_new_kittest()))
    }

    fn control_center(app: &mut App, ctx: &egui::Context, label: &str) -> Pos2 {
        let output = frame(app, ctx, vec![]);
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        let rect = nodes.iter().find_map(|(_, node)| (node.label() == Some(label)).then(|| node.bounds()).flatten())
            .unwrap_or_else(|| panic!("No visible control named {label}"));
        pos2(((rect.x0 + rect.x1) / 2.0) as f32, ((rect.y0 + rect.y1) / 2.0) as f32)
    }

    fn click(app: &mut App, ctx: &egui::Context, label: &str) {
        let pos = control_center(app, ctx, label);
        for pressed in [true, false] {
            frame(app, ctx, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
    }

    fn drag(app: &mut App, ctx: &egui::Context, from: Pos2, to: Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        frame(app, ctx, vec![egui::Event::PointerMoved(from), button(from, true)]);
        frame(app, ctx, vec![egui::Event::PointerMoved(to)]);
        frame(app, ctx, vec![button(to, false)]);
    }

    #[test]
    fn catalog_models_have_bounded_controls_and_defaults() {
        for block in 0..10 {
            for model in models(block) {
                assert!((1..=12).contains(&model.1.len()));
                for (_,low,high,value) in &model.1 {
                    assert!(low < high && (low..=high).contains(&value));
                }
            }
        }
        assert_eq!(models(1)[16].0, "Octave");
        assert_eq!(models(2)[3].defaults()[0], -60);
    }

    #[test]
    fn filter_knobs_and_band_edits_keep_bypass() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.params.tab = 2;
        for (label, delta, key) in [("Cuts Low cut", -32., "low_cut"), ("Cuts High cut", 32., "high_cut"), ("P1 Freq", -16., "freq")] {
            let old = json!(app.params)["eq"][key].clone();
            let from = control_center(&mut app, &ctx, label);
            drag(&mut app, &ctx, from, from + vec2(0., delta));
            let eq = &json!(app.params)["eq"];
            assert_ne!(eq[key], old, "{label}");
            assert_eq!(eq["enabled"], false);
        }
    }

    #[test]
    fn changes_gate_model_and_drags_preset_level() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;
        let center = control_center(&mut app, &ctx, "Preset Vol");
        drag(&mut app, &ctx, center, center+vec2(60.0,0.0));
        assert!(app.dirty && app.draft.volume > 50);
        click(&mut app, &ctx, "Effect 1 block");
        click(&mut app, &ctx, "Noise Gate++");
        click(&mut app, &ctx, "Hard Gate");
        assert_eq!(app.draft.models[1],3);
        assert_eq!(app.draft.parameters[1][0],-60);
        assert_eq!(app.patch()["knobs"]["12"], json!([3,-60]));
    }

    #[test]
    fn knob_drag_and_footswitch_persist_with_the_preset() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;
        let start = control_center(&mut app, &ctx, "WAH Gain");
        drag(&mut app, &ctx, start, start - vec2(0.0, 24.0));
        assert!(app.draft.parameters[0][1] > 50);
        click(&mut app, &ctx, "WAH footswitch");
        click(&mut app, &ctx, "Save");
        app.load_offline(REFERENCE_SLOT);
        assert!(app.draft.enabled[0]);
        assert!(app.draft.parameters[0][1] > 50);
    }

    #[test]
    fn chain_is_one_row_and_treadle_controls_the_wah() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;
        let first = control_center(&mut app, &ctx, "Wah block");
        let last = control_center(&mut app, &ctx, "Reverb block");
        assert_eq!(first.y, last.y);
        assert!(first.x < last.x);
        let treadle = control_center(&mut app, &ctx, "Wah treadle Value");
        assert!(treadle.y > first.y);
        drag(&mut app, &ctx, treadle, treadle - vec2(0.,35.));
        assert!(app.draft.parameters[0][0] > 50);
        assert_eq!(app.patch()["knobs"]["0"][1],app.draft.parameters[0][0]);
    }

    #[test]
    fn drags_blocks_along_chain_and_saves_the_result() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;
        let from = control_center(&mut app, &ctx, "Wah block");
        let to = control_center(&mut app, &ctx, "Amp model block") + vec2(12.0, 0.0);
        drag(&mut app, &ctx, from, to);

        assert_eq!(app.draft.order, [1, 6, 2, 3, 4, 0, 5, 7, 8, 9]);
        assert!(app.order_changed && app.dirty);
        click(&mut app, &ctx, "Save");
        assert!(!app.dirty);
        app.load_offline(REFERENCE_SLOT);
        assert_eq!(app.draft.order, [1, 6, 2, 3, 4, 0, 5, 7, 8, 9]);

        let from = control_center(&mut app, &ctx, "Wah block");
        drag(&mut app, &ctx, from, pos2(20.0, 20.0));
        assert!(!app.dirty);
        let to = control_center(&mut app, &ctx, "Effect 1 block") - vec2(12.0, 0.0);
        drag(&mut app, &ctx, from, to);
        assert_eq!(app.draft.order, DEMO_ORDER);
    }

    #[test]
    fn graphic_eq_faders_update_the_selected_band() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;
        click(&mut app, &ctx, "Equalizer block");
        let center = control_center(&mut app, &ctx, "EQ 400Hz");
        drag(&mut app, &ctx, center, center - vec2(0.,24.));
        assert!(app.draft.parameters[6][2] > 0);
        assert_eq!(app.patch()["knobs"]["74"][1],app.draft.parameters[6][2]);
    }

    #[test]
    fn switches_blocks_from_the_board() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;

        click(&mut app, &ctx, "Wah enabled");
        assert!(app.draft.enabled[0]);
        assert!(app.dirty);
        click(&mut app, &ctx, "Equalizer block");
        assert_eq!(app.active_effect, 6);
        click(&mut app, &ctx, "Equalizer enabled");
        assert!(!app.draft.enabled[6]);
    }

    #[test]
    fn chooses_a_stored_model_in_the_offline_hardware_panel() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        app.pending = false;
        app.active_effect = 4;
        app.draft_raw = Some(Vec::new());

        click(&mut app, &ctx, "Model slot 1");
        click(&mut app, &ctx, "Model slot 2");
        assert_eq!(app.draft.models[4], 1);
        assert!(app.dirty);
        assert!(!app.live_requested);
    }
}
