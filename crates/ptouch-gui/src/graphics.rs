// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Native renderer setup, without an external Windows OpenGL driver.

pub fn native_options(viewport: egui::ViewportBuilder, software: bool) -> eframe::NativeOptions {
    #[cfg(windows)]
    {
        use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetupCreateNew};

        let mut setup = WgpuSetupCreateNew::without_display_handle();
        setup.instance_descriptor.backends =
            wgpu::Backends::from_env().unwrap_or(wgpu::Backends::DX12);
        // FXC is supplied by Windows. DXC would require another shipped DLL.
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
        if software {
            setup.instance_descriptor.backends = wgpu::Backends::DX12;
            setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, surface| {
                adapters
                    .iter()
                    .find(|adapter| {
                        adapter.get_info().device_type == wgpu::DeviceType::Cpu
                            && surface.is_none_or(|surface| adapter.is_surface_supported(surface))
                    })
                    .cloned()
                    .ok_or_else(|| "The Windows software renderer is not available.".into())
            }));
        }
        eframe::NativeOptions {
            viewport,
            renderer: eframe::Renderer::Wgpu,
            wgpu_options: WgpuConfiguration {
                wgpu_setup: setup.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
    #[cfg(not(windows))]
    {
        let _ = software;
        eframe::NativeOptions {
            viewport,
            renderer: eframe::Renderer::Glow,
            ..Default::default()
        }
    }
}

/// Complete Wayland startup notification when launched from a desktop menu.
///
/// GNOME Shell / Mutter sets `XDG_ACTIVATION_TOKEN` and displays a spinning
/// busy cursor (and holds the window out of the dock) until the app invokes
/// `xdg_activation_v1.activate(token, surface)` or the ~15 s startup timeout
/// expires. `egui-winit` 0.36 does not forward `XDG_ACTIVATION_TOKEN` to
/// `winit`, so we send the activation directly over the existing Wayland
/// display handle once the window surface exists.
#[cfg(target_os = "linux")]
pub fn notify_wayland_startup(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{
        HasDisplayHandle as _, HasWindowHandle as _, RawDisplayHandle, RawWindowHandle,
    };
    use wayland_backend::sys::client::{Backend, ObjectId};
    use wayland_client::protocol::{wl_registry, wl_surface};
    use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    let Ok(token) = std::env::var("XDG_ACTIVATION_TOKEN") else {
        return;
    };
    if token.is_empty() {
        return;
    }
    let Ok(display_handle) = cc.display_handle() else {
        return;
    };
    let Ok(window_handle) = cc.window_handle() else {
        return;
    };
    let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) =
        (display_handle.as_raw(), window_handle.as_raw())
    else {
        return;
    };

    struct ActivationState {
        activation: Option<XdgActivationV1>,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for ActivationState {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _data: &(),
            _conn: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
                && interface == XdgActivationV1::interface().name
                && state.activation.is_none()
            {
                state.activation = Some(registry.bind::<XdgActivationV1, _, _>(
                    name,
                    version.min(1),
                    qh,
                    (),
                ));
            }
        }
    }

    impl Dispatch<XdgActivationV1, ()> for ActivationState {
        fn event(
            _state: &mut Self,
            _proxy: &XdgActivationV1,
            _event: <XdgActivationV1 as wayland_client::Proxy>::Event,
            _data: &(),
            _conn: &Connection,
            _qh: &QueueHandle<Self>,
        ) {
        }
    }

    // SAFETY: `display` and `window.surface` are live libwayland-client
    // pointers owned by winit for the lifetime of `CreationContext`.
    // `Backend::from_foreign_display` does not disconnect the foreign display
    // on drop, and `ObjectId::from_ptr` borrows the surface proxy without
    // taking ownership.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let mut queue = conn.new_event_queue::<ActivationState>();
    let qh = queue.handle();
    let mut state = ActivationState { activation: None };
    let _registry = conn.display().get_registry(&qh, ());
    if queue.roundtrip(&mut state).is_err() {
        return;
    }
    let Some(activation) = state.activation else {
        return;
    };
    let Ok(surface_id) =
        (unsafe { ObjectId::from_ptr(wl_surface::WlSurface::interface(), window.surface.as_ptr().cast()) })
    else {
        return;
    };
    let Ok(surface) = wl_surface::WlSurface::from_id(&conn, surface_id) else {
        return;
    };
    activation.activate(token, &surface);
    let _ = conn.flush();
}

#[cfg(not(target_os = "linux"))]
pub fn notify_wayland_startup(_cc: &eframe::CreationContext<'_>) {}
