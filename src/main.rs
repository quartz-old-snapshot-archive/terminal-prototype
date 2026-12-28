#![no_std]
#![no_main]
//! Terminal owns the console endpoint but cannot map the display device.
use quartz_facet as sys;
use quartz_lifecycle::{HEARTBEAT, READY};
use quartz_syscall::{TTY_DEVICE_BYTE, TTY_RECEIVE, WINDOW_FOCUS};
use quartz_terminal::{
    Terminal,
    surface::{Frame, Keys, pages},
};
sys::entry!(main);

fn main() {
    // The terminal grant maps the text page writable and the keys read-only.
    let (frame, keys) = unsafe { pages::<Frame, Keys>() };
    frame.attach(keys);
    for op in [quartz_syscall::SCANOUT_INFO, quartz_syscall::INPUT_POLL] {
        assert_eq!(sys::call(op, 0), Err(sys::Error::Denied));
    }
    let (cols, rows) = keys.dimensions();
    let mut term = Terminal::new(cols, rows);
    // One parser per output stream. Partial control sequences must never
    // leak into a different client's surface.
    static mut CLIENTS: core::mem::MaybeUninit<[Terminal; 4]> = core::mem::MaybeUninit::uninit();
    // The entry thread initializes each element before exposing the array.
    let clients = unsafe {
        let storage = (&raw mut CLIENTS).cast::<Terminal>();
        for i in 0..4 {
            storage.add(i).write(Terminal::new(cols, rows));
        }
        &mut *storage.cast::<[Terminal; 4]>()
    };
    let mut focus = 0;
    sys::send(READY).unwrap();
    let mut last = sys::ticks().unwrap();
    let mut redraw = true;
    while !sys::stop_requested().unwrap() {
        let now = sys::ticks().unwrap();
        if now.wrapping_sub(last) >= 100 {
            sys::send(HEARTBEAT).unwrap();
            last = now;
        }
        for _ in 0..32 {
            let Some(key) = frame.receive(keys) else {
                break;
            };
            match key {
                128 => term.scroll(term.rows as isize - 1),
                129 => term.scroll(1 - term.rows as isize),
                b => {
                    term.scroll(-128);
                    let _ = sys::console_send(b);
                }
            }
            redraw = true;
        }
        let next = sys::call(WINDOW_FOCUS, 0).unwrap_or(0) as u8;
        if redraw || next != focus {
            focus = next;
            let mut view = term.view();
            view.app = focus;
            frame.publish(&view);
            redraw = false
        }
        let mut dirty = 0u8;
        for i in 0..256 {
            match sys::call(TTY_RECEIVE, if i == 0 { 1 } else { 0 }) {
                Ok(word) if word & TTY_DEVICE_BYTE != 0 => {
                    let b = word as u8;
                    let _ = sys::console_send(if b == 13 { 10 } else { b });
                }
                Ok(word) => {
                    let b = word as u8;
                    if b == 10 {
                        let _ = sys::terminal_write(13);
                    }
                    let _ = sys::terminal_write(b);
                    let id = (word >> 9) as usize;
                    if id == 0 {
                        term.put(b);
                        redraw = true;
                    } else if let Some(client) = clients.get_mut(id - 1) {
                        client.put(b);
                        dirty |= 1 << (id - 1);
                    }
                }
                Err(_) => break,
            }
        }
        for (index, client) in clients.iter().enumerate() {
            if dirty & (1 << index) != 0 {
                unsafe { quartz_terminal::surface::window(index) }.publish(&client.view());
            }
        }
    }
}
