//! Soft (neomorphic) surfaces and controls. egui has no inner shadows, so each
//! surface is computed once as a small picture and stretched between corners.

use crate::{icons, theme::*};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Mesh, Painter, Pos2, Rect, Response, Rounding, Sense, Shape, Stroke, TextureHandle, Ui, Vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Raised,
    Well,
}

type Key = (Kind, u32, Color32, bool, u32, usize, usize);
type Cache = Arc<Mutex<HashMap<Key, TextureHandle>>>;

fn smooth(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(under: [f32; 4], c: Color32, a: f32) -> [f32; 4] {
    let s = [c.r() as f32, c.g() as f32, c.b() as f32];
    [s[0] * a + under[0] * (1.0 - a), s[1] * a + under[1] * (1.0 - a), s[2] * a + under[2] * (1.0 - a), a + under[3] * (1.0 - a)]
}

/// Room for the outer shadow around a raised surface, in points.
const MARGIN: f32 = 16.0;

fn render(kind: Kind, w: usize, h: usize, r: f32, ppp: f32, fill: Color32, p: &Pal) -> egui::ColorImage {
    let m = if kind == Kind::Raised { MARGIN } else { 0.0 };
    let half = vec2(w as f32 / ppp / 2.0 - m, h as f32 / ppp / 2.0 - m);
    let r = r.min(half.x).min(half.y);
    // Distance to the rounded rectangle, negative inside.
    let d = |x: f32, y: f32| {
        let (qx, qy) = (x.abs() - half.x + r, y.abs() - half.y + r);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    };
    let mut px = Vec::with_capacity(w * h);
    for j in 0..h {
        for i in 0..w {
            let (x, y) = ((i as f32 + 0.5) / ppp - half.x - m, (j as f32 + 0.5) / ppp - half.y - m);
            let cover = (0.5 - d(x, y) * ppp).clamp(0.0, 1.0);
            let o = match kind {
                Kind::Raised => {
                    let (off, b) = (5.0, 10.0);
                    let o = mix([0.0; 4], p.hi, 1.0 - smooth((d(x + off, y + off) + b) / (2.0 * b)));
                    let o = mix(o, p.lo, 1.0 - smooth((d(x - off, y - off) + b) / (2.0 * b)));
                    mix(o, fill, cover)
                }
                Kind::Well => {
                    let (off, b) = (3.0, 6.5);
                    let f = [fill.r() as f32, fill.g() as f32, fill.b() as f32, 1.0];
                    let o = mix(f, p.well_hi, smooth((d(x + off, y + off) + b) / (2.0 * b)));
                    let o = mix(o, p.well_lo, smooth((d(x - off, y - off) + b) / (2.0 * b)));
                    o.map(|v| v * cover)
                }
            };
            px.push(Color32::from_rgba_premultiplied(o[0].round() as u8, o[1].round() as u8, o[2].round() as u8, (o[3] * 255.0).round() as u8));
        }
    }
    egui::ColorImage { size: [w, h], pixels: px }
}

pub fn surface(painter: &Painter, rect: Rect, r: f32, kind: Kind, fill: Color32) {
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return;
    }
    let ctx = painter.ctx();
    let p = pal(ctx);
    let ppp = ctx.pixels_per_point();
    let m = if kind == Kind::Raised { MARGIN } else { 0.0 };
    let outer = rect.expand(m);
    let (x0, y0) = ((outer.left() * ppp).round(), (outer.top() * ppp).round());
    let (w, h) = (((outer.right() * ppp).round() - x0) as usize, ((outer.bottom() * ppp).round() - y0) as usize);
    // Past this distance from a corner the edges look the same all along.
    let cap = ((m + r + 18.0) * ppp).ceil() as usize;
    let fit = |n: usize| if n > 2 * cap + 3 { 2 * cap + 3 } else { n };
    let (tw, th) = (fit(w), fit(h));
    let key = (kind, (r * 8.0) as u32, fill, p.dark, ppp.to_bits(), tw, th);
    let cache: Cache = ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(Id::NULL).clone());
    let mut cache = cache.lock().unwrap();
    if cache.len() > 400 {
        cache.clear(); // window resized or zoomed a lot
    }
    let tex = cache.entry(key).or_insert_with(|| ctx.load_texture("soft", render(kind, tw, th, r, ppp, fill, &p), egui::TextureOptions::LINEAR)).id();
    let cuts = |n: usize, t: usize| -> Vec<(f32, f32)> {
        if n == t {
            return vec![(0.0, 0.0), (n as f32, 1.0)];
        }
        let (c, mid) = (cap as f32, (cap as f32 + 1.5) / t as f32);
        vec![(0.0, 0.0), (c, cap as f32 / t as f32), (c, mid), (n as f32 - c, mid), (n as f32 - c, 1.0 - cap as f32 / t as f32), (n as f32, 1.0)]
    };
    let (xs, ys) = (cuts(w, tw), cuts(h, th));
    let mut mesh = Mesh::with_texture(tex);
    for (y, v) in &ys {
        for (x, u) in &xs {
            mesh.vertices.push(egui::epaint::Vertex { pos: pos2((x0 + x) / ppp, (y0 + y) / ppp), uv: pos2(*u, *v), color: Color32::WHITE });
        }
    }
    let nx = xs.len() as u32;
    for j in 0..ys.len() as u32 - 1 {
        for i in 0..nx - 1 {
            let a = j * nx + i;
            mesh.add_triangle(a, a + 1, a + nx);
            mesh.add_triangle(a + 1, a + nx + 1, a + nx);
        }
    }
    painter.add(Shape::mesh(mesh));
}

