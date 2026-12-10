use std::time::{Duration, Instant};
use std::{cell::Cell, rc::Rc, sync::OnceLock};

use gtk::prelude::*;
use gtk::{DrawingArea, Window, cairo, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use lan_mouse_ipc::Position;

const DURATION: Duration = Duration::from_millis(210);
static LAYER_SHELL_SUPPORTED: OnceLock<bool> = OnceLock::new();

thread_local! {
    static OVERLAY_STYLE_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

pub fn flash(position: Position, fraction: Option<u16>, entering: bool) -> bool {
    if !*LAYER_SHELL_SUPPORTED.get_or_init(gtk4_layer_shell::is_supported) {
        return false;
    }

    let overlay = Window::new();
    overlay.add_css_class("hopscot-crossing-overlay");
    overlay.set_decorated(false);
    overlay.set_resizable(false);
    overlay.set_focusable(false);
    overlay.set_title(Some("Hopscot crossing feedback"));
    overlay.init_layer_shell();
    overlay.set_namespace(Some("hopscot-crossing"));
    overlay.set_layer(Layer::Overlay);
    overlay.set_exclusive_zone(0);
    overlay.set_keyboard_mode(KeyboardMode::None);

    match position {
        Position::Left => {
            overlay.set_default_size(8, 1);
            overlay.set_anchor(Edge::Left, true);
            overlay.set_anchor(Edge::Top, true);
            overlay.set_anchor(Edge::Bottom, true);
        }
        Position::Right => {
            overlay.set_default_size(8, 1);
            overlay.set_anchor(Edge::Right, true);
            overlay.set_anchor(Edge::Top, true);
            overlay.set_anchor(Edge::Bottom, true);
        }
        Position::Top => {
            overlay.set_default_size(1, 8);
            overlay.set_anchor(Edge::Top, true);
            overlay.set_anchor(Edge::Left, true);
            overlay.set_anchor(Edge::Right, true);
        }
        Position::Bottom => {
            overlay.set_default_size(1, 8);
            overlay.set_anchor(Edge::Bottom, true);
            overlay.set_anchor(Edge::Left, true);
            overlay.set_anchor(Edge::Right, true);
        }
    }

    let area = DrawingArea::new();
    area.set_can_target(false);
    area.set_focusable(false);
    area.set_hexpand(true);
    area.set_vexpand(true);
    overlay.set_child(Some(&area));

    let fraction = fraction.map_or(0.5, |value| f64::from(value) / f64::from(u16::MAX));
    let progress = Rc::new(Cell::new(0.0_f64));
    let draw_progress = progress.clone();
    area.set_draw_func(move |_, context, width, height| {
        draw_flash(
            context,
            width as f64,
            height as f64,
            draw_progress.get(),
            position,
            fraction,
            entering,
        );
    });

    overlay.connect_realize(|window| {
        if let Some(surface) = window.surface() {
            let empty_input_region = cairo::Region::create();
            surface.set_input_region(&empty_input_region);
        }
    });

    install_transparent_style(&overlay);
    let started = Instant::now();
    let timer_progress = progress;
    overlay.present();
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let elapsed = started.elapsed();
        if elapsed >= DURATION {
            overlay.close();
            return glib::ControlFlow::Break;
        }
        timer_progress.set(elapsed.as_secs_f64() / DURATION.as_secs_f64());
        area.queue_draw();
        glib::ControlFlow::Continue
    });
    true
}

fn install_transparent_style(window: &Window) {
    OVERLAY_STYLE_INSTALLED.with(|installed| {
        if installed.replace(true) {
            return;
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_data(
            ".hopscot-crossing-overlay { background-color: transparent; box-shadow: none; }",
        );
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    window.set_opacity(1.0);
}

fn draw_flash(
    context: &cairo::Context,
    width: f64,
    height: f64,
    progress: f64,
    position: Position,
    fraction: f64,
    entering: bool,
) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let eased = 1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3);
    let alpha = (1.0 - eased).powi(2) * 0.78;
    let (red, green, blue) = if entering {
        (0.20, 0.58, 0.90)
    } else {
        (0.94, 0.68, 0.30)
    };
    let gradient = match position {
        Position::Left | Position::Right => {
            let length = (100.0 + 100.0 * eased).min(height);
            let middle = height * fraction;
            cairo::LinearGradient::new(0.0, middle - length / 2.0, 0.0, middle + length / 2.0)
        }
        Position::Top | Position::Bottom => {
            let length = (100.0 + 100.0 * eased).min(width);
            let middle = width * fraction;
            cairo::LinearGradient::new(middle - length / 2.0, 0.0, middle + length / 2.0, 0.0)
        }
    };
    gradient.add_color_stop_rgba(0.0, red, green, blue, 0.0);
    gradient.add_color_stop_rgba(0.20, red, green, blue, alpha);
    gradient.add_color_stop_rgba(0.80, red, green, blue, alpha);
    gradient.add_color_stop_rgba(1.0, red, green, blue, 0.0);
    let _ = context.set_source(&gradient);
    context.rectangle(0.0, 0.0, width, height);
    let _ = context.fill();
}
