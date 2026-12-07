//! Restricted local filesystem backend (Windows NTFS and POSIX / macOS / Linux).
//! Authorization precedes every filesystem probe.
#[cfg(unix)]
use crate::unix as os;
#[cfg(windows)]
use crate::windows as os;
use crate::RunnerError;
use lyi_vm::application::{
    AppCapabilities, AppControl, AppFailure, AppIoContext, AppLimits, AppServices, IoError,
    OutputError, OutputPlan, OutputPreflight, ReadText,
};
use std::{
    cell::Cell,
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Location {
    path: PathBuf,
    key: String,
}
#[derive(Debug, Clone, Copy)]
enum PathIssue {
    Invalid,
    Unsupported,
}

#[cfg(not(unix))]
fn location(base: &str, input: &str) -> Result<Location, PathIssue> {
    if input.is_empty() || input.len() > 4096 || input.contains('\0') {
        return Err(PathIssue::Invalid);
    }
    let input = input.replace('/', "\\");
    let absolute = input.as_bytes().get(1) == Some(&b':');
    let text = if absolute {
        input
    } else {
        if input.starts_with('\\') || base.is_empty() {
            return Err(PathIssue::Invalid);
        }
        format!("{}\\{}", base.trim_end_matches('\\'), input)
    };
    let bytes = text.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err(PathIssue::Invalid);
    }
    let mut components = Vec::new();
    for component in text[3..].split('\\') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            if components.pop().is_none() {
                return Err(PathIssue::Invalid);
            }
            continue;
        }
        if component.ends_with(['.', ' '])
            || component
                .chars()
                .any(|c| c < ' ' || "<>:\"|?*~".contains(c))
        {
            return Err(PathIssue::Unsupported);
        }
        let stem = component
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|tail| {
                matches!(
                    tail,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return Err(PathIssue::Unsupported);
        }
        if component.encode_utf16().count() > 255 {
            return Err(PathIssue::Unsupported);
        }
        components.push(component);
    }
    let mut normalized = format!("{}:\\", (bytes[0] as char).to_ascii_uppercase());
    normalized.push_str(&components.join("\\"));
    if normalized.len() > 4096 {
        return Err(PathIssue::Invalid);
    }
    if !base.is_empty() {
        let folded = normalized.to_ascii_lowercase();
        let prefix = base.trim_end_matches('\\').to_ascii_lowercase();
        let tail = if folded.starts_with(&(prefix.clone() + "\\")) {
            &normalized[prefix.len() + 1..]
        } else if folded == prefix {
            ""
        } else {
            normalized.as_str()
        };
        if tail.chars().any(|c| {
            !c.is_ascii()
                && (!c.to_uppercase().eq(std::iter::once(c))
                    || !c.to_lowercase().eq(std::iter::once(c)))
        }) {
            return Err(PathIssue::Unsupported);
        }
    }
    // ASCII folding is deliberately restrictive. Unicode aliases are detected
    // by handle identity when both protected files exist, never by lowercase.
    let key = normalized.to_ascii_lowercase();
    Ok(Location {
        path: PathBuf::from(normalized),
        key,
    })
}

/// Portable POSIX / macOS path normalization and restriction rules.
/// Compiled on every host so Windows unit tests also cover Unix path validation.
#[cfg_attr(not(unix), allow(dead_code))]
fn normalize_unix_location(base: &str, input: &str) -> Result<Location, PathIssue> {
    if input.is_empty() || input.len() > 4096 || input.contains('\0') {
        return Err(PathIssue::Invalid);
    }
    let text = if input.starts_with('/') {
        input.to_owned()
    } else {
        if base.is_empty() || !base.starts_with('/') {
            return Err(PathIssue::Invalid);
        }
        format!("{}/{}", base.trim_end_matches('/'), input)
    };
    if !text.starts_with('/') {
        return Err(PathIssue::Invalid);
    }
    let mut components = Vec::new();
    for component in text[1..].split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            if components.pop().is_none() {
                return Err(PathIssue::Invalid);
            }
            continue;
        }
        if component.chars().any(|c| c < ' ' || c == '\x7f') || component.len() > 255 {
            return Err(PathIssue::Unsupported);
        }
        components.push(component);
    }
    let normalized = if components.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}", components.join("/"))
    };
    if normalized.len() > 4096 {
        return Err(PathIssue::Invalid);
    }
    // On macOS APFS/HFS+ (commonly case-insensitive), ASCII folding conservatively
    // prevents lexical collisions; `(dev, ino)` handle identity catches all aliases.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let key = normalized.to_ascii_lowercase();
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let key = normalized.clone();
    Ok(Location {
        path: PathBuf::from(normalized),
        key,
    })
}

#[cfg(unix)]
fn location(base: &str, input: &str) -> Result<Location, PathIssue> {
    normalize_unix_location(base, input)
}

pub fn validate_absolute_base(base: &str) -> Result<(), &'static str> {
    location("", base)
        .map(|_| ())
        .map_err(|_| "unsupported absolute base")
}
pub fn validate_capability_path(base: &str, path: &str) -> Result<(), &'static str> {
    location(base, path)
        .map(|_| ())
        .map_err(|_| "unsupported capability path")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalIoUsage {
    pub read_attempts: u64,
    pub preflight_calls: u64,
    pub metadata_ops: u64,
    pub read_bytes: u64,
    pub work: u64,
    pub request_bytes: u64,
    pub open_handles: usize,
    pub peak_open_handles: usize,
    pub cleanup_failures: u64,
}

