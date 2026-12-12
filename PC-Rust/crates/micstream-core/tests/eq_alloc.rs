//! El procesado del EQ no debe asignar memoria en el camino caliente.
//!
//! Este binario de test usa un allocator contador; tras el calentamiento,
//! `EqProcessor::process` y `sync` deben hacer cero asignaciones.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use micstream_core::eq::{EqConfig, EqControl, EqProcessor};

struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.realloc(ptr, layout, new_size)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.alloc_zeroed(layout)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[test]
fn eq_process_does_not_allocate() {
    let mut cfg = EqConfig {
        enabled: true,
        ..EqConfig::default()
    };
    for (i, gain) in cfg.gains_db.iter_mut().enumerate() {
        *gain = if i % 2 == 0 { 3.0 } else { -2.0 };
    }
    let control = EqControl::new(&cfg);
    let mut processor = EqProcessor::new(48_000, &cfg);
    processor.set_generation(control.generation());

    let mut buffer = vec![1_000i16; 480];
    // Calentamiento: deja pasar el crossfade inicial.
    for _ in 0..8 {
        processor.process(&mut buffer);
    }

    ALLOCS.store(0, Ordering::SeqCst);
    for _ in 0..64 {
        processor.sync(&control);
        processor.process(&mut buffer);
    }
    assert_eq!(ALLOCS.load(Ordering::SeqCst), 0, "el EQ asignó memoria");
}
