//! The supported backend uses local NTFS handles, with delete sharing disabled
//! while a directory chain or temporary file is bound. No external crate is used.
use std::{
    ffi::c_void,
    fs::File,
    io, mem,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr,
};

type Handle = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}
#[repr(C)]
#[derive(Default)]
struct FileInformation {
    attributes: u32,
    creation: FileTime,
    access: FileTime,
    write: FileTime,
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[repr(C)]
struct RenameHeader {
    flags: u32,
    root: Handle,
    name_bytes: u32,
    name: [u16; 1],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        creation: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn GetFileInformationByHandle(file: Handle, info: *mut FileInformation) -> i32;
    fn GetFileInformationByHandleEx(file: Handle, class: u32, info: *mut c_void, size: u32) -> i32;
    fn SetFileInformationByHandle(file: Handle, class: u32, info: *const c_void, size: u32) -> i32;
    fn GetVolumeInformationByHandleW(
        root: Handle,
        volume: *mut u16,
        volume_len: u32,
        serial: *mut u32,
        max_component: *mut u32,
        flags: *mut u32,
        filesystem: *mut u16,
        filesystem_len: u32,
    ) -> i32;
    fn GetFinalPathNameByHandleW(file: Handle, path: *mut u16, length: u32, flags: u32) -> u32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    pub volume: u32,
    pub index: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub identity: Identity,
    pub size: u64,
    pub write: u64,
    pub attributes: u32,
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn open(path: &Path, access: u32, share: u32, creation: u32, directory: bool) -> io::Result<File> {
    let text = wide(path);
    let flags = 0x0020_0000 | if directory { 0x0200_0000 } else { 0x80 };
    // SAFETY: text is NUL-terminated; no pointers survive the synchronous call.
    let handle = unsafe {
        CreateFileW(
            text.as_ptr(),
            access,
            share,
            ptr::null(),
            creation,
            flags,
            ptr::null_mut(),
        )
    };
    if handle as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW returned a newly owned, valid kernel handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub(crate) fn directory(path: &Path) -> io::Result<File> {
    // A metadata-only READ_ATTRIBUTES handle did not block directory rename
    // in the deterministic NTFS race test. Include FILE_LIST_DIRECTORY so the
    // held directory participates in sharing; still never enumerate entries.
    open(path, 0x81, 3, 3, true)
}
pub(crate) fn read(path: &Path) -> io::Result<File> {
    open(path, 0x8000_0000, 1, 3, true)
}
pub(crate) fn inspect(path: &Path) -> io::Result<File> {
    open(path, 0x80, 3, 3, true)
}
pub(crate) fn temporary(path: &Path) -> io::Result<File> {
    open(path, 0xc001_0000, 1, 1, false)
}

pub(crate) fn snapshot(file: &File) -> io::Result<Snapshot> {
    let mut info = FileInformation::default();
    // SAFETY: info has the Windows BY_HANDLE_FILE_INFORMATION layout.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Snapshot {
        identity: Identity {
            volume: info.volume,
            index: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
        },
        size: (u64::from(info.size_high) << 32) | u64::from(info.size_low),
        write: (u64::from(info.write.high) << 32) | u64::from(info.write.low),
        attributes: info.attributes,
    })
}

pub(crate) fn insensitive(file: &File) -> io::Result<bool> {
    let mut flags = 0_u32;
    // FileCaseSensitiveInfo=23. Unsupported Windows/filesystems fail closed.
    // SAFETY: this information class returns one DWORD of flags.
    if unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), 23, (&mut flags as *mut u32).cast(), 4)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(flags & 1 == 0)
}

pub(crate) fn ntfs(root: &File) -> io::Result<bool> {
    let mut filesystem = [0_u16; 32];
    // SAFETY: root is a live owned handle; filesystem is a bounded output buffer.
    if unsafe {
        GetVolumeInformationByHandleW(
            root.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            filesystem.as_mut_ptr(),
            32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let end = filesystem
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(filesystem.len());
    Ok(&filesystem[..end] == [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16])
}

pub(crate) fn final_path(file: &File) -> io::Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut name = vec![0_u16; 8192];
    // VOLUME_NAME_GUID=1: use the held volume, not a mutable DOS drive mapping.
    // SAFETY: name is an initialized output buffer of exactly the stated length.
    let count =
        unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), name.as_mut_ptr(), 8192, 1) };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    if count >= 8192 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    Ok(std::path::PathBuf::from(std::ffi::OsString::from_wide(
        &name[..count as usize],
    )))
}

/// Rename the owned temporary handle once, explicitly refusing replacement.
pub(crate) fn publish(file: &File, destination: &Path) -> io::Result<()> {
    let name: Vec<u16> = destination.as_os_str().encode_wide().collect();
    let name_bytes = name
        .len()
        .checked_mul(2)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    // Compute the actual repr(C) variable-array offset, including pointer padding.
    let uninit = mem::MaybeUninit::<RenameHeader>::uninit();
    let base = uninit.as_ptr();
    // SAFETY: addr_of! does not read the uninitialized allocation.
    let offset = unsafe { ptr::addr_of!((*base).name) as usize - base as usize };
    let bytes = offset
        .checked_add(name_bytes)
        .and_then(|n| n.checked_add(2))
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let size = u32::try_from(bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut buffer = vec![0_usize; bytes.div_ceil(mem::size_of::<usize>())];
    // SAFETY: usize backing storage has pointer alignment; length covers every
    // written field, the length-delimited UTF-16 file name and an extra NUL
    // required by the Win32 path conversion (not counted in FileNameLength).
    unsafe {
        let header = buffer.as_mut_ptr().cast::<RenameHeader>();
        ptr::addr_of_mut!((*header).flags).write(0);
        ptr::addr_of_mut!((*header).root).write(ptr::null_mut());
        ptr::addr_of_mut!((*header).name_bytes).write(u32::try_from(name_bytes).unwrap());
        ptr::copy_nonoverlapping(
            name.as_ptr(),
            buffer.as_mut_ptr().cast::<u8>().add(offset).cast::<u16>(),
            name.len(),
        );
        if SetFileInformationByHandle(file.as_raw_handle(), 3, buffer.as_ptr().cast(), size) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Delete only the link opened by this owned temporary handle, without a path race.
pub(crate) fn discard(file: &File) -> io::Result<()> {
    let delete: u8 = 1;
    // SAFETY: FileDispositionInfo=4 accepts FILE_DISPOSITION_INFO (one BOOLEAN).
    if unsafe {
        SetFileInformationByHandle(file.as_raw_handle(), 4, (&delete as *const u8).cast(), 1)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
