//! Bounded ordinary filesystem operations with explicit write disposition.
use super::{check, ServiceError, ServiceLimits};
use crate::OperationLimits;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

#[derive(Debug, Clone, Copy)]
pub enum WriteMode {
    Replace,
    CreateNew,
    Append,
}

pub fn read(
    path: impl AsRef<Path>,
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<Vec<u8>, ServiceError> {
    let path = path.as_ref();
    check(control)?;
    let mut file = File::open(path)
        .map_err(|error| ServiceError::new("ReadFailed", error.to_string()).at(path))?;
    let metadata = file
        .metadata()
        .map_err(|error| ServiceError::new("ReadFailed", error.to_string()).at(path))?;
    if metadata.len() > limits.max_bytes as u64 {
        return Err(
            ServiceError::new("ByteLimitExceeded", "file exceeds configured byte limit").at(path),
        );
    }
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        check(control)?;
        let count = file
            .read(&mut buffer)
            .map_err(|error| ServiceError::new("ReadFailed", error.to_string()).at(path))?;
        if count == 0 {
            break;
        }
        if count > limits.max_bytes.saturating_sub(bytes.len()) {
            return Err(
                ServiceError::new("ByteLimitExceeded", "file grew beyond byte limit").at(path),
            );
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    check(control)?;
    Ok(bytes)
}
pub fn read_utf8(
    path: impl AsRef<Path>,
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<String, ServiceError> {
    let path = path.as_ref();
    String::from_utf8(read(path, limits, control)?)
        .map_err(|error| ServiceError::new("InvalidUtf8", error.to_string()).at(path))
}
pub fn write(
    path: impl AsRef<Path>,
    bytes: &[u8],
    mode: WriteMode,
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<usize, ServiceError> {
    let path = path.as_ref();
    check(control)?;
    if bytes.len() > limits.max_bytes {
        return Err(ServiceError::new("ByteLimitExceeded", "output exceeds byte limit").at(path));
    }
    let mut options = OpenOptions::new();
    options.write(true);
    match mode {
        WriteMode::Replace => {
            options.create(true).truncate(true);
        }
        WriteMode::CreateNew => {
            options.create_new(true);
        }
        WriteMode::Append => {
            options.create(true).append(true);
        }
    }
    let mut file = options
        .open(path)
        .map_err(|error| ServiceError::new("WriteFailed", error.to_string()).at(path))?;
    let mut written = 0;
    let result = (|| {
        while written < bytes.len() {
            check(control)?;
            let end = (written + 8192).min(bytes.len());
            let count = file
                .write(&bytes[written..end])
                .map_err(|error| ServiceError::new("WriteFailed", error.to_string()))?;
            if count == 0 {
                return Err(ServiceError::new("WriteFailed", "writer made no progress"));
            }
            written += count;
        }
        file.sync_all()
            .map_err(|error| ServiceError::new("SyncFailed", error.to_string()))?;
        Ok(())
    })();
    result.map_err(|mut error| {
        error.path = Some(path.to_owned());
        error.bytes_written = written;
        error
    })?;
    Ok(written)
}
