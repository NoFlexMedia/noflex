// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    fs::File,
    io,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt as _,
        io::{AsRawHandle as _, FromRawHandle as _},
    },
    path::Path,
    ptr,
};

use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
            FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_DIRECTORY, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError,
            STATUS_FILE_IS_A_DIRECTORY, UNICODE_STRING,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
            FILE_BASIC_INFO, FILE_ID_INFO, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
            FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
            FILE_TYPE_DISK, FileAttributeTagInfo, FileBasicInfo, FileIdInfo,
            GetFileInformationByHandleEx, GetFileType, GetFinalPathNameByHandleW,
            GetVolumeInformationByHandleW, QueryDosDeviceW, SYNCHRONIZE, VOLUME_NAME_NONE,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

use super::ConfinedOpenError;

const COLON: u16 = b':' as u16;
const SLASH: u16 = b'/' as u16;
const BACKSLASH: u16 = b'\\' as u16;

#[derive(Debug)]
pub(super) struct DiskPath {
    drive: u16,
    names: Vec<Vec<u16>>,
}

impl DiskPath {
    /// Parse before `Path::components` or Win32 can collapse ambiguous spellings.
    pub(super) fn parse(path: &Path, directory: bool) -> Result<Self, ConfinedOpenError> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let [drive, COLON, slash, rest @ ..] = wide.as_slice() else {
            return Err(ConfinedOpenError::OutsideRoot);
        };
        let Some(drive) = u8::try_from(*drive).ok().filter(u8::is_ascii_alphabetic) else {
            return Err(ConfinedOpenError::OutsideRoot);
        };
        if !separator(*slash) || wide.len() > 32_767 {
            return Err(ConfinedOpenError::OutsideRoot);
        }
        let rest = if directory && rest.last().is_some_and(|c| separator(*c)) {
            &rest[..rest.len() - 1]
        } else {
            rest
        };
        let names = if rest.is_empty() && wide.len() == 3 {
            Vec::new()
        } else {
            rest.split(|c| separator(*c))
                .map(|name| {
                    if valid_name(name) {
                        Ok(name.to_vec())
                    } else {
                        Err(ConfinedOpenError::OutsideRoot)
                    }
                })
                .collect::<Result<_, _>>()?
        };
        Ok(Self {
            drive: u16::from(drive.to_ascii_uppercase()),
            names,
        })
    }

    /// The drive letter is case-insensitive; directory grants match exact names.
    pub(super) fn contains(&self, path: &Self) -> bool {
        self.drive == path.drive && path.names.starts_with(&self.names)
    }
}

fn separator(c: u16) -> bool {
    matches!(c, SLASH | BACKSLASH)
}