struct Meter<'a> {
    limits: &'a AppLimits,
    control: &'a AppControl,
    usage: LocalIoUsage,
    live: Rc<Cell<usize>>,
}
impl Meter<'_> {
    fn add(current: &mut u64, n: u64, cap: u64, key: &'static str) -> Result<(), AppFailure> {
        let next = current
            .checked_add(n)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > cap {
            return Err(AppFailure::Limit(key));
        }
        *current = next;
        Ok(())
    }
}
struct Session<'a, 'b, 'c> {
    meter: &'a mut Meter<'b>,
    context: Option<&'a mut AppIoContext<'c>>,
    initial_handles: usize,
    opened: usize,
}
impl<'a, 'b, 'c> Session<'a, 'b, 'c> {
    fn new(meter: &'a mut Meter<'b>, context: Option<&'a mut AppIoContext<'c>>) -> Self {
        let initial_handles = meter.live.get();
        Self {
            meter,
            context,
            initial_handles,
            opened: 0,
        }
    }
    fn work(&mut self, n: u64) -> Result<(), AppFailure> {
        self.work_local(n)?;
        if let Some(ctx) = self.context.as_mut() {
            ctx.charge_work(n)?;
        }
        Ok(())
    }
    fn work_local(&mut self, n: u64) -> Result<(), AppFailure> {
        self.meter.control.checkpoint()?;
        Meter::add(
            &mut self.meter.usage.work,
            n,
            self.meter.limits.max_io_work,
            "io_work",
        )?;
        Ok(())
    }
    fn reserve(&mut self, n: usize) -> Result<(), AppFailure> {
        self.work_local(1)?;
        if n > isize::MAX as usize {
            return Err(AppFailure::ArithmeticOverflow);
        }
        Meter::add(
            &mut self.meter.usage.request_bytes,
            n as u64,
            self.meter.limits.max_io_request_bytes,
            "io_request_bytes",
        )?;
        if let Some(ctx) = self.context.as_mut() {
            ctx.reserve_bytes(n)?;
        }
        Ok(())
    }
    fn metadata(&mut self) -> Result<(), AppFailure> {
        self.work_local(1)?;
        Meter::add(
            &mut self.meter.usage.metadata_ops,
            1,
            self.meter.limits.max_metadata_ops,
            "metadata_ops",
        )?;
        if let Some(ctx) = self.context.as_mut() {
            ctx.metadata_operation()?;
        }
        Ok(())
    }
    fn bytes(&mut self, n: usize) -> Result<(), AppFailure> {
        self.work_local(n as u64)?;
        Meter::add(
            &mut self.meter.usage.read_bytes,
            n as u64,
            self.meter.limits.max_read_bytes,
            "read_bytes",
        )?;
        if let Some(ctx) = self.context.as_mut() {
            ctx.read_bytes(n)?;
        }
        Ok(())
    }
    fn open(
        &mut self,
        path_bytes: usize,
        operation: impl FnOnce() -> io::Result<File>,
    ) -> Result<Result<Held, io::Error>, AppFailure> {
        self.work(path_bytes as u64)?;
        self.reserve(
            path_bytes
                .checked_add(1)
                .and_then(|n| n.checked_mul(2))
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        self.work_local(1)?;
        if self.meter.live.get() >= self.meter.limits.max_open_handles {
            return Err(AppFailure::Limit("open_handles"));
        }
        if let Some(ctx) = self.context.as_mut() {
            ctx.handle_open()?;
            self.opened += 1;
        }
        let file = match operation() {
            Ok(file) => file,
            Err(error) => return Ok(Err(error)),
        };
        let live = self.meter.live.get() + 1;
        self.meter.live.set(live);
        self.meter.usage.peak_open_handles = self.meter.usage.peak_open_handles.max(live);
        Ok(Ok(Held {
            file,
            live: self.meter.live.clone(),
        }))
    }
    fn path(&mut self, base: &str, path: &str) -> Result<Result<Location, PathIssue>, AppFailure> {
        if path.len() > self.meter.limits.max_path_bytes {
            return Ok(Err(PathIssue::Invalid));
        }
        self.work(path.len() as u64 + base.len() as u64 + 1)?;
        self.reserve(
            path.len()
                .checked_add(base.len())
                .and_then(|n| n.checked_add(16))
                .and_then(|n| n.checked_mul(32))
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        Ok(location(base, path))
    }
}
impl Drop for Session<'_, '_, '_> {
    fn drop(&mut self) {
        if let Some(ctx) = self.context.as_mut() {
            let closed = self
                .initial_handles
                .saturating_add(self.opened)
                .saturating_sub(self.meter.live.get());
            for _ in 0..closed {
                ctx.handle_close();
            }
        }
    }
}
struct Held {
    file: File,
    live: Rc<Cell<usize>>,
}
impl Drop for Held {
    fn drop(&mut self) {
        self.live.set(self.live.get().saturating_sub(1));
    }
}

#[cfg(any(windows, unix))]
struct Parent {
    chain: Vec<Held>,
    identity: os::Identity,
    path: PathBuf,
}

/// A host artifact binding is deliberately independent of business capabilities.
/// The leaf and every ancestor remain pinned after the read meter is dropped.
pub(crate) struct ArtifactBinding {
    pub(crate) bytes: Vec<u8>,
    pub(crate) usage: LocalIoUsage,
    #[cfg(any(windows, unix))]
    _file: Held,
    #[cfg(any(windows, unix))]
    _parent: Parent,
}

#[cfg(not(any(windows, unix)))]
pub(crate) fn read_artifact_binding(
    _path: &str,
    _max_bytes: usize,
    _control: &AppControl,
) -> Result<ArtifactBinding, RunnerError> {
    Err(RunnerError::UnsupportedPlatform)
}

#[cfg(unix)]
pub(crate) fn read_artifact_binding(
    path: &str,
    max_bytes: usize,
    control: &AppControl,
) -> Result<ArtifactBinding, RunnerError> {
    let mut limits = crate::development_limits();
    limits.max_path_bytes = 4096;
    limits.max_file_bytes = max_bytes;
    limits.max_read_bytes = (max_bytes as u64)
        .checked_add(1)
        .ok_or(AppFailure::ArithmeticOverflow)?;
    limits.max_metadata_ops = 16_384;
    limits.max_open_handles = 2049;
    limits.max_io_request_bytes = 64 * 1_048_576;
    limits.max_io_work = 128 * 1_048_576;
    let mut meter = Meter {
        limits: &limits,
        control,
        usage: LocalIoUsage::default(),
        live: Rc::new(Cell::new(0)),
    };
    let mut io = Session::new(&mut meter, None);
    let location = io
        .path("", path)?
        .map_err(|_| RunnerError::Artifact("unsupported absolute artifact path".into()))?;
    let parent = bind_parent(&location, &mut io)?
        .map_err(|error| RunnerError::Artifact(format!("artifact parent: {error:?}")))?;
    let leaf = location
        .path
        .file_name()
        .ok_or_else(|| RunnerError::Artifact("artifact must be a regular file".into()))?;
    io.reserve(
        parent
            .path
            .as_os_str()
            .len()
            .checked_add(leaf.len() + 1)
            .and_then(|n| n.checked_mul(2))
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let physical = parent.path.join(leaf);
    let failure = |error: std::io::Error| {
        RunnerError::Artifact(format!("artifact file I/O: {:?}", error.raw_os_error()))
    };
    let mut file = io
        .open(physical.as_os_str().len(), || os::read(&physical))?
        .map_err(failure)?;
    io.metadata()?;
    let before = os::snapshot(&file.file).map_err(failure)?;
    if !before.is_file || before.is_symlink || before.is_dir {
        return Err(RunnerError::Artifact(
            "artifact must be a regular non-symlink file".into(),
        ));
    }
    if before.size > max_bytes as u64 {
        return Err(RunnerError::Artifact(
            "artifact exceeds file byte limit".into(),
        ));
    }
    let capacity = usize::try_from(before.size).map_err(|_| AppFailure::ArithmeticOverflow)?;
    io.reserve(capacity)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(capacity)
        .map_err(|_| RunnerError::Artifact("artifact buffer allocation failed".into()))?;
    let mut buffer = [0_u8; 8192];
    loop {
        io.work(1)?;
        let request = (capacity - bytes.len()).min(buffer.len() - 1) + 1;
        let count = file.file.read(&mut buffer[..request]).map_err(failure)?;
        io.bytes(count)?;
        if count == 0 {
            break;
        }
        let next = bytes
            .len()
            .checked_add(count)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > capacity {
            return Err(RunnerError::Artifact(
                "artifact changed while reading".into(),
            ));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    io.metadata()?;
    let after = os::snapshot(&file.file).map_err(failure)?;
    if before != after || after.size != bytes.len() as u64 {
        return Err(RunnerError::Artifact(
            "artifact changed while reading".into(),
        ));
    }
    io.work(1)?;
    drop(io);
    let usage = LocalIoUsage {
        open_handles: meter.live.get(),
        ..meter.usage
    };
    Ok(ArtifactBinding {
        bytes,
        usage,
        _file: file,
        _parent: parent,
    })
}

#[cfg(windows)]
pub(crate) fn read_artifact_binding(
    path: &str,
    max_bytes: usize,
    control: &AppControl,
) -> Result<ArtifactBinding, RunnerError> {
    // Separate, explicit limits: artifact bytes never consume or extend a
    // business read grant. Only this host function can use this meter.
    let mut limits = crate::development_limits();
    limits.max_path_bytes = 4096;
    limits.max_file_bytes = max_bytes;
    limits.max_read_bytes = (max_bytes as u64)
        .checked_add(1)
        .ok_or(AppFailure::ArithmeticOverflow)?;
    limits.max_metadata_ops = 16_384;
    limits.max_open_handles = 2049;
    limits.max_io_request_bytes = 64 * 1_048_576;
    limits.max_io_work = 128 * 1_048_576;
    let mut meter = Meter {
        limits: &limits,
        control,
        usage: LocalIoUsage::default(),
        live: Rc::new(Cell::new(0)),
    };
    let mut io = Session::new(&mut meter, None);
    let location = io
        .path("", path)?
        .map_err(|_| RunnerError::Artifact("unsupported absolute artifact path".into()))?;
    let parent = bind_parent(&location, &mut io)?
        .map_err(|error| RunnerError::Artifact(format!("artifact parent: {error:?}")))?;
    let leaf = location
        .path
        .file_name()
        .ok_or_else(|| RunnerError::Artifact("artifact must be a regular file".into()))?;
    io.reserve(
        parent
            .path
            .as_os_str()
            .len()
            .checked_add(leaf.len() + 1)
            .and_then(|n| n.checked_mul(2))
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let physical = parent.path.join(leaf);
    let failure = |error: std::io::Error| {
        RunnerError::Artifact(format!("artifact file I/O: {:?}", error.raw_os_error()))
    };
    let mut file = io
        .open(physical.as_os_str().len(), || os::read(&physical))?
        .map_err(failure)?;
    io.metadata()?;
    let before = os::snapshot(&file.file).map_err(failure)?;
    if before.attributes & (0x400 | 0x10 | 0x40) != 0 {
        return Err(RunnerError::Artifact(
            "artifact must be a regular non-reparse file".into(),
        ));
    }
    if before.size > max_bytes as u64 {
        return Err(RunnerError::Artifact(
            "artifact exceeds file byte limit".into(),
        ));
    }
    let capacity = usize::try_from(before.size).map_err(|_| AppFailure::ArithmeticOverflow)?;
    io.reserve(capacity)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(capacity)
        .map_err(|_| RunnerError::Artifact("artifact buffer allocation failed".into()))?;
    let mut buffer = [0_u8; 8192];
    loop {
        io.work(1)?;
        // One extra byte detects growth without requesting another allocation.
        let request = (capacity - bytes.len()).min(buffer.len() - 1) + 1;
        let count = file.file.read(&mut buffer[..request]).map_err(failure)?;
        io.bytes(count)?;
        if count == 0 {
            break;
        }
        let next = bytes
            .len()
            .checked_add(count)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > capacity {
            return Err(RunnerError::Artifact(
                "artifact changed while reading".into(),
            ));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    io.metadata()?;
    let after = os::snapshot(&file.file).map_err(failure)?;
    if before != after || after.size != bytes.len() as u64 {
        return Err(RunnerError::Artifact(
            "artifact changed while reading".into(),
        ));
    }
    io.work(1)?;
    drop(io);
    let usage = LocalIoUsage {
        open_handles: meter.live.get(),
        ..meter.usage
    };
    Ok(ArtifactBinding {
        bytes,
        usage,
        _file: file,
        _parent: parent,
    })
}
#[cfg(any(windows, unix))]
struct Receipt {
    output_key: String,
    parent: Parent,
}

struct State {
    base: String,
    reads: Vec<Location>,
    output: Option<Location>,
    protected: BTreeSet<String>,
    attempts: BTreeSet<String>,
    #[cfg(any(windows, unix))]
    read_ids: Vec<os::Identity>,
    #[cfg(any(windows, unix))]
    receipt: Option<Receipt>,
}
pub struct LocalServices<'a> {
    capabilities: &'a AppCapabilities,
    state: State,
    meter: Meter<'a>,
}
impl<'a> LocalServices<'a> {
    pub fn new(
        capabilities: &'a AppCapabilities,
        limits: &'a AppLimits,
        control: &'a AppControl,
    ) -> Result<Self, RunnerError> {
        control.checkpoint()?;
        if capabilities.base().len() > limits.max_path_bytes
            || capabilities.read_files().len() > limits.max_protected_paths
        {
            return Err(AppFailure::InvalidCapabilities.into());
        }
        let mut meter = Meter {
            limits,
            control,
            usage: LocalIoUsage::default(),
            live: Rc::new(Cell::new(0)),
        };
        let base = {
            let mut io = Session::new(&mut meter, None);
            let base = io
                .path("", capabilities.base())?
                .map_err(|_| AppFailure::InvalidCapabilities)?;
            let text = base.path.to_str().ok_or(AppFailure::InvalidCapabilities)?;
            io.reserve(text.len())?;
            text.to_owned()
        };
        let mut result = Self {
            capabilities,
            state: State {
                base,
                reads: Vec::new(),
                output: None,
                protected: BTreeSet::new(),
                attempts: BTreeSet::new(),
                #[cfg(any(windows, unix))]
                read_ids: Vec::new(),
                #[cfg(any(windows, unix))]
                receipt: None,
            },
            meter,
        };
        {
            let mut io = Session::new(&mut result.meter, None);
            io.reserve(
                capabilities
                    .read_files()
                    .len()
                    .checked_mul(std::mem::size_of::<Location>())
                    .ok_or(AppFailure::ArithmeticOverflow)?,
            )?;
            result
                .state
                .reads
                .reserve_exact(capabilities.read_files().len());
            for path in capabilities.read_files() {
                let grant = io
                    .path(&result.state.base, path)?
                    .map_err(|_| AppFailure::InvalidCapabilities)?;
                remember(&mut result.state.protected, &grant.key, &mut io)?;
                result.state.reads.push(grant);
            }
            if let Some(path) = capabilities.new_utf8() {
                result.state.output = Some(
                    io.path(&result.state.base, path)?
                        .map_err(|_| AppFailure::InvalidCapabilities)?,
                );
            }
            #[cfg(any(windows, unix))]
            {
                // Validate only the authorized base here; missing grant leaves
                // and ancestors remain valid capabilities without probes.
                let base_as_leaf = io
                    .path(&result.state.base, ".qi-base-check")?
                    .map_err(|_| AppFailure::InvalidCapabilities)?;
                bind_parent(&base_as_leaf, &mut io)?.map_err(RunnerError::Output)?;
            }
            #[cfg(not(any(windows, unix)))]
            {
                return Err(RunnerError::UnsupportedPlatform);
            }
        }
        #[cfg(any(windows, unix))]
        {
            Ok(result)
        }
    }
    pub fn usage(&self) -> LocalIoUsage {
        LocalIoUsage {
            open_handles: self.meter.live.get(),
            ..self.meter.usage
        }
    }
    fn binding(&self, context: &AppIoContext<'_>) -> Result<(), AppFailure> {
        if context.control().identity() != self.meter.control.identity()
            || !self.capabilities.same_instance(context.capabilities())
        {
            return Err(AppFailure::InvalidCapabilities);
        }
        Ok(())
    }
    pub fn publish(&mut self, plan: &OutputPlan) -> Result<(), RunnerError> {
        self.meter.control.checkpoint()?;
        if matches!(plan, OutputPlan::None) {
            #[cfg(any(windows, unix))]
            {
                self.state.receipt = None;
            }
            return Ok(());
        }
        #[cfg(any(windows, unix))]
        {
            let mut io = Session::new(&mut self.meter, None);
            publish_impl(&mut self.state, plan, &mut io)
        }
        #[cfg(not(any(windows, unix)))]
        {
            Err(RunnerError::UnsupportedPlatform)
        }
    }
}
fn remember(
    set: &mut BTreeSet<String>,
    key: &str,
    io: &mut Session<'_, '_, '_>,
) -> Result<(), AppFailure> {
    io.work(set.len() as u64 + 1)?;
    if !set.contains(key) {
        if set.len() >= io.meter.limits.max_protected_paths {
            return Err(AppFailure::Limit("protected_paths"));
        }
        io.reserve(key.len() + std::mem::size_of::<String>() + 512)?;
        set.insert(key.to_owned());
    }
    Ok(())
}
impl AppServices for LocalServices<'_> {
    fn read_utf8(
        &mut self,
        path: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<ReadText, AppFailure> {
        self.binding(context)?;
        let mut io = Session::new(&mut self.meter, Some(context));
        io.work(1)?;
        Meter::add(
            &mut io.meter.usage.read_attempts,
            1,
            io.meter.limits.max_read_attempts,
            "read_attempts",
        )?;
        #[cfg(any(windows, unix))]
        {
            read_impl(&mut self.state, path, &mut io)
        }
        #[cfg(not(any(windows, unix)))]
        {
            Ok(ReadText::Err(IoError::UnsupportedPath(path.to_owned())))
        }
    }
    fn preflight_new_utf8(
        &mut self,
        path: &str,
        protected_paths: &[String],
        context: &mut AppIoContext<'_>,
    ) -> Result<OutputPreflight, AppFailure> {
        self.binding(context)?;
        let mut io = Session::new(&mut self.meter, Some(context));
        io.work(1)?;
        Meter::add(
            &mut io.meter.usage.preflight_calls,
            1,
            io.meter.limits.max_preflight_calls,
            "preflight_calls",
        )?;
        #[cfg(any(windows, unix))]
        {
            preflight_impl(&mut self.state, path, protected_paths, &mut io)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = protected_paths;
            Ok(OutputPreflight::Err(OutputError::UnsupportedPath(
                path.to_owned(),
            )))
        }
    }
}

#[cfg(any(windows, unix))]
fn code(error: &io::Error) -> i64 {
    i64::from(error.raw_os_error().unwrap_or(-1))
}
#[cfg(windows)]
fn output_io(path: &str, error: io::Error) -> OutputError {
    match error.raw_os_error() {
        Some(2 | 3) => OutputError::ParentNotFound(path.into()),
        Some(5 | 32 | 33) => OutputError::Denied(path.into()),
        Some(80 | 183) => OutputError::AlreadyExists(path.into()),
        Some(267) => OutputError::NotDirectory(path.into()),
        _ => OutputError::IoFailure(path.into(), code(&error)),
    }
}
#[cfg(unix)]
fn output_io(path: &str, error: io::Error) -> OutputError {
    match error.kind() {
        io::ErrorKind::NotFound => OutputError::ParentNotFound(path.into()),
        io::ErrorKind::PermissionDenied => OutputError::Denied(path.into()),
        io::ErrorKind::AlreadyExists => OutputError::AlreadyExists(path.into()),
        io::ErrorKind::NotADirectory => OutputError::NotDirectory(path.into()),
        _ => {
            // ELOOP (40 on Linux, 62 on macOS) from O_NOFOLLOW indicates a symlink.
            if matches!(error.raw_os_error(), Some(40 | 62)) {
                OutputError::UnsupportedPath(path.into())
            } else {
                OutputError::IoFailure(path.into(), code(&error))
            }
        }
    }
}
#[cfg(windows)]
fn read_io(path: &str, error: io::Error) -> IoError {
    match error.raw_os_error() {
        Some(2 | 3) => IoError::NotFound(path.into()),
        Some(5 | 32 | 33) => IoError::Denied(path.into()),
        _ => IoError::IoFailure(path.into(), code(&error)),
    }
}
#[cfg(unix)]
fn read_io(path: &str, error: io::Error) -> IoError {
    match error.kind() {
        io::ErrorKind::NotFound => IoError::NotFound(path.into()),
        io::ErrorKind::PermissionDenied => IoError::Denied(path.into()),
        io::ErrorKind::IsADirectory => IoError::NotRegularFile(path.into()),
        _ => {
            if matches!(error.raw_os_error(), Some(40 | 62)) {
                IoError::UnsupportedPath(path.into())
            } else {
                IoError::IoFailure(path.into(), code(&error))
            }
        }
    }
}
#[cfg(any(windows, unix))]
fn as_read(error: OutputError, path: &str) -> IoError {
    match error {
        OutputError::ParentNotFound(_) => IoError::NotFound(path.into()),
        OutputError::Denied(_) => IoError::Denied(path.into()),
        OutputError::InvalidPath(_) => IoError::InvalidPath(path.into()),
        OutputError::UnsupportedPath(_) => IoError::UnsupportedPath(path.into()),
        OutputError::NotDirectory(_) => IoError::NotRegularFile(path.into()),
        OutputError::IoFailure(_, code) => IoError::IoFailure(path.into(), code),
        _ => IoError::Changed(path.into()),
    }
}
#[cfg(windows)]
fn bind_parent(
    location: &Location,
    io: &mut Session<'_, '_, '_>,
) -> Result<Result<Parent, OutputError>, AppFailure> {
    let display = location.path.to_string_lossy();
    let text = location
        .path
        .to_str()
        .ok_or(AppFailure::InvalidCapabilities)?;
    io.reserve(
        display
            .len()
            .checked_mul(32)
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let parts: Vec<_> = text[3..].split('\\').collect();
    let mut chain = Vec::with_capacity(parts.len());
    let mut physical = PathBuf::from(&text[..3]);
    for index in 0..parts.len() {
        if index > 0 {
            physical.push(parts[index - 1]);
        }
        io.metadata()?;
        let held = match io.open(physical.as_os_str().len(), || os::directory(&physical))? {
            Ok(file) => file,
            Err(error) => return Ok(Err(output_io(&display, error))),
        };
        io.metadata()?;
        let snapshot = match os::snapshot(&held.file) {
            Ok(value) => value,
            Err(error) => return Ok(Err(output_io(&display, error))),
        };
        if snapshot.attributes & 0x400 != 0 {
            return Ok(Err(OutputError::UnsupportedPath(display.into())));
        }
        if snapshot.attributes & 0x10 == 0 {
            return Ok(Err(OutputError::NotDirectory(display.into())));
        }
        io.metadata()?;
        if !os::insensitive(&held.file).unwrap_or(false) {
            return Ok(Err(OutputError::UnsupportedPath(display.into())));
        }
        if chain.is_empty() {
            io.metadata()?;
            if !os::ntfs(&held.file).unwrap_or(false) {
                return Ok(Err(OutputError::UnsupportedPath(display.into())));
            }
            io.metadata()?;
            io.reserve(8192 * 6)?;
            physical = match os::final_path(&held.file) {
                Ok(value) => value,
                Err(error) => return Ok(Err(output_io(&display, error))),
            };
        }
        io.reserve(std::mem::size_of::<Held>())?;
        chain.push(held);
    }
    let last = chain.last().ok_or(AppFailure::InvalidCapabilities)?;
    io.metadata()?;
    let identity = match os::snapshot(&last.file) {
        Ok(value) => value.identity,
        Err(error) => return Ok(Err(output_io(&display, error))),
    };
    Ok(Ok(Parent {
        chain,
        identity,
        path: physical,
    }))
}
#[cfg(windows)]
fn inspect(
    location: &Location,
    parent: &Parent,
    io: &mut Session<'_, '_, '_>,
) -> Result<Result<Option<os::Snapshot>, OutputError>, AppFailure> {
    let physical = parent.path.join(
        location
            .path
            .file_name()
            .ok_or(AppFailure::InvalidCapabilities)?,
    );
    io.metadata()?;
    io.reserve(
        physical
            .as_os_str()
            .len()
            .checked_mul(2)
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let held = match io.open(physical.as_os_str().len(), || os::inspect(&physical))? {
        Ok(file) => file,
        Err(error) if matches!(error.raw_os_error(), Some(2 | 3)) => return Ok(Ok(None)),
        Err(error) => return Ok(Err(output_io(&location.path.to_string_lossy(), error))),
    };
    io.metadata()?;
    match os::snapshot(&held.file) {
        Ok(value) if value.attributes & 0x400 == 0 => Ok(Ok(Some(value))),
        Ok(_) => Ok(Err(OutputError::UnsupportedPath(
            location.path.to_string_lossy().into(),
        ))),
        Err(error) => Ok(Err(output_io(&location.path.to_string_lossy(), error))),
    }
}
#[cfg(any(windows, unix))]
fn verify_output(
    state: &State,
    output: &Location,
    io: &mut Session<'_, '_, '_>,
) -> Result<Result<Parent, OutputError>, AppFailure> {
    let display = output.path.to_string_lossy();
    io.work(state.protected.len() as u64 + state.attempts.len() as u64 + 1)?;
    if state.protected.contains(&output.key) || state.attempts.contains(&output.key) {
        return Ok(Err(OutputError::ProtectedPath(display.into())));
    }
    let parent = match bind_parent(output, io)? {
        Ok(value) => value,
        Err(error) => return Ok(Err(error)),
    };
    if let Some(receipt) = &state.receipt {
        if receipt.output_key != output.key || receipt.parent.identity != parent.identity {
            return Ok(Err(OutputError::Changed(display.into())));
        }
    }
    if let Some(target) = match inspect(output, &parent, io)? {
        Ok(value) => value,
        Err(error) => return Ok(Err(error)),
    } {
        for id in &state.read_ids {
            io.work(1)?;
            if *id == target.identity {
                return Ok(Err(OutputError::ProtectedPath(display.into())));
            }
        }
        // Every allowlisted path is protected, including never-read inputs.
        // Only those authorized paths may be inspected for hard-link identity.
        for grant in &state.reads {
            let grant_parent = match bind_parent(grant, io)? {
                Ok(value) => value,
                Err(OutputError::ParentNotFound(_)) => continue,
                Err(error) => return Ok(Err(error)),
            };
            match inspect(grant, &grant_parent, io)? {
                Ok(Some(snapshot)) if snapshot.identity == target.identity => {
                    return Ok(Err(OutputError::ProtectedPath(display.into())))
                }
                Ok(_) => (),
                Err(error) => return Ok(Err(error)),
            }
        }
        return Ok(Err(OutputError::AlreadyExists(display.into())));
    }
    Ok(Ok(parent))
}
#[cfg(any(windows, unix))]
fn protect_inputs(
    state: &mut State,
    paths: &[String],
    io: &mut Session<'_, '_, '_>,
) -> Result<Result<(), OutputError>, AppFailure> {
    if paths.len() > io.meter.limits.max_protected_paths {
        return Err(AppFailure::Limit("protected_paths"));
    }
    for path in paths {
        // Extra protections are lexical only; they never grant metadata access.
        let location = match io.path(&state.base, path)? {
            Ok(value) => value,
            Err(PathIssue::Invalid) => return Ok(Err(OutputError::InvalidPath(path.clone()))),
            Err(PathIssue::Unsupported) => {
                return Ok(Err(OutputError::UnsupportedPath(path.clone())))
            }
        };
        remember(&mut state.protected, &location.key, io)?;
    }
    Ok(Ok(()))
}
#[cfg(any(windows, unix))]
fn preflight_impl(
    state: &mut State,
    path: &str,
    protected: &[String],
    io: &mut Session<'_, '_, '_>,
) -> Result<OutputPreflight, AppFailure> {
    let output = match io.path(&state.base, path)? {
        Ok(value) => value,
        Err(PathIssue::Invalid) => {
            return Ok(OutputPreflight::Err(OutputError::InvalidPath(path.into())))
        }
        Err(PathIssue::Unsupported) => {
            return Ok(OutputPreflight::Err(OutputError::UnsupportedPath(
                path.into(),
            )))
        }
    };
    if state
        .output
        .as_ref()
        .is_none_or(|grant| grant.key != output.key)
    {
        return Ok(OutputPreflight::Err(OutputError::Denied(path.into())));
    }
    if let Err(error) = protect_inputs(state, protected, io)? {
        return Ok(OutputPreflight::Err(error));
    }
    match verify_output(state, &output, io)? {
        Ok(parent) => {
            io.work(1)?;
            state.receipt = Some(Receipt {
                output_key: output.key,
                parent,
            });
            Ok(OutputPreflight::Clear)
        }
        Err(error) => Ok(OutputPreflight::Err(error)),
    }
}
#[cfg(windows)]
fn read_impl(
    state: &mut State,
    path: &str,
    io: &mut Session<'_, '_, '_>,
) -> Result<ReadText, AppFailure> {
    if state.output.is_some() && state.receipt.is_none() {
        return Err(AppFailure::OutputPreflightRequired);
    }
    let location = match io.path(&state.base, path)? {
        Ok(value) => value,
        Err(PathIssue::Invalid) => return Ok(ReadText::Err(IoError::InvalidPath(path.into()))),
        Err(PathIssue::Unsupported) => {
            return Ok(ReadText::Err(IoError::UnsupportedPath(path.into())))
        }
    };
    remember(&mut state.attempts, &location.key, io)?;
    io.work(state.reads.len() as u64 + 1)?;
    if !state.reads.iter().any(|grant| grant.key == location.key) {
        return Ok(ReadText::Err(IoError::Denied(path.into())));
    }
    let parent = match bind_parent(&location, io)? {
        Ok(value) => value,
        Err(error) => return Ok(ReadText::Err(as_read(error, path))),
    };
    let physical = parent.path.join(
        location
            .path
            .file_name()
            .ok_or(AppFailure::InvalidCapabilities)?,
    );
    io.reserve(
        physical
            .as_os_str()
            .len()
            .checked_mul(2)
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let mut held = match io.open(physical.as_os_str().len(), || os::read(&physical))? {
        Ok(file) => file,
        Err(error) => return Ok(ReadText::Err(read_io(path, error))),
    };
    io.metadata()?;
    let before = match os::snapshot(&held.file) {
        Ok(value) => value,
        Err(error) => return Ok(ReadText::Err(read_io(path, error))),
    };
    if before.attributes & 0x400 != 0 {
        return Ok(ReadText::Err(IoError::UnsupportedPath(path.into())));
    }
    if before.attributes & 0x10 != 0 {
        return Ok(ReadText::Err(IoError::NotRegularFile(path.into())));
    }
    if before.size > io.meter.limits.max_file_bytes as u64 {
        return Ok(ReadText::Err(IoError::TooLarge(path.into())));
    }
    if !state.read_ids.contains(&before.identity) {
        io.work(state.read_ids.len() as u64 + 1)?;
        if state.read_ids.len() == state.read_ids.capacity() {
            io.reserve(
                state
                    .read_ids
                    .len()
                    .checked_add(1)
                    .and_then(|n| n.checked_mul(std::mem::size_of::<os::Identity>()))
                    .ok_or(AppFailure::ArithmeticOverflow)?,
            )?;
            state.read_ids.reserve_exact(1);
        }
        state.read_ids.push(before.identity);
    }
    let capacity = usize::try_from(before.size).map_err(|_| AppFailure::ArithmeticOverflow)?;
    io.reserve(capacity)?;
    let mut bytes = Vec::with_capacity(capacity);
    let mut buffer = [0_u8; 8192];
    loop {
        io.work(1)?;
        let count = match held.file.read(&mut buffer) {
            Ok(count) => count,
            Err(error) => return Ok(ReadText::Err(read_io(path, error))),
        };
        io.bytes(count)?;
        if count == 0 {
            break;
        }
        let next = bytes
            .len()
            .checked_add(count)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > io.meter.limits.max_file_bytes {
            return Ok(ReadText::Err(IoError::TooLarge(path.into())));
        }
        if next > capacity {
            return Ok(ReadText::Err(IoError::Changed(path.into())));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    io.metadata()?;
    let after = match os::snapshot(&held.file) {
        Ok(value) => value,
        Err(error) => return Ok(ReadText::Err(read_io(path, error))),
    };
    if before != after || after.size != bytes.len() as u64 {
        return Ok(ReadText::Err(IoError::Changed(path.into())));
    }
    io.work(bytes.len() as u64)?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(ReadText::Ok(text)),
        Err(error) => Ok(ReadText::Err(IoError::InvalidUtf8(
            path.into(),
            error.utf8_error().valid_up_to() as i64,
        ))),
    }
}

#[cfg(windows)]
fn publish_impl(
    state: &mut State,
    plan: &OutputPlan,
    io: &mut Session<'_, '_, '_>,
) -> Result<(), RunnerError> {
    let OutputPlan::NewUtf8 {
        path,
        chunks,
        protected_paths,
    } = plan
    else {
        return Ok(());
    };
    let output = io
        .path(&state.base, path)?
        .map_err(|_| RunnerError::Output(OutputError::InvalidPath(path.clone())))?;
    if state
        .output
        .as_ref()
        .is_none_or(|grant| grant.key != output.key)
    {
        return Err(RunnerError::Output(OutputError::Denied(path.clone())));
    }
    if let Err(error) = protect_inputs(state, protected_paths, io)? {
        return Err(RunnerError::Output(error));
    }
    let parent = verify_output(state, &output, io)?.map_err(RunnerError::Output)?;
    #[cfg(test)]
    let observing_control = io.meter.control;
    #[cfg(test)]
    let observe = |point, temporary: Option<(&File, &std::path::Path)>, os_result| {
        crate::publication_races::observe(
            point,
            crate::publication_races::Context {
                control: observing_control,
                parent: &parent.chain.last().expect("bound parent").file,
                output: &output.path,
                temporary,
                os_result,
            },
        );
    };
    #[cfg(test)]
    observe(crate::publication_races::Point::ParentBound, None, None);
    if chunks.len() > io.meter.limits.max_report_chunks {
        return Err(AppFailure::Limit("report_chunks").into());
    }
    let mut bytes = 0usize;
    for chunk in chunks {
        io.work(1)?;
        bytes = bytes
            .checked_add(chunk.len())
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if bytes > io.meter.limits.max_report_bytes {
            return Err(AppFailure::Limit("report_bytes").into());
        }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = &parent.path;
    let mut temporary = None;
    for _ in 0..16 {
        io.work(1)?;
        let name = format!(
            ".qi-report-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        io.reserve(
            directory
                .as_os_str()
                .len()
                .checked_mul(2)
                .and_then(|n| n.checked_add(name.len() * 2 + 2))
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        let path = directory.join(name);
        io.metadata()?;
        match io.open(path.as_os_str().len(), || os::temporary(&path))? {
            Ok(file) => {
                temporary = Some((file, path));
                break;
            }
            Err(error) if matches!(error.raw_os_error(), Some(80 | 183)) => continue,
            Err(error) => {
                return Err(RunnerError::Output(output_io(
                    &path.to_string_lossy(),
                    error,
                )))
            }
        }
    }
    let (mut temporary, temporary_path) =
        temporary.ok_or(AppFailure::Limit("temporary_collisions"))?;
    #[cfg(test)]
    observe(
        crate::publication_races::Point::TemporaryCreated,
        Some((&temporary.file, &temporary_path)),
        None,
    );
    #[cfg(test)]
    let mut test_write_handle =
        crate::publication_races::replace_write_handle(&mut temporary.file, &temporary_path);
    let mut renamed = false;
    let result = (|| -> Result<(), RunnerError> {
        for chunk in chunks {
            for part in chunk.as_bytes().chunks(8192) {
                io.work(part.len() as u64 + 1)?;
                temporary.file.write_all(part).map_err(|error| {
                    #[cfg(test)]
                    crate::publication_races::record_write_failure(error.raw_os_error());
                    RunnerError::Output(output_io(&temporary_path.to_string_lossy(), error))
                })?;
            }
        }
        io.work(1)?;
        temporary.file.sync_all().map_err(|error| {
            RunnerError::Output(output_io(&temporary_path.to_string_lossy(), error))
        })?;
        #[cfg(test)]
        observe(
            crate::publication_races::Point::TemporarySynced,
            Some((&temporary.file, &temporary_path)),
            None,
        );
        // Recheck the held parent identity and every protection immediately
        // before the one publication gate. The no-replace rename is decisive.
        io.metadata()?;
        let current = os::snapshot(
            &parent
                .chain
                .last()
                .ok_or(AppFailure::InvalidCapabilities)?
                .file,
        )
        .map_err(|error| RunnerError::Output(output_io(&path, error)))?;
        if current.identity != parent.identity {
            return Err(RunnerError::Output(OutputError::Changed(path.clone())));
        }
        if let Some(_) = inspect(&output, &parent, io)?.map_err(RunnerError::Output)? {
            return Err(RunnerError::Output(OutputError::AlreadyExists(
                path.clone(),
            )));
        }
        io.reserve(
            parent
                .path
                .as_os_str()
                .len()
                .checked_add(path.len())
                .and_then(|n| n.checked_mul(6))
                .and_then(|n| n.checked_add(128))
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        io.metadata()?;
        #[cfg(test)]
        observe(
            crate::publication_races::Point::BeforeAuthorize,
            Some((&temporary.file, &temporary_path)),
            None,
        );
        io.meter.control.authorize_publication()?;
        #[cfg(test)]
        observe(
            crate::publication_races::Point::AfterAuthorize,
            Some((&temporary.file, &temporary_path)),
            None,
        );
        let physical = parent.path.join(
            output
                .path
                .file_name()
                .ok_or(AppFailure::InvalidCapabilities)?,
        );
        match os::publish(&temporary.file, &physical) {
            Ok(()) => {
                renamed = true;
                #[cfg(test)]
                observe(
                    crate::publication_races::Point::OsReturned,
                    Some((&temporary.file, &temporary_path)),
                    Some(crate::publication_races::OsResult::Published),
                );
                io.meter.control.mark_published()?;
                Ok(())
            }
            Err(error) => {
                #[cfg(test)]
                observe(
                    crate::publication_races::Point::OsReturned,
                    Some((&temporary.file, &temporary_path)),
                    Some(crate::publication_races::OsResult::Failed(
                        error.raw_os_error(),
                    )),
                );
                io.meter.control.mark_failed()?;
                Err(RunnerError::Output(output_io(path, error)))
            }
        }
    })();
    if result.is_err() && !renamed {
        #[cfg(test)]
        observe(
            crate::publication_races::Point::BeforeCleanup,
            Some((&temporary.file, &temporary_path)),
            None,
        );
        #[cfg(test)]
        if let Some((writable, true)) = test_write_handle.as_mut() {
            std::mem::swap(&mut temporary.file, writable);
        }
        // Cleanup always targets this owned handle, including after cancellation.
        // Its bounded accounting uses the same control, but cancellation cannot
        // make us abandon a safe attempt to remove our own temporary link.
        let _ = io.meter.control.checkpoint();
        io.meter.usage.work = io.meter.usage.work.saturating_add(1);
        io.meter.usage.metadata_ops = io.meter.usage.metadata_ops.saturating_add(1);
        if let Err(error) = os::discard(&temporary.file) {
            io.meter.usage.cleanup_failures = io.meter.usage.cleanup_failures.saturating_add(1);
            return Err(RunnerError::Cleanup {
                original: Box::new(result.err().unwrap()),
                temporary: temporary_path.to_string_lossy().into(),
                code: error.raw_os_error(),
                publication: io.meter.control.state(),
                usage: io.meter.usage,
            });
        }
    }
    if renamed {
        state.receipt = None;
    }
    result
}

#[cfg(unix)]
fn bind_parent(
    location: &Location,
    io: &mut Session<'_, '_, '_>,
) -> Result<Result<Parent, OutputError>, AppFailure> {
    let display = location.path.to_string_lossy();
    let text = location
        .path
        .to_str()
        .ok_or(AppFailure::InvalidCapabilities)?;
    if !text.starts_with('/') {
        return Ok(Err(OutputError::InvalidPath(display.into())));
    }
    io.reserve(
        display
            .len()
            .checked_mul(32)
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let parts: Vec<_> = text[1..]
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return Ok(Err(OutputError::InvalidPath(display.into())));
    }
    let mut chain = Vec::with_capacity(parts.len());
    let mut physical = PathBuf::from("/");
    for index in 0..parts.len() {
        if index > 0 {
            physical.push(parts[index - 1]);
        }
        io.metadata()?;
        let held = match io.open(physical.as_os_str().len(), || os::directory(&physical))? {
            Ok(file) => file,
            Err(error) => return Ok(Err(output_io(&display, error))),
        };
        io.metadata()?;
        let snapshot = match os::snapshot(&held.file) {
            Ok(value) => value,
            Err(error) => return Ok(Err(output_io(&display, error))),
        };
        if snapshot.is_symlink {
            return Ok(Err(OutputError::UnsupportedPath(display.into())));
        }
        if !snapshot.is_dir {
            return Ok(Err(OutputError::NotDirectory(display.into())));
        }
        io.reserve(std::mem::size_of::<Held>())?;
        chain.push(held);
    }
    let last = chain.last().ok_or(AppFailure::InvalidCapabilities)?;
    io.metadata()?;
    let identity = match os::snapshot(&last.file) {
        Ok(value) => value.identity,
        Err(error) => return Ok(Err(output_io(&display, error))),
    };
    let canonical = match os::final_path(&physical) {
        Ok(value) => value,
        Err(error) => return Ok(Err(output_io(&display, error))),
    };
    Ok(Ok(Parent {
        chain,
        identity,
        path: canonical,
    }))
}

#[cfg(unix)]
fn inspect(
    location: &Location,
    parent: &Parent,
    io: &mut Session<'_, '_, '_>,
) -> Result<Result<Option<os::Snapshot>, OutputError>, AppFailure> {
    let physical = parent.path.join(
        location
            .path
            .file_name()
            .ok_or(AppFailure::InvalidCapabilities)?,
    );
    io.metadata()?;
    io.reserve(
        physical
            .as_os_str()
            .len()
            .checked_mul(2)
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let held = match io.open(physical.as_os_str().len(), || os::inspect(&physical))? {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Ok(None)),
        Err(error) => return Ok(Err(output_io(&location.path.to_string_lossy(), error))),
    };
    io.metadata()?;
    match os::snapshot(&held.file) {
        Ok(value) if !value.is_symlink => Ok(Ok(Some(value))),
        Ok(_) => Ok(Err(OutputError::UnsupportedPath(
            location.path.to_string_lossy().into(),
        ))),
        Err(error) => Ok(Err(output_io(&location.path.to_string_lossy(), error))),
    }
}

#[cfg(unix)]
fn read_impl(
    state: &mut State,
    path: &str,
    io: &mut Session<'_, '_, '_>,
) -> Result<ReadText, AppFailure> {
    if state.output.is_some() && state.receipt.is_none() {
        return Err(AppFailure::OutputPreflightRequired);
    }
    let location = match io.path(&state.base, path)? {
        Ok(value) => value,
        Err(PathIssue::Invalid) => return Ok(ReadText::Err(IoError::InvalidPath(path.into()))),
        Err(PathIssue::Unsupported) => {
            return Ok(ReadText::Err(IoError::UnsupportedPath(path.into())))
        }
    };
    remember(&mut state.attempts, &location.key, io)?;
    io.work(state.reads.len() as u64 + 1)?;
    if !state.reads.iter().any(|grant| grant.key == location.key) {
        return Ok(ReadText::Err(IoError::Denied(path.into())));
    }
    let parent = match bind_parent(&location, io)? {
        Ok(value) => value,
        Err(error) => return Ok(ReadText::Err(as_read(error, path))),
    };
    let physical = parent.path.join(
        location
            .path
            .file_name()
            .ok_or(AppFailure::InvalidCapabilities)?,
    );
    io.reserve(
        physical
            .as_os_str()
            .len()
            .checked_mul(2)
            .ok_or(AppFailure::ArithmeticOverflow)?,
    )?;
    let mut held = match io.open(physical.as_os_str().len(), || os::read(&physical))? {
        Ok(file) => file,
        Err(error) => return Ok(ReadText::Err(read_io(path, error))),
    };
    io.metadata()?;
    let before = match os::snapshot(&held.file) {
        Ok(value) => value,
        Err(error) => return Ok(ReadText::Err(read_io(path, error))),
    };
    if before.is_symlink {
        return Ok(ReadText::Err(IoError::UnsupportedPath(path.into())));
    }
    if !before.is_file || before.is_dir {
        return Ok(ReadText::Err(IoError::NotRegularFile(path.into())));
    }
    if before.size > io.meter.limits.max_file_bytes as u64 {
        return Ok(ReadText::Err(IoError::TooLarge(path.into())));
    }
    if !state.read_ids.contains(&before.identity) {
        io.work(state.read_ids.len() as u64 + 1)?;
        if state.read_ids.len() == state.read_ids.capacity() {
            io.reserve(
                state
                    .read_ids
                    .len()
                    .checked_add(1)
                    .and_then(|n| n.checked_mul(std::mem::size_of::<os::Identity>()))
                    .ok_or(AppFailure::ArithmeticOverflow)?,
            )?;
            state.read_ids.reserve_exact(1);
        }
        state.read_ids.push(before.identity);
    }
    let capacity = usize::try_from(before.size).map_err(|_| AppFailure::ArithmeticOverflow)?;
    io.reserve(capacity)?;
    let mut bytes = Vec::with_capacity(capacity);
    let mut buffer = [0_u8; 8192];
    loop {
        io.work(1)?;
        let count = match held.file.read(&mut buffer) {
            Ok(count) => count,
            Err(error) => return Ok(ReadText::Err(read_io(path, error))),
        };
        io.bytes(count)?;
        if count == 0 {
            break;
        }
        let next = bytes
            .len()
            .checked_add(count)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > io.meter.limits.max_file_bytes {
            return Ok(ReadText::Err(IoError::TooLarge(path.into())));
        }
        if next > capacity {
            return Ok(ReadText::Err(IoError::Changed(path.into())));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    io.metadata()?;
    let after = match os::snapshot(&held.file) {
        Ok(value) => value,
        Err(error) => return Ok(ReadText::Err(read_io(path, error))),
    };
    if before != after || after.size != bytes.len() as u64 {
        return Ok(ReadText::Err(IoError::Changed(path.into())));
    }
    io.work(bytes.len() as u64)?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(ReadText::Ok(text)),
        Err(error) => Ok(ReadText::Err(IoError::InvalidUtf8(
            path.into(),
            error.utf8_error().valid_up_to() as i64,
        ))),
    }
}

#[cfg(unix)]
fn publish_impl(
    state: &mut State,
    plan: &OutputPlan,
    io: &mut Session<'_, '_, '_>,
) -> Result<(), RunnerError> {
    let OutputPlan::NewUtf8 {
        path,
        chunks,
        protected_paths,
    } = plan
    else {
        return Ok(());
    };
    let output = io
        .path(&state.base, path)?
        .map_err(|_| RunnerError::Output(OutputError::InvalidPath(path.clone())))?;
    if state
        .output
        .as_ref()
        .is_none_or(|grant| grant.key != output.key)
    {
        return Err(RunnerError::Output(OutputError::Denied(path.clone())));
    }
    if let Err(error) = protect_inputs(state, protected_paths, io)? {
        return Err(RunnerError::Output(error));
    }
    let parent = verify_output(state, &output, io)?.map_err(RunnerError::Output)?;
    if chunks.len() > io.meter.limits.max_report_chunks {
        return Err(AppFailure::Limit("report_chunks").into());
    }
    let mut bytes = 0usize;
    for chunk in chunks {
        io.work(1)?;
        bytes = bytes
            .checked_add(chunk.len())
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if bytes > io.meter.limits.max_report_bytes {
            return Err(AppFailure::Limit("report_bytes").into());
        }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = &parent.path;
    let mut temporary = None;
    for _ in 0..16 {
        io.work(1)?;
        let name = format!(
            ".qi-report-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        io.reserve(
            directory
                .as_os_str()
                .len()
                .checked_mul(2)
                .and_then(|n| n.checked_add(name.len() * 2 + 2))
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        let temp_path = directory.join(name);
        io.metadata()?;
        match io.open(temp_path.as_os_str().len(), || os::temporary(&temp_path))? {
            Ok(file) => {
                temporary = Some((file, temp_path));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(RunnerError::Output(output_io(
                    &temp_path.to_string_lossy(),
                    error,
                )))
            }
        }
    }
    let (mut temporary, temporary_path) =
        temporary.ok_or(AppFailure::Limit("temporary_collisions"))?;
    io.metadata()?;
    let temp_identity = os::snapshot(&temporary.file)
        .map_err(|error| RunnerError::Output(output_io(&temporary_path.to_string_lossy(), error)))?
        .identity;
    let mut published = false;
    let result = (|| -> Result<(), RunnerError> {
        for chunk in chunks {
            for part in chunk.as_bytes().chunks(8192) {
                io.work(part.len() as u64 + 1)?;
                temporary.file.write_all(part).map_err(|error| {
                    RunnerError::Output(output_io(&temporary_path.to_string_lossy(), error))
                })?;
            }
        }
        io.work(1)?;
        temporary.file.sync_all().map_err(|error| {
            RunnerError::Output(output_io(&temporary_path.to_string_lossy(), error))
        })?;
        io.metadata()?;
        let parent_dir = &parent
            .chain
            .last()
            .ok_or(AppFailure::InvalidCapabilities)?
            .file;
        let current = os::snapshot(parent_dir)
            .map_err(|error| RunnerError::Output(output_io(path, error)))?;
        if current.identity != parent.identity {
            return Err(RunnerError::Output(OutputError::Changed(path.clone())));
        }
        if inspect(&output, &parent, io)?
            .map_err(RunnerError::Output)?
            .is_some()
        {
            return Err(RunnerError::Output(OutputError::AlreadyExists(
                path.clone(),
            )));
        }
        io.metadata()?;
        io.meter.control.authorize_publication()?;
        let physical = parent.path.join(
            output
                .path
                .file_name()
                .ok_or(AppFailure::InvalidCapabilities)?,
        );
        match os::publish(parent_dir, &temporary_path, temp_identity, &physical) {
            Ok(()) => {
                published = true;
                io.meter.control.mark_published()?;
                Ok(())
            }
            Err(error) => {
                io.meter.control.mark_failed()?;
                Err(RunnerError::Output(output_io(path, error)))
            }
        }
    })();
    if result.is_err() && !published {
        let _ = io.meter.control.checkpoint();
        io.meter.usage.work = io.meter.usage.work.saturating_add(1);
        io.meter.usage.metadata_ops = io.meter.usage.metadata_ops.saturating_add(1);
        if let Err(error) = os::discard(&temporary_path, temp_identity) {
            io.meter.usage.cleanup_failures = io.meter.usage.cleanup_failures.saturating_add(1);
            return Err(RunnerError::Cleanup {
                original: Box::new(result.err().unwrap()),
                temporary: temporary_path.to_string_lossy().into(),
                code: error.raw_os_error(),
                publication: io.meter.control.state(),
                usage: io.meter.usage,
            });
        }
    }
    if published {
        state.receipt = None;
    }
    result
}

#[cfg(test)]
mod unix_path_tests {
    use super::*;

    #[test]
    fn unix_path_normalization_handles_relative_dot_dot_and_rejects_escapes() {
        let loc = normalize_unix_location("/Users/dev/project", "sub/./a/../report.txt").unwrap();
        assert_eq!(loc.path, PathBuf::from("/Users/dev/project/sub/report.txt"));

        let abs = normalize_unix_location("", "/opt/qi/artifact.qib").unwrap();
        assert_eq!(abs.path, PathBuf::from("/opt/qi/artifact.qib"));

        assert!(normalize_unix_location("/Users/dev", "../../../etc/passwd").is_err());
        assert!(normalize_unix_location("", "relative/without/base").is_err());
        assert!(normalize_unix_location("/Users/dev", "bad\0name").is_err());
        assert!(normalize_unix_location("/Users/dev", "bad\nline").is_err());
        assert!(normalize_unix_location("/Users/dev", &"a".repeat(256)).is_err());
    }
}
