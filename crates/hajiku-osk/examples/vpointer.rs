//! テスト用: wlr-virtual-pointer で押す・動かす・離すを送る (ヘッドレスの Sway で OSK を操作する)。
//! 標準入力から 1 行ずつ: `move X Y` (画面の絶対座標) / `down` / `up` / `sleep MS`
use std::io::BufRead;
use wayland_client::{globals::registry_queue_init, protocol::wl_pointer, Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

struct S;
impl Dispatch<wayland_client::protocol::wl_registry::WlRegistry, wayland_client::globals::GlobalListContents> for S {
    fn event(_: &mut Self, _: &wayland_client::protocol::wl_registry::WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &wayland_client::globals::GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for S {
    fn event(_: &mut Self, _: &ZwlrVirtualPointerManagerV1, _: <ZwlrVirtualPointerManagerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<ZwlrVirtualPointerV1, ()> for S {
    fn event(_: &mut Self, _: &ZwlrVirtualPointerV1, _: <ZwlrVirtualPointerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

fn main() {
    let conn = Connection::connect_to_env().unwrap();
    let (globals, mut q) = registry_queue_init::<S>(&conn).unwrap();
    let qh = q.handle();
    let mgr: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ()).unwrap();
    let p = mgr.create_virtual_pointer(None, &qh, ());
    let (w, h) = (1280u32, 800u32);
    let mut t = 0u32;
    q.roundtrip(&mut S).unwrap();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let v: Vec<&str> = line.split_whitespace().collect();
        t += 10;
        match v.as_slice() {
            ["move", x, y] => {
                p.motion_absolute(t, x.parse().unwrap(), y.parse().unwrap(), w, h);
                p.frame();
            }
            ["down"] => {
                p.button(t, 0x110, wl_pointer::ButtonState::Pressed);
                p.frame();
            }
            ["up"] => {
                p.button(t, 0x110, wl_pointer::ButtonState::Released);
                p.frame();
            }
            ["sleep", ms] => std::thread::sleep(std::time::Duration::from_millis(ms.parse().unwrap())),
            _ => {}
        }
        conn.flush().unwrap();
        q.roundtrip(&mut S).unwrap();
    }
}