fn valid_name(wide: &[u16]) -> bool {
    if wide.len() > 255 {
        return false;
    }
    let Ok(name) = String::from_utf16(wide) else {
        return false;
    };
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_ascii_control() || matches!(c, '"' | '*' | ':' | '<' | '>' | '?' | '|'))
    {
        return false;
    }
    let (base, _) = name.split_once('.').unwrap_or((&name, ""));
    let base = base.trim_end_matches(' ').to_ascii_uppercase();
    !matches!(
        base.as_str(),
        "AUX" | "CON" | "CONIN$" | "CONOUT$" | "CLOCK$" | "NUL" | "PRN"
    ) && !base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|port| {
            matches!(
                port,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[derive(Debug)]
pub(super) struct Root {
    path: DiskPath,
    // No directory shares DELETE. Keep the whole chain pinned while opening its children.
    directories: Vec<File>,
}

impl Root {
    /// Pin a plain directory on a local NTFS volume, starting at the volume root.
    pub(super) fn new(path: DiskPath) -> io::Result<Self> {
        let mut directories = vec![volume_root(path.drive)?];
        walk_directories(&mut directories, None, &path.names)?;
        Ok(Self { path, directories })
    }

    /// Open one regular, unnamed file stream beneath the pinned root.
    pub(super) fn open(&self, path: &DiskPath) -> Result<File, ConfinedOpenError> {
        if !self.path.contains(path) {
            return Err(ConfinedOpenError::OutsideRoot);
        }
        let Some((leaf, parents)) = path.names[self.path.names.len()..].split_last() else {
            return Err(ConfinedOpenError::NotRegular);
        };
        let mut directories = Vec::new();
        let root = self.directories.last();
        walk_directories(&mut directories, root, parents)
            .map_err(ConfinedOpenError::Unavailable)?;
        open_component(
            directories.last().or(root),
            leaf,
            false,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
        )
        .map_err(|error| {
            if error.raw_os_error() == Some(ERROR_DIRECTORY as i32) {
                ConfinedOpenError::NotRegular
            } else {
                ConfinedOpenError::Unavailable(error)
            }
        })
    }
}

fn walk_directories(
    opened: &mut Vec<File>,
    root: Option<&File>,
    names: &[Vec<u16>],
) -> io::Result<()> {
    for name in names {
        let parent = opened.last().or(root).ok_or(io::ErrorKind::InvalidInput)?;
        let dir = open_component(Some(parent), name, true, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
        opened.push(dir);
    }
    Ok(())
}

fn volume_root(drive: u16) -> io::Result<File> {
    let mut targets = [0; 1024];
    let len = unsafe {
        QueryDosDeviceW(
            [drive, COLON, 0].as_ptr(),
            targets.as_mut_ptr(),
            targets.len() as u32,
        )
    };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    let target = targets.split(|c| *c == 0).next().unwrap_or_default();
    let mut name = String::from_utf16(target).map_err(|_| io::ErrorKind::Unsupported)?;
    // Use the physical target directly; opening the drive letter again would resolve it twice.
    if !name
        .strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err(io::ErrorKind::Unsupported.into());
    }
    name.push('\\');
    let file = open_component(
        None,
        &name.encode_utf16().collect::<Vec<_>>(),
        true,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    let mut filesystem = [0; 32];
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            filesystem.as_mut_ptr(),
            filesystem.len() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if !"NTFS\0".encode_utf16().eq(filesystem[..5].iter().copied()) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(file)
}

fn open_component(
    parent: Option<&File>,
    name: &[u16],
    directory: bool,
    share: u32,
) -> io::Result<File> {
    let byte_len = u16::try_from(size_of_val(name)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut name = name.to_vec();
    let unicode = UNICODE_STRING {
        Length: byte_len,
        MaximumLength: byte_len,
        Buffer: name.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.map_or(ptr::null_mut(), File::as_raw_handle),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let (access, kind) = if directory {
        (FILE_TRAVERSE, FILE_DIRECTORY_FILE)
    } else {
        (FILE_READ_DATA, FILE_NON_DIRECTORY_FILE)
    };
    let mut handle = ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &attributes,
            &mut status_block,
            ptr::null(),
            0,
            share,
            FILE_OPEN,
            kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    if status == STATUS_FILE_IS_A_DIRECTORY {
        return Err(io::Error::from_raw_os_error(ERROR_DIRECTORY as i32));
    }
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    if handle.is_null() {
        return Err(io::Error::other("no file handle returned"));
    }
    let file = unsafe { File::from_raw_handle(handle) };
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            ptr::from_mut(&mut tag).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if tag.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if (tag.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory {
        return Err(io::Error::from_raw_os_error(ERROR_DIRECTORY as i32));
    }
    if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
        return Err(io::ErrorKind::Unsupported.into());
    }
    if parent.is_some() {
        check_spelling(&file, &name)?;
    }
    Ok(file)
}

fn check_spelling(file: &File, name: &[u16]) -> io::Result<()> {
    // Reject short-name aliases and case mismatches using the opened handle, not a path lookup.
    let mut normalized = vec![0; 512];
    let get_name = |buffer: &mut [u16]| unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_NONE,
        )
    } as usize;
    let mut len = get_name(&mut normalized);
    if len >= normalized.len() && len <= 32_768 {
        normalized.resize(len, 0);
        len = get_name(&mut normalized);
    }
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= normalized.len() || normalized[..len].rsplit(|c| *c == BACKSLASH).next() != Some(name)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// Identity and change times for the opened NTFS file, not its current name.
pub(crate) fn revision_data(file: &File) -> io::Result<(u64, [u8; 16], [i64; 3])> {
    let mut id = FILE_ID_INFO::default();
    let mut basic = FILE_BASIC_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            ptr::from_mut(&mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) != 0
            && GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                ptr::from_mut(&mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) != 0
    };
    if !ok {
        return Err(io::Error::last_os_error());
    }
    Ok((
        id.VolumeSerialNumber,
        id.FileId.Identifier,
        [basic.CreationTime, basic.LastWriteTime, basic.ChangeTime],
    ))
}
