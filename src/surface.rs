//! Private, single-producer text surface for the native boot pair.
//! Each process writes only its own page. An interrupted publish leaves
//! the old displayed frame intact until the next even sequence number.
use super::{EMPTY, Screen};
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering::*};

#[repr(C)]
pub struct Frame {
    serial: AtomicU32,
    consumed: AtomicU32,
    row: AtomicU8,
    col: AtomicU8,
    cursor: AtomicU8,
    app: AtomicU8,
    settings: AtomicU8,
    roles: [AtomicU8; 25],
    icons: [AtomicU8; 25],
    text: [AtomicU8; 2000],
}
#[repr(C)]
pub struct Keys {
    produced: AtomicU32,
    cols: AtomicU8,
    rows: AtomicU8,
    ring: [AtomicU8; 128],
}
const _: () = assert!(size_of::<Frame>() <= 4096 && size_of::<Keys>() <= 4096);

#[cfg(target_os = "none")]
/// # Safety
/// Only the display and terminal grants have these two page mappings.
/// T must be the type of the caller's writable page and U its peer's.
pub unsafe fn pages<T, U>() -> (&'static T, &'static U) {
    let base = quartz_syscall::SCANOUT_BASE as usize - (1 << 21);
    unsafe { (&*(base as *const T), &*((base + 4096) as *const U)) }
}

/// # Safety
/// Only the boot terminal and compositor have these mappings. The
/// compositor must use sample only. Each frame starts on its own page.
#[cfg(target_os = "none")]
pub unsafe fn window(index: usize) -> &'static Frame {
    assert!(index < 4);
    unsafe { &*((quartz_syscall::WINDOW_BASE + 4096 * index) as *const Frame) }
}

impl Keys {
    pub fn configure(&self, cols: u8, rows: u8) {
        self.cols.store(cols, Relaxed);
        self.rows.store(rows, Release);
    }
    pub fn dimensions(&self) -> (usize, usize) {
        let rows = self.rows.load(Acquire);
        (self.cols.load(Relaxed) as usize, rows as usize)
    }
    pub fn send(&self, peer: &Frame, bytes: &[u8]) -> bool {
        let n = self.produced.load(Relaxed);
        if bytes.len() > 128
            || n.wrapping_sub(peer.consumed.load(Acquire)) as usize > 128 - bytes.len()
        {
            return false;
        }
        for (i, &b) in bytes.iter().enumerate() {
            self.ring[(n as usize + i) % 128].store(b, Relaxed)
        }
        self.produced
            .store(n.wrapping_add(bytes.len() as u32), Release);
        true
    }
}
impl Frame {
    /// A replacement process never consumes the previous session's input.
    pub fn attach(&self, keys: &Keys) {
        self.consumed.store(keys.produced.load(Acquire), Release);
    }
    pub fn receive(&self, keys: &Keys) -> Option<u8> {
        let n = self.consumed.load(Relaxed);
        if n == keys.produced.load(Acquire) {
            return None;
        }
        let b = keys.ring[n as usize % 128].load(Relaxed);
        self.consumed.store(n.wrapping_add(1), Release);
        Some(b)
    }
    pub fn publish(&self, view: &Screen) {
        self.serial.fetch_add(1, AcqRel);
        for (dst, &c) in self.text.iter().zip(view.cells.iter().flatten()) {
            dst.store(c, Relaxed)
        }
        for (dst, src) in self.roles.iter().zip(view.roles) {
            dst.store(src, Relaxed);
        }
        for (dst, src) in self.icons.iter().zip(view.icons) {
            dst.store(src, Relaxed);
        }
        self.app.store(view.app, Relaxed);
        self.settings.store(view.settings, Relaxed);
        self.col.store(view.col as u8, Relaxed);
        self.row.store(view.row as u8, Relaxed);
        self.cursor.store(view.cursor as u8, Relaxed);
        self.serial.fetch_add(1, Release);
    }
    pub fn sample(&self, last: &mut u32) -> Option<Screen> {
        let n = self.serial.load(Acquire);
        if n == *last || n & 1 != 0 {
            return None;
        }
        let mut view = EMPTY;
        for (dst, src) in view.cells.iter_mut().flatten().zip(&self.text) {
            let b = src.load(Relaxed);
            *dst = if (32..127).contains(&b) { b } else { 32 };
        }
        for (dst, src) in view.roles.iter_mut().zip(&self.roles) {
            *dst = src.load(Relaxed);
        }
        for (dst, src) in view.icons.iter_mut().zip(&self.icons) {
            *dst = src.load(Relaxed);
        }
        view.app = self.app.load(Relaxed).min(4);
        view.settings = self.settings.load(Relaxed) & 7;
        view.row = self.row.load(Relaxed).min(24) as usize;
        view.col = self.col.load(Relaxed).min(80) as usize;
        view.cursor = self.cursor.load(Relaxed) != 0;
        core::sync::atomic::fence(Acquire);
        if n != self.serial.load(Relaxed) {
            return None;
        }
        *last = n;
        Some(view)
    }
}

#[test]
fn publication_and_backpressure() {
    // Zero is a valid initial value for all atomic integer fields.
    let (keys, frame): (Keys, Frame) = unsafe { core::mem::zeroed() };
    assert!(keys.send(&frame, &[7; 128]));
    assert!(!keys.send(&frame, b"x"));
    for _ in 0..128 {
        assert_eq!(frame.receive(&keys), Some(7))
    }
    assert_eq!(frame.receive(&keys), None);
    assert!(keys.send(&frame, b"old"));
    frame.attach(&keys);
    assert_eq!(frame.receive(&keys), None);
    assert!(keys.send(&frame, b"n"));
    assert_eq!(frame.receive(&keys), Some(b'n'));
    let mut n = 0;
    frame.publish(&EMPTY);
    assert_eq!(frame.sample(&mut n).unwrap().cells, EMPTY.cells);
    assert!(frame.sample(&mut n).is_none());
}

#[test]
fn independent_publication_with_interleaved_control_sequences() {
    let mut editor = super::Terminal::new(80, 25);
    let mut files = super::Terminal::new(80, 25);
    // Frame contains only atomic integers, all initialized to zero.
    let [a, b]: [Frame; 2] = unsafe { core::mem::zeroed() };
    let (mut first, mut second) = (0, 0);

    for &byte in b"\x1b[?1049h\x1b[?91" {
        editor.put(byte);
    }
    for &byte in b"\x1b[?1049h\x1b[?911hHome" {
        files.put(byte);
    }
    b.publish(&files.view());
    for &byte in b"2hDraft" {
        editor.put(byte);
    }
    a.publish(&editor.view());
    let doc = a.sample(&mut first).unwrap();
    let listing = b.sample(&mut second).unwrap();
    assert_eq!((doc.app, listing.app), (2, 1));
    assert_eq!(&doc.cells[0][..5], b"Draft");
    assert_eq!(&listing.cells[0][..4], b"Home");
    a.publish(&editor.view());
    assert!(b.sample(&mut second).is_none());
}
