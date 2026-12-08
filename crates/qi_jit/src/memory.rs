//! W^X OS executable memory allocator (zero external crate dependencies).
//!
//! Allocates page-aligned `RW` memory, copies emitted native machine code, and
//! flips protection to `RX` before execution. Never creates `RWX` pages.
//! Physical pages are returned immediately to the OS on `Drop`.

#[cfg(all(target_arch = "x86_64", any(windows, unix)))]
use std::ptr::NonNull;

/// An immutable, page-aligned, W^X (`RX`) native code buffer owned by a
/// compiled JIT module. Freed directly back to the OS on `Drop`.
pub struct ExecutableBuffer {
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    ptr: NonNull<u8>,
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    mapped_len: usize,
    code_len: usize,
}

// SAFETY: ExecutableBuffer holds immutable RX machine code pages freed only on Drop.
unsafe impl Send for ExecutableBuffer {}
unsafe impl Sync for ExecutableBuffer {}

impl ExecutableBuffer {
    /// Returns the number of OS-mapped bytes held by this buffer (page-aligned).
    pub fn mapped_bytes(&self) -> usize {
        #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
        {
            self.mapped_len
        }
        #[cfg(not(all(target_arch = "x86_64", any(windows, unix))))]
        {
            self.code_len
        }
    }

    /// Returns the emitted code length in bytes.
    pub fn code_bytes(&self) -> usize {
        self.code_len
    }

    /// Returns the base address of the executable buffer.
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    #[inline]
    pub fn as_ptr(&self) -> *const u8 {
        self.ptr.as_ptr() as *const u8
    }

    /// Allocates W^X executable memory containing `code`.
    #[cfg(all(target_arch = "x86_64", windows))]
    pub fn from_code(code: &[u8]) -> Result<Self, &'static str> {
        if code.is_empty() {
            return Err("cannot allocate empty executable buffer");
        }
        const MEM_COMMIT: u32 = 0x0000_1000;
        const MEM_RESERVE: u32 = 0x0000_2000;
        const PAGE_READWRITE: u32 = 0x04;
        const PAGE_EXECUTE_READ: u32 = 0x20;
        const PAGE_SIZE: usize = 4096;

        #[link(name = "kernel32")]
        extern "system" {
            fn VirtualAlloc(
                lp_address: *mut u8,
                dw_size: usize,
                fl_allocation_type: u32,
                fl_protect: u32,
            ) -> *mut u8;
            fn VirtualProtect(
                lp_address: *mut u8,
                dw_size: usize,
                fl_new_protect: u32,
                lpfl_old_protect: *mut u32,
            ) -> i32;
            fn VirtualFree(lp_address: *mut u8, dw_size: usize, dw_free_type: u32) -> i32;
            fn FlushInstructionCache(
                h_process: isize,
                lp_base_address: *const u8,
                dw_size: usize,
            ) -> i32;
            fn GetCurrentProcess() -> isize;
        }

        let mapped_len = code
            .len()
            .checked_add(PAGE_SIZE - 1)
            .ok_or("executable buffer size overflow")?
            & !(PAGE_SIZE - 1);

        // SAFETY: Requesting fresh private RW pages from Windows kernel32.
        let raw = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                mapped_len,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        let ptr = NonNull::new(raw).ok_or("VirtualAlloc failed for JIT code buffer")?;

