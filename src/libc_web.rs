//! LAME, the MP3 encoder, is written in C and expects a C library, which browsers
//! do not have. These are the functions it uses; headers are in `platform/web/libc`.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ffi::{c_int, c_void};

/// Each block is preceded by its size.
const HEAD: usize = 16;

#[unsafe(no_mangle)]
unsafe extern "C" fn malloc(n: usize) -> *mut c_void {
    let Some(layout) = n.checked_add(HEAD).and_then(|n| Layout::from_size_align(n, HEAD).ok()) else { return std::ptr::null_mut() };
    unsafe {
        let p = alloc_zeroed(layout);
        if p.is_null() {
            return p.cast();
        }
        p.cast::<usize>().write(n);
        p.add(HEAD).cast()
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn calloc(n: usize, size: usize) -> *mut c_void {
    n.checked_mul(size).map_or(std::ptr::null_mut(), |n| unsafe { malloc(n) })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn free(p: *mut c_void) {
    if !p.is_null() {
        unsafe {
            let p = p.cast::<u8>().sub(HEAD);
            let n = p.cast::<usize>().read();
            dealloc(p, Layout::from_size_align_unchecked(n + HEAD, HEAD));
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn realloc(p: *mut c_void, n: usize) -> *mut c_void {
    unsafe {
        let new = malloc(n);
        if !p.is_null() && !new.is_null() {
            let old = p.cast::<u8>().sub(HEAD).cast::<usize>().read();
            std::ptr::copy_nonoverlapping(p.cast::<u8>(), new.cast(), old.min(n));
            free(p);
        }
        new
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn qsort(base: *mut c_void, n: usize, size: usize, cmp: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int) {
    // Insertion sort: LAME only sorts short tables.
    unsafe {
        let at = |i: usize| base.cast::<u8>().add(i * size);
        for i in 1..n {
            let mut j = i;
            while j > 0 && cmp(at(j - 1).cast(), at(j).cast()) > 0 {
                std::ptr::swap_nonoverlapping(at(j - 1), at(j), size);
                j -= 1;
            }
        }
    }
}

macro_rules! math {
    ($($name:ident($($a:ident),*) -> $t:ty;)*) => { $(
        #[unsafe(no_mangle)]
        extern "C" fn $name($($a: $t),*) -> $t { libm::$name($($a),*) }
    )* };
}
math! {
    sin(x) -> f64; cos(x) -> f64; tan(x) -> f64; atan(x) -> f64; atan2(y, x) -> f64;
    exp(x) -> f64; exp2(x) -> f64; log(x) -> f64; log10(x) -> f64; pow(x, y) -> f64;
    sinf(x) -> f32; cosf(x) -> f32; expf(x) -> f32; logf(x) -> f32; log10f(x) -> f32; powf(x, y) -> f32;
}
