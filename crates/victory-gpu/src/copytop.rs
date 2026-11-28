//! Which title buffers the refreshes' copied bytes are of
//! (`VICTORY_COPY_TOP=1`, off by default).
//!
//! With the title's FidelityFX upscale path (FSR 3 frame generation on, own
//! upscaler off) the frame line's copies rose to ~64 MB a frame against
//! ~26 MB with the title's own temporal pass (fix loop iterations 38-41).
//! The copy line only gives totals; this names the ten buffers whose
//! refreshes copied the most per frame, as `VICTORY_LAND_TOP` does for the
//! read-back.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_COPY_TOP").is_some_and(|v| v == "1"))
}

/// Per title buffer (start, bytes): refreshes, bytes asked about, bytes
/// copied, since the last frame-rate line.
static TOP: Mutex<Option<HashMap<(u64, u64), [u64; 3]>>> = Mutex::new(None);

/// One refresh of `span`'s copy: `asked` bytes looked at, `copied` copied.
pub(crate) fn count(span: (u64, u64), asked: usize, copied: usize) {
    let mut top = TOP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let e = top.get_or_insert_with(Default::default).entry(span).or_default();
    e[0] += 1;
    e[1] += asked as u64;
    e[2] += copied as u64;
}

/// The buffers most bytes were copied up for, per frame.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let taken = TOP.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().unwrap_or_default();
    let all: u64 = taken.values().map(|e| e[2]).sum();
    let with_bytes = taken.values().filter(|e| e[2] > 0).count();
    let mut v: Vec<_> = taken.into_iter().collect();
    v.sort_by(|a, b| b.1[2].cmp(&a.1[2]).then(b.1[0].cmp(&a.1[0])));
    let mb = |b: u64| b as f64 / frames / (1 << 20) as f64;
    let list: Vec<String> = v
        .iter()
        .take(10)
        .map(|((start, len), e)| {
            format!(
                "{start:#x}+{len:#x} ({:.1} MB): {:.2} MB copied of {:.1} MB asked, {:.1} refreshes",
                *len as f64 / (1 << 20) as f64,
                mb(e[2]),
                mb(e[1]),
                e[0] as f64 / frames
            )
        })
        .collect();
    tracing::info!(
        "refreshes per frame by title buffer (VICTORY_COPY_TOP=1): {:.2} MB copied, {} buffers refreshed, {} with bytes copied; the most: {}",
        mb(all),
        v.len(),
        with_bytes,
        list.join("; ")
    );
}
