//! Wayland: wlr-layer-shell の面として画面の下に出す (KDE Plasma / Sway / Hyprland など)。
//! キーボードのフォーカスは取らない (KeyboardInteractivity::None) ので、押しても入力欄からフォーカスが外れない

use std::time::Instant;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm, delegate_touch,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
        touch::TouchHandler,
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use tiny_skia::Pixmap;
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface, wl_touch},
    Connection, QueueHandle,
};

use crate::server::Server;
use crate::text::Text;
use crate::ui::{Action, Ui};
use crate::Options;

const BTN_LEFT: u32 = 0x110;

struct App {
    registry: RegistryState,
    seat: SeatState,
    output: OutputState,
    compositor: CompositorState,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    pointer: Option<ThemedPointer>,
    touch: Option<wl_touch::WlTouch>,
    ui: Ui,
    text: Text,
    server: Server,
    opts: Options,
    buffer_scale: i32,
    configured: bool,
    exit: bool,
    pressed: bool,
    pointer_pos: (f32, f32),
}

pub fn run(opts: Options, server: Server, ui: Ui) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("Wayland に接続できません: {e}"))?;
    let (globals, mut queue) = registry_queue_init(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|_| "wl_compositor がありません")?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|_| "このデスクトップは wlr-layer-shell に対応していません (GNOME は非対応。KDE Plasma / Sway / Hyprland などで使えます)")?;
    let shm = Shm::bind(&globals, &qh).map_err(|_| "wl_shm がありません")?;

    let surface = compositor.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("hajiku-osk"), None);
    layer.set_anchor(Anchor::BOTTOM);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_margin(0, 0, opts.margin_bottom, 0);
    let pool = SlotPool::new(1 << 20, &shm).map_err(|e| e.to_string())?;

    let mut app = App {
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        output: OutputState::new(&globals, &qh),
        compositor,
        shm,
        pool,
        layer,
        pointer: None,
        touch: None,
        ui,
        text: Text::new(),
        server,
        opts,
        buffer_scale: 1,
        configured: false,
        exit: false,
        pressed: false,
        pointer_pos: (0.0, 0.0),
    };
    app.apply_size();

    loop {
        queue.dispatch_pending(&mut app).map_err(|e| e.to_string())?;
        app.process_actions();
        if app.exit || app.server.quit {
            return Ok(());
        }
        if app.ui.dirty && app.configured {
            app.draw();
        }
        queue.flush().map_err(|e| e.to_string())?;
        let Some(guard) = queue.prepare_read() else { continue };

        // Wayland・IME からの受信・タイマーを待つ
        let mut fds: Vec<libc::pollfd> = vec![libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 }];
        for fd in app.server.fds() {
            fds.push(libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        }
        let timeout = match app.ui.next_deadline() {
            Some(t) => t.saturating_duration_since(Instant::now()).as_millis().min(60_000) as i32,
            None => -1,
        };
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if n > 0 && fds[0].revents != 0 {
            let _ = guard.read();
        } else {
            drop(guard);
        }
        if n > 0 && fds[1..].iter().any(|f| f.revents != 0) && app.server.poll() {
            let connected = app.server.is_connected();
            app.ui.set_connected(connected);
            let snap = app.server.snapshot();
            app.ui.set_snapshot(snap);
        }
        app.ui.on_timer(Instant::now());
    }
}

use std::os::fd::AsRawFd;

impl App {
    fn zoom(&self) -> f32 {
        self.opts.zoom
    }

    /// 論理サイズ (コンポジタの座標)
    fn logical_size(&self) -> (u32, u32) {
        let (w, h) = self.ui.size();
        ((w * self.zoom()).round() as u32, (h * self.zoom()).round() as u32)
    }

    fn apply_size(&mut self) {
        let (w, h) = self.logical_size();
        self.layer.set_size(w, h);
        // 画面の下に場所を取る (ほかの窓が重ならない)。吹き出し用の上の余白は含めない
        let (_, iy, _, ih) = self.ui.input_rect();
        if self.opts.overlay {
            self.layer.set_exclusive_zone(0);
        } else {
            self.layer.set_exclusive_zone((ih * self.zoom()).round() as i32);
        }
        // 入力は パネルの部分だけ (上の透明な余白はクリックを下の窓へ通す)
        if let Ok(region) = Region::new(&self.compositor) {
            region.add(0, (iy * self.zoom()).round() as i32, w as i32, (ih * self.zoom()).round() as i32);
            self.layer.wl_surface().set_input_region(Some(region.wl_region()));
        }
        self.layer.commit();
    }

