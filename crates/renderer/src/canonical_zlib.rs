//! Canonical KSV compression, one bounded call in the existing native module.
use crate::{RuntimeError, RuntimeErrorExt};
use std::{
    alloc::{alloc_zeroed, dealloc, Layout},
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};
const HEADER: usize = 16;
static BLOCKS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
unsafe extern "C" {
    fn kart_canonical_deflate9(
        input: *const u8,
        length: u32,
        output: *mut u8,
        capacity: u32,
        written: *mut u32,
        allocate: unsafe extern "C" fn(*mut c_void, u32, u32) -> *mut c_void,
        release: unsafe extern "C" fn(*mut c_void, *mut c_void),
    ) -> i32;
}
unsafe extern "C" fn allocate(_opaque: *mut c_void, count: u32, size: u32) -> *mut c_void {
    let Some(bytes) = (count as usize)
        .checked_mul(size as usize)
        .and_then(|v| v.checked_add(HEADER))
        .filter(|v| *v <= 64 * 1024 * 1024)
    else {
        return ptr::null_mut();
    };
    let Ok(layout) = Layout::from_size_align(bytes, 16) else {
        return ptr::null_mut();
    };
    let pointer = unsafe { alloc_zeroed(layout) };
    if pointer.is_null() {
        return pointer.cast();
    }
    unsafe { pointer.cast::<usize>().write(bytes) };
    BLOCKS.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(bytes, Ordering::Relaxed);
    unsafe { pointer.add(HEADER).cast() }
}
unsafe extern "C" fn release(_opaque: *mut c_void, allocation: *mut c_void) {
    if allocation.is_null() {
        return;
    }
    let pointer = unsafe { allocation.cast::<u8>().sub(HEADER) };
    let bytes = unsafe { pointer.cast::<usize>().read() };
    BYTES.fetch_sub(bytes, Ordering::Relaxed);
    BLOCKS.fetch_sub(1, Ordering::Relaxed);
    unsafe { dealloc(pointer, Layout::from_size_align_unchecked(bytes, 16)) };
}
// Optimization note (ksv-canonical-zlib): pure Rust zlib-rs matched only27/34 byte
// fixtures and changed all four long KSV layouts, hence SHA-based replay IDs.
// Fixed unmodified zlib1.3.2 matched34/34 host fixtures; reuse it inside this
// Rust-owned module. A fully Rust encoder/SIMD is NOT_MEASURED and must preserve
// every byte, error, allocation release, long KSV identity and host/CPU A/B.
pub fn compress(input: &[u8]) -> Result<Vec<u8>, &'static str> {
    // Preserve the generic encoder's accepted sizes. KSV import limits belong
    // to its existing reader, not this shared compression primitive.
    let size = input.len();
    let cap = size
        .checked_add(size >> 12)
        .and_then(|n| n.checked_add(size >> 14))
        .and_then(|n| n.checked_add(size >> 25))
        .and_then(|n| n.checked_add(13))
        .filter(|n| *n <= u32::MAX as usize)
        .ok_or("Canonical compression exceeds host address capacity")?;
    let mut output = vec![0; cap];
    let mut length = 0;
    let code = unsafe {
        kart_canonical_deflate9(
            input.as_ptr(),
            input.len() as u32,
            output.as_mut_ptr(),
            cap as u32,
            &mut length,
            allocate,
            release,
        )
    };
    if code != 0 || length as usize > cap {
        return Err("Canonical KSV compression failed");
    }
    output.truncate(length as usize);
    Ok(output)
}
pub fn canonical_deflate9(input: &[u8]) -> Result<Vec<u8>, RuntimeError> {
    compress(input).map_err(RuntimeError::message)
}
pub fn canonical_zlib_stats() -> Vec<f64> {
    vec![
        BLOCKS.load(Ordering::Relaxed) as f64,
        BYTES.load(Ordering::Relaxed) as f64,
    ]
}
