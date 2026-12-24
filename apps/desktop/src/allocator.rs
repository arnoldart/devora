//! Global allocator tuned for the idle memory target on macOS.
//!
//! Recent macOS versions cache freed multi-megabyte `malloc` blocks instead of
//! returning the pages to the OS, so the software renderer's framebuffer stays
//! counted in the process footprint even after the window is destroyed. Serving
//! large allocations directly from `mmap` makes freeing them return the pages
//! immediately.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr;

/// Allocations of at least this size bypass the system malloc.
const MMAP_THRESHOLD: usize = 1 << 20;

/// `mmap` returns page-aligned memory; only smaller alignments are served here.
const MAX_MMAP_ALIGN: usize = 4096;

pub struct LargeMmapAllocator;

fn should_mmap(layout: &Layout) -> bool {
    layout.size() >= MMAP_THRESHOLD && layout.align() <= MAX_MMAP_ALIGN
}

/// Maps zero-filled anonymous memory, returning null on failure.
unsafe fn map_zeroed(layout: Layout) -> *mut u8 {
    // SAFETY: An anonymous private mapping has no file descriptor or offset
    // requirements and is zero-filled by the kernel.
    let mapped = unsafe {
        libc::mmap(
            ptr::null_mut(),
            layout.size(),
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        )
    };
    if mapped == libc::MAP_FAILED {
        ptr::null_mut()
    } else {
        mapped.cast()
    }
}

unsafe impl GlobalAlloc for LargeMmapAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if should_mmap(&layout) {
            // SAFETY: `layout` has a non-zero size and a supported alignment.
            unsafe { map_zeroed(layout) }
        } else {
            // SAFETY: Forwarding the caller's layout to the system allocator.
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if should_mmap(&layout) {
            // SAFETY: `layout` has a non-zero size and a supported alignment.
            unsafe { map_zeroed(layout) }
        } else {
            // SAFETY: Forwarding the caller's layout to the system allocator.
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if should_mmap(&layout) {
            // SAFETY: `ptr` was returned by `map_zeroed` for this layout.
            unsafe {
                libc::munmap(ptr.cast(), layout.size());
            }
        } else {
            // SAFETY: `ptr` was allocated by the system allocator for this layout.
            unsafe { System.dealloc(ptr, layout) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_allocation_is_aligned_zeroed_and_released() {
        let layout = Layout::from_size_align(MMAP_THRESHOLD * 2, 64).unwrap();
        // SAFETY: The layout is valid and the pointer is checked before use.
        let ptr = unsafe { LargeMmapAllocator.alloc_zeroed(layout) };
        assert!(!ptr.is_null());
        assert_eq!(ptr as usize % layout.align(), 0);
        // SAFETY: `ptr` points to `layout.size()` initialized zero bytes.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, layout.size()) };
        assert!(bytes.iter().all(|&byte| byte == 0));
        // SAFETY: `ptr` came from `alloc_zeroed` with the same layout.
        unsafe { LargeMmapAllocator.dealloc(ptr, layout) };
    }

    #[test]
    fn small_allocation_round_trips_through_system_allocator() {
        let layout = Layout::from_size_align(64, 8).unwrap();
        // SAFETY: The layout is valid and the pointer is checked before use.
        let ptr = unsafe { LargeMmapAllocator.alloc(layout) };
        assert!(!ptr.is_null());
        // SAFETY: `ptr` points to `layout.size()` writable bytes.
        unsafe {
            ptr.write_bytes(0xab, layout.size());
            assert_eq!(ptr.read(), 0xab);
            LargeMmapAllocator.dealloc(ptr, layout);
        }
    }
}