    fn process_actions(&mut self) {
        for a in self.ui.take_actions() {
            match a {
                Action::Send(m) => self.server.send(&m),
                Action::Resize => {
                    self.apply_size();
                    self.ui.dirty = true;
                }
                Action::Quit => self.exit = true,
            }
        }
    }

    fn draw(&mut self) {
        let (lw, lh) = self.logical_size();
        let bs = self.buffer_scale.max(1);
        let (w, h) = (lw as i32 * bs, lh as i32 * bs);
        let Some(mut pix) = Pixmap::new(w as u32, h as u32) else { return };
        let scale = self.zoom() * bs as f32;
        self.ui.render(&mut pix, &mut self.text, scale);
        let stride = w * 4;
        let Ok((buffer, canvas)) = self.pool.create_buffer(w, h, stride, wl_shm::Format::Argb8888) else { return };
        // tiny-skia: RGBA (乗算済み) → wl_shm ARGB8888 (リトルエンディアンで B,G,R,A)
        for (dst, src) in canvas.chunks_exact_mut(4).zip(pix.data().chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
        let surf = self.layer.wl_surface();
        surf.set_buffer_scale(bs);
        surf.damage_buffer(0, 0, w, h);
        let _ = buffer.attach_to(surf);
        self.layer.commit();
    }

    fn to_ui(&self, pos: (f64, f64)) -> (f32, f32) {
        (pos.0 as f32 / self.zoom(), pos.1 as f32 / self.zoom())
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, f: i32) {
        if f != self.buffer_scale {
            self.buffer_scale = f.max(1);
            self.ui.dirty = true;
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        self.configured = true;
        self.ui.dirty = true;
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            if let Ok(p) = self.seat.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), surface, ThemeSpec::default()) {
                self.pointer = Some(p);
            }
        }
        if cap == Capability::Touch && self.touch.is_none() {
            self.touch = self.seat.get_touch(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer {
            self.pointer = None;
        }
        if cap == Capability::Touch {
            if let Some(t) = self.touch.take() {
                t.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, conn: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            if &e.surface != self.layer.wl_surface() {
                continue;
            }
            let (x, y) = self.to_ui(e.position);
            self.pointer_pos = (x, y);
            match &e.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(p) = &self.pointer {
                        let _ = p.set_cursor(conn, CursorIcon::Default);
                    }
                }
                PointerEventKind::Leave { .. } => {
                    if self.pressed {
                        self.pressed = false;
                        self.ui.pointer_up(-1);
                    }
                }
                PointerEventKind::Motion { .. } => {
                    if self.pressed {
                        self.ui.pointer_move(-1, x, y);
                    }
                }
                PointerEventKind::Press { button, .. } if *button == BTN_LEFT => {
                    self.pressed = true;
                    self.ui.pointer_down(-1, x, y);
                }
                PointerEventKind::Release { button, .. } if *button == BTN_LEFT => {
                    self.pressed = false;
                    self.ui.pointer_up(-1);
                }
                PointerEventKind::Axis { horizontal, vertical, .. } => {
                    let dx = horizontal.absolute as f32 / self.zoom();
                    let dy = vertical.absolute as f32 / self.zoom();
                    self.ui.scroll(x, y, dx, dy);
                }
                _ => {}
            }
        }
        self.process_actions();
    }
}

impl TouchHandler for App {
    #[allow(clippy::too_many_arguments)]
    fn down(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch, _: u32, _: u32, surface: wl_surface::WlSurface, id: i32, pos: (f64, f64)) {
        if &surface != self.layer.wl_surface() {
            return;
        }
        let (x, y) = self.to_ui(pos);
        self.ui.pointer_down(id as i64, x, y);
        self.process_actions();
    }
    fn up(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch, _: u32, _: u32, id: i32) {
        self.ui.pointer_up(id as i64);
        self.process_actions();
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch, _: u32, id: i32, pos: (f64, f64)) {
        let (x, y) = self.to_ui(pos);
        self.ui.pointer_move(id as i64, x, y);
        self.process_actions();
    }
    fn shape(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch, _: i32, _: f64, _: f64) {}
    fn orientation(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch, _: i32, _: f64) {}
    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch) {
        self.ui.pointer_cancel();
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_touch!(App);
delegate_layer!(App);
delegate_registry!(App);