pub fn icon(ui: &Ui, center: Pos2, size: f32, name: &'static str, color: Color32) {
    egui::Image::from_bytes(format!("bytes://{name}.svg"), icons::svg(name))
        .tint(color)
        .paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
}

/// The app's logo, in its own colours.
pub fn logo(ui: &Ui, center: Pos2, size: f32) {
    egui::Image::from_bytes("bytes://logo.svg", include_bytes!("../../../assets/sonem-small.svg"))
        .paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
}

pub fn text(p: &Painter, pos: Pos2, align: Align2, s: impl ToString, font: FontId, color: Color32) -> Rect {
    p.text(pos, align, s, font, color)
}

/// One line starting at `pos` (left, vertically centred), cut with … at `width`.
pub fn line(p: &Painter, pos: Pos2, width: f32, s: &str, font: FontId, color: Color32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(8.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let g = p.layout_job(job);
    let at = pos2(pos.x, pos.y - g.size().y / 2.0);
    let r = Rect::from_min_size(at, g.size());
    p.galley(at, g, color);
    r
}

/// A clickable soft surface: raised, or pressed in while held or switched on.
pub fn button(ui: &Ui, id: impl std::hash::Hash, rect: Rect, r: f32, on: bool) -> Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = pal(ui.ctx());
    if on || resp.is_pointer_button_down_on() {
        surface(ui.painter(), rect, r, Kind::Well, p.well);
    } else {
        surface(ui.painter(), rect, r, Kind::Raised, p.bg);
    }
    resp
}

/// Colour of a button's icon or label for its state.
pub fn ink(p: &Pal, resp: &Response, on: bool) -> Color32 {
    if on || resp.hovered() { p.blue } else { p.icon }
}

pub fn icon_button(ui: &Ui, name: &'static str, center: Pos2, d: f32, on: bool, tip: &str) -> Response {
    let rect = Rect::from_center_size(center, Vec2::splat(d));
    let resp = button(ui, (name, tip), rect, d / 2.0, on);
    icon(ui, center, d * 0.5, name, ink(&pal(ui.ctx()), &resp, on));
    resp.on_hover_text(tip)
}

/// Filled blue pill with an icon and a label.
pub fn pill(ui: &Ui, id: impl std::hash::Hash, rect: Rect, name: &'static str, label: &str, size: f32) -> Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = pal(ui.ctx());
    let fill = if resp.is_pointer_button_down_on() { p.blue.gamma_multiply(0.8) } else if resp.hovered() { p.blue.lerp_to_gamma(Color32::WHITE, 0.12) } else { p.blue };
    let round = Rounding::same(rect.height() / 2.0);
    let glow = egui::epaint::Shadow { offset: vec2(1.0, 4.0), blur: 10.0, spread: 0.0, color: p.blue.gamma_multiply(0.35) };
    ui.painter().add(glow.as_shape(rect, round));
    ui.painter().rect_filled(rect, round, fill);
    let g = ui.painter().layout_no_wrap(label.to_string(), bold(size), Color32::WHITE);
    let i = size * 1.4;
    let x = rect.center().x - (i + 7.0 + g.size().x) / 2.0;
    icon(ui, pos2(x + i / 2.0, rect.center().y), i, name, Color32::WHITE);
    ui.painter().galley(pos2(x + i + 7.0, rect.center().y - g.size().y / 2.0), g, Color32::WHITE);
    resp
}

