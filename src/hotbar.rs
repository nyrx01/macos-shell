//! A passive top layer. The compositor stretches one immutable pixel to the
//! configured logical width, so even fractional scaling needs no render loop.
use crate::config::Config;
use rustix::fs::{MemfdFlags, memfd_create};
use smithay_client_toolkit::delegate_layer;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use std::{fs::File, io::Write, os::fd::AsFd};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1 as bg, ext_background_effect_surface_v1 as bg_surface,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};

const HEIGHT: i32 = 30;

#[derive(Default)]
struct Hotbar {
    width: i32,
    blur: bool,
    closed: bool,
}

fn pixel(mut config: Config) -> u32 {
    // The launcher has its own opacity slider, separate from system glass.
    config.glass.launcher_opacity = None;
    let glass = config.glass_params();
    let alpha = glass.base_alpha * 255.0;
    let [r, g, b] = glass.tint_rgb.map(|v| (v * alpha).round() as u8);
    u32::from_be_bytes([alpha.round() as u8, r, g, b])
}

pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Hotbar>(&conn)?;
    let qh = &queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(qh, 1..=6, ())?;
    let shell = LayerShell::bind(&globals, qh)?;
    let viewporter: wp_viewporter::WpViewporter = globals.bind(qh, 1..=1, ())?;
    let shm: wl_shm::WlShm = globals.bind(qh, 1..=1, ())?;
    let surface = compositor.create_surface(qh, ());
    let viewport = viewporter.get_viewport(&surface, qh, ());
    let layer = shell.create_layer_surface(
        qh,
        surface.clone(),
        Layer::Top,
        Some("hks-shell-hotbar"),
        None,
    );
    layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
    layer.set_size(0, HEIGHT as u32);
    layer.set_exclusive_zone(HEIGHT);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    let empty = compositor.create_region(qh, ());
    surface.set_input_region(Some(&empty));
    empty.destroy();

    let config = Config::load();
    let effect = if config.glass.reduce_transparency {
        None
    } else {
        globals
            .bind::<bg::ExtBackgroundEffectManagerV1, _, _>(qh, 1..=1, ())
            .ok()
            .map(|manager| manager.get_background_effect(&surface, qh, ()))
    };
    let mut file = File::from(memfd_create("hks-shell-hotbar", MemfdFlags::CLOEXEC)?);
    file.write_all(&pixel(config).to_ne_bytes())?;
    let pool = shm.create_pool(file.as_fd(), 4, qh, ());
    let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, qh, ());
    pool.destroy();
    drop(file);

    // Layer shell requires an empty commit before the first configure.
    layer.commit();
    let mut state = Hotbar::default();
    let mut applied = None;
    loop {
        queue.blocking_dispatch(&mut state)?;
        if state.closed {
            return Ok(());
        }
        let size_and_blur = (state.width, state.blur);
        if state.width == 0 || applied == Some(size_and_blur) {
            continue;
        }
        viewport.set_destination(state.width, HEIGHT);
        if let Some(effect) = &effect {
            if state.blur {
                let region = compositor.create_region(qh, ());
                region.add(0, 0, state.width, HEIGHT);
                effect.set_blur_region(Some(&region));
                region.destroy();
            } else {
                effect.set_blur_region(None);
            }
        }
        if applied.is_none() {
            surface.attach(Some(&buffer), 0, 0);
        }
        surface.damage(0, 0, state.width, HEIGHT);
        layer.commit();
        applied = Some(size_and_blur);
    }
}

delegate_layer!(Hotbar);
impl LayerShellHandler for Hotbar {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Ok(width @ 1..) = i32::try_from(configure.new_size.0) {
            self.width = width;
        }
    }
}

impl Dispatch<bg::ExtBackgroundEffectManagerV1, ()> for Hotbar {
    fn event(
        state: &mut Self,
        _: &bg::ExtBackgroundEffectManagerV1,
        event: bg::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let bg::Event::Capabilities { flags } = event {
            state.blur = matches!(flags, WEnum::Value(v) if v.contains(bg::Capability::Blur));
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Hotbar {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Hotbar: ignore wl_compositor::WlCompositor);
delegate_noop!(Hotbar: ignore wl_region::WlRegion);
delegate_noop!(Hotbar: ignore wl_shm::WlShm);
delegate_noop!(Hotbar: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Hotbar: ignore wl_buffer::WlBuffer);
delegate_noop!(Hotbar: ignore wl_surface::WlSurface);
delegate_noop!(Hotbar: ignore wp_viewporter::WpViewporter);
delegate_noop!(Hotbar: ignore wp_viewport::WpViewport);
delegate_noop!(Hotbar: ignore bg_surface::ExtBackgroundEffectSurfaceV1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::theme::Theme;

    #[test]
    fn uses_premultiplied_theme_color_and_system_transparency() {
        let mut config = Config::default();
        config.glass.launcher_opacity = Some(100);
        let [a, r, g, b] = pixel(config).to_be_bytes();
        assert_eq!([a, r, g, b], [209, 194, 194, 196]);

        let mut dark = Config {
            theme: Theme::Dark,
            ..Config::default()
        };
        dark.glass.reduce_transparency = true;
        assert_eq!(pixel(dark).to_be_bytes(), [255, 22, 22, 27]);
    }
}