        // SAFETY: `ptr` points to `mapped_len >= code.len()` writable bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), ptr.as_ptr(), code.len());
            // Fill trailing padding with INT3 (0xCC) so stray execution traps immediately.
            if mapped_len > code.len() {
                std::ptr::write_bytes(ptr.as_ptr().add(code.len()), 0xCC, mapped_len - code.len());
            }
            let mut old_protect: u32 = 0;
            let ok = VirtualProtect(ptr.as_ptr(), mapped_len, PAGE_EXECUTE_READ, &mut old_protect);
            if ok == 0 {
                const MEM_RELEASE: u32 = 0x0000_8000;
                let _ = VirtualFree(ptr.as_ptr(), 0, MEM_RELEASE);
                return Err("VirtualProtect(PAGE_EXECUTE_READ) failed");
            }
            let _ = FlushInstructionCache(GetCurrentProcess(), ptr.as_ptr(), mapped_len);
        }

        Ok(Self {
            ptr,
            mapped_len,
            code_len: code.len(),
        })
    }

    /// Allocates W^X executable memory containing `code` on Unix x86-64.
    #[cfg(all(target_arch = "x86_64", unix))]
    pub fn from_code(code: &[u8]) -> Result<Self, &'static str> {
        if code.is_empty() {
            return Err("cannot allocate empty executable buffer");
        }
        const PROT_READ: i32 = 0x1;
        const PROT_WRITE: i32 = 0x2;
        const PROT_EXEC: i32 = 0x4;
        const MAP_PRIVATE: i32 = 0x02;
        #[cfg(target_os = "macos")]
        const MAP_ANON: i32 = 0x1000;
        #[cfg(not(target_os = "macos"))]
        const MAP_ANON: i32 = 0x20;
        const PAGE_SIZE: usize = 4096;

        extern "C" {
            fn mmap(
                addr: *mut u8,
                length: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                offset: isize,
            ) -> *mut u8;
            fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
            fn munmap(addr: *mut u8, length: usize) -> i32;
        }

        let mapped_len = code
            .len()
            .checked_add(PAGE_SIZE - 1)
            .ok_or("executable buffer size overflow")?
            & !(PAGE_SIZE - 1);

        // SAFETY: Standard POSIX anonymous RW mapping.
        let raw = unsafe {
            mmap(
                std::ptr::null_mut(),
                mapped_len,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANON,
                -1,
                0,
            )
        };
        if raw.is_null() || raw as isize == -1 {
            return Err("mmap failed for JIT code buffer");
        }
        let ptr = NonNull::new(raw).ok_or("mmap returned null")?;

        // SAFETY: `ptr` points to `mapped_len >= code.len()` writable bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), ptr.as_ptr(), code.len());
            if mapped_len > code.len() {
                std::ptr::write_bytes(ptr.as_ptr().add(code.len()), 0xCC, mapped_len - code.len());
            }
            if mprotect(ptr.as_ptr(), mapped_len, PROT_READ | PROT_EXEC) != 0 {
                let _ = munmap(ptr.as_ptr(), mapped_len);
                return Err("mprotect(PROT_READ | PROT_EXEC) failed");
            }
        }

        Ok(Self {
            ptr,
            mapped_len,
            code_len: code.len(),
        })
    }

    #[cfg(not(all(target_arch = "x86_64", any(windows, unix))))]
    pub fn from_code(_code: &[u8]) -> Result<Self, &'static str> {
        Err("native JIT executable buffers are only enabled on x86_64 Windows/Unix")
    }
}

impl Drop for ExecutableBuffer {
    fn drop(&mut self) {
        #[cfg(all(target_arch = "x86_64", windows))]
        {
            const MEM_RELEASE: u32 = 0x0000_8000;
            #[link(name = "kernel32")]
            extern "system" {
                fn VirtualFree(lp_address: *mut u8, dw_size: usize, dw_free_type: u32) -> i32;
            }
            // SAFETY: `self.ptr` was allocated by `VirtualAlloc` with `MEM_RESERVE | MEM_COMMIT`.
            unsafe {
                let _ = VirtualFree(self.ptr.as_ptr(), 0, MEM_RELEASE);
            }
        }
        #[cfg(all(target_arch = "x86_64", unix))]
        {
            extern "C" {
                fn munmap(addr: *mut u8, length: usize) -> i32;
            }
            // SAFETY: `self.ptr` was mapped with `mmap` of size `self.mapped_len`.
            unsafe {
                let _ = munmap(self.ptr.as_ptr(), self.mapped_len);
            }
        }
    }
}