/// The small "Similar" button on a clip.
#[derive(Clone, Copy, PartialEq)]
pub enum SimKind {
    /// Nothing is compared yet: a filled button.
    Offer,
    /// The clip everything is compared with: a switch that is on.
    Source,
    /// A result, with how alike it is (0..1): the circles overlap that much.
    Match(f32),
}

pub fn sim_button(ui: &Ui, id: impl std::hash::Hash, rect: Rect, kind: SimKind) -> Response {
    if kind == SimKind::Offer {
        return pill(ui, id, rect, "sim", "Similar", 13.0);
    }
    let resp = ui.interact(rect, ui.id().with(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = pal(ui.ctx());
    let round = Rounding::same(rect.height() / 2.0);
    let c = rect.center();
    if kind == SimKind::Source {
        // The dot slides from the left end, where the icon was, to the right.
        let t = ui.ctx().animate_bool_with_time_and_easing(resp.id.with("on"), true, 0.25, egui::emath::easing::cubic_out);
        ui.painter().rect(rect, round, p.blue.gamma_multiply(if resp.hovered() { 0.32 } else { 0.2 }), Stroke::new(1.5_f32, p.blue));
        let d = rect.height() / 2.0;
        let dot = pos2(rect.left() + d + (rect.width() - 2.0 * d) * t, c.y);
        ui.painter().circle_filled(dot, d - 4.5, p.blue);
        icon(ui, dot, d * 1.05, "sim", Color32::WHITE);
        text(ui.painter(), pos2(rect.left() + 12.0, c.y), Align2::LEFT_CENTER, "Source", bold(12.5), p.blue.gamma_multiply(t));
        return resp;
    }
    let SimKind::Match(l) = kind else { unreachable!() };
    surface(ui.painter(), rect, rect.height() / 2.0, if resp.is_pointer_button_down_on() { Kind::Well } else { Kind::Raised }, p.bg);
    let r = 5.0;
    let gap = (1.0 - l.clamp(0.0, 1.0)).sqrt() * r * 1.9;
    let x = rect.left() + 20.0;
    ui.painter().circle_filled(pos2(x - gap / 2.0, c.y), r, p.blue.gamma_multiply(0.55));
    ui.painter().circle_stroke(pos2(x + gap / 2.0, c.y), r, Stroke::new(1.8_f32, p.blue));
    text(ui.painter(), pos2(rect.left() + 34.0, c.y), Align2::LEFT_CENTER, "Similar", bold(12.5), if resp.hovered() { p.blue } else { p.text });
    resp
}

/// Values this close to a knob's rest position count as "Any".
pub const REST: f32 = 0.06;

/// Turn by dragging or scrolling; double-click returns to "Any" (0).
/// `from` is the lowest value: 0 rests at the left stop, -1 rests upright.
pub fn knob(ui: &Ui, name: &str, center: Pos2, v: &mut f32, from: f32, label: &str, color: Color32, about: &str) {
    const D: f32 = 58.0;
    let p = pal(ui.ctx());
    let rect = Rect::from_center_size(center, Vec2::splat(D));
    let resp = ui.interact(rect.expand(5.0), ui.id().with(name), Sense::click_and_drag());
    let mut n = *v;
    if resp.dragged() {
        let d = resp.drag_delta();
        n += (d.x - d.y) / 150.0;
    }
    if resp.hovered() {
        let s = ui.input(|i| i.raw_scroll_delta.y);
        if s != 0.0 {
            n += s.signum() * 0.05;
        }
    }
    if resp.double_clicked() || (resp.drag_stopped() && n.abs() < REST) {
        n = 0.0;
    }
    *v = (n.clamp(from, 1.0) * 200.0).round() / 200.0;
    let angle = |v: f32| (if from < 0.0 { v * 135.0 } else { v * 270.0 - 135.0 } - 90.0).to_radians();
    surface(ui.painter(), rect, D / 2.0, Kind::Raised, p.bg);
    let at = |a: f32, r: f32| center + Vec2::angled(a) * r;
    let on = v.abs() >= REST;
    if on {
        let (a, b) = (angle(0.0), angle(*v));
        let pts = (0..=32).map(|i| at(a + (b - a) * i as f32 / 32.0, D / 2.0 + 4.0)).collect();
        ui.painter().add(Shape::line(pts, Stroke::new(2.5_f32, color)));
    }
    let a = angle(*v);
    ui.painter().add(Shape::line(vec![at(a, D / 2.0 - 21.0), at(a, D / 2.0 - 8.0)], Stroke::new(4.0_f32, if on { color } else { color.gamma_multiply(0.75) })));
    text(ui.painter(), center + vec2(0.0, 44.0), Align2::CENTER_CENTER, label, bold(13.0), if on { p.text } else { p.muted });
    text(ui.painter(), center + vec2(0.0, 60.0), Align2::CENTER_CENTER, name, font(12.0), p.muted);
    resp.on_hover_text(format!("{about}\nDrag up or down, or scroll. Double-click for any.")).on_hover_cursor(egui::CursorIcon::ResizeVertical);
}

pub const PIANO_H: f32 = 92.0;

/// One octave as a multiple-choice filter. `w` is the width of a white key's step.
pub fn piano(ui: &Ui, min: Pos2, w: f32, counts: &[i64; 12], on: &mut std::collections::BTreeSet<usize>) {
    let p = pal(ui.ctx());
    let shadow = egui::epaint::Shadow { offset: vec2(2.0, 4.0), blur: 7.0, spread: 0.0, color: p.lo };
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let white = [0usize, 2, 4, 5, 7, 9, 11];
    let black = [(1usize, 1.0f32), (3, 2.0), (6, 4.0), (8, 5.0), (10, 6.0)];
    let mut click = |n: usize, r: Rect| {
        let resp = ui.interact(r, ui.id().with(("key", n)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() && !on.remove(&n) {
            on.insert(n);
        }
        let hover = resp.hovered();
        resp.on_hover_text(format!("Only sounds in {} ({} of them). Click more keys to add them.", NAMES[n], counts[n]));
        (on.contains(&n), hover)
    };
    for (i, n) in white.into_iter().enumerate() {
        let r = Rect::from_min_size(min + vec2(i as f32 * w, 0.0), vec2(w - 4.0, PIANO_H));
        let (sel, hover) = click(n, r);
        let round = Rounding { nw: 6.0, ne: 6.0, sw: 12.0, se: 12.0 };
        let fill = if sel { p.blue } else if hover { p.white_key.lerp_to_gamma(p.blue, 0.12) } else { p.white_key };
        if !sel {
            ui.painter().add(shadow.as_shape(r, round));
        }
        ui.painter().rect_filled(r, round, fill);
        let ink = if sel { Color32::WHITE } else { Color32::from_rgb(39, 54, 79) };
        text(ui.painter(), pos2(r.center().x, r.bottom() - 29.0), Align2::CENTER_CENTER, NAMES[n], bold(14.0), ink);
        if w > 36.0 {
            text(ui.painter(), pos2(r.center().x, r.bottom() - 13.0), Align2::CENTER_CENTER, counts[n], font(11.5), if sel { Color32::WHITE } else { Color32::from_rgb(95, 110, 136) });
        }
    }
    let bw = w * 0.59;
    for (n, i) in black {
        let r = Rect::from_min_size(min + vec2(i * w - 2.0 - bw / 2.0, 0.0), vec2(bw, 54.0));
        let (sel, hover) = click(n, r);
        let round = Rounding { nw: 4.0, ne: 4.0, sw: 9.0, se: 9.0 };
        ui.painter().add(shadow.as_shape(r, round));
        ui.painter().rect_filled(r, round, if sel { p.blue } else if hover { p.black_key.lerp_to_gamma(p.blue, 0.35) } else { p.black_key });
        text(ui.painter(), pos2(r.center().x, r.bottom() - 12.0), Align2::CENTER_CENTER, NAMES[n], bold(if w > 40.0 { 11.5 } else { 9.5 }), Color32::WHITE);
    }
}

/// Rounded bars. `played` (0..1) splits the colours.
pub fn wave(p: &Painter, r: Rect, peaks: &[u8], played: Option<f32>, rest: Color32, done: Color32, step: f32) {
    if peaks.is_empty() || r.width() < step {
        return;
    }
    let n = (r.width() / step) as usize;
    let max = peaks.iter().copied().max().unwrap_or(0).max(24) as f32;
    for k in 0..n {
        let a = k * peaks.len() / n;
        let b = ((k + 1) * peaks.len() / n).clamp(a + 1, peaks.len().max(a + 1)).min(peaks.len());
        let v = peaks[a.min(peaks.len() - 1)..b].iter().copied().max().unwrap_or(0) as f32 / max;
        let h = (v * r.height()).max(2.5);
        let x = r.left() + k as f32 * step;
        let c = if played.is_some_and(|t| (k as f32 + 0.5) / n as f32 <= t) { done } else { rest };
        p.rect_filled(Rect::from_center_size(pos2(x + step * 0.31, r.center().y), vec2(step * 0.62, h)), Rounding::same(step * 0.31), c);
    }
}

pub fn bar_ink(p: &Pal, hover: bool) -> Color32 {
    if hover { p.blue } else { p.icon }
}
