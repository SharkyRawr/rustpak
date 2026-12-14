//! Rustpak - A library for reading and writing `GoldSrc` .pak archive files
//!
//! This library provides functionality to work with .pak files used by
//! Quake, Half-Life, and other `GoldSrc` engine games. The .pak format
//! is a simple archive format containing a header, a file table, and file data.
//!
//! # Basic Usage
//!
//! ```no_run
//! use rustpak::Pak;
//!
//! // Load an existing pak file
//! let mut pak = Pak::from_file("data.pak".to_string()).unwrap();
//!
//! // List all files
//! for file in &pak.files {
//!     println!("{} - {} bytes", file.name, file.size);
//! }
//!
//! // Save modifications
//! pak.save("data_modified.pak".to_string()).unwrap();
//! ```

use std::{
    collections::HashSet,
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{self, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn pak_error(msg: &str) -> Box<dyn Error> {
    Box::new(PakFileError {
        msg: msg.to_string(),
    })
}

fn validate_entry_name(name: &str) -> Result<(), PakFileError> {
    if name.is_empty() {
        return Err(PakFileError {
            msg: "File name is empty".to_string(),
        });
    }
    if name.len() > 55 {
        return Err(PakFileError {
            msg: "File name exceeds 55 bytes".to_string(),
        });
    }
    if name.as_bytes().contains(&0) {
        return Err(PakFileError {
            msg: "File name contains a null byte".to_string(),
        });
    }
    Ok(())
}

fn parse_entry_record(header_buf: &[u8]) -> Result<(String, u32, u32), Box<dyn Error>> {
    if header_buf.len() < 64 {
        return Err(pak_error("Buffer too short for file entry"));
    }
    let namebuf = &header_buf[0..56];
    let nul_range_end = namebuf
        .iter()
        .position(|&c| c == b'\0')
        .unwrap_or(namebuf.len());
    let offset = u32::from_le_bytes([
        header_buf[56],
        header_buf[57],
        header_buf[58],
        header_buf[59],
    ]);
    let size = u32::from_le_bytes([
        header_buf[60],
        header_buf[61],
        header_buf[62],
        header_buf[63],
    ]);
    let name = String::from_utf8(namebuf[..nul_range_end].to_vec())?
        .trim()
        .to_string();
    validate_entry_name(&name)?;
    Ok((name, offset, size))
}

/// Header structure for .pak archive files
///
/// The header is always 12 bytes and contains magic identifier,
/// offset to the file table, and size of the file table.
#[derive(Debug)]
pub struct PakHeader {
    /// Should be "PACK" (not null-terminated).
    pub id: String,
    /// Index to the beginning of the file table.
    pub offset: u32,
    /// Size of the file table.
    pub size: u32,
}

impl Default for PakHeader {
    fn default() -> Self {
        Self::new()
    }
}

impl PakHeader {
    /// Creates a new `PakHeader` with default values
    ///
    /// Returns a header with "PACK" magic and zeroed offset/size.
    #[must_use]
    pub fn new() -> PakHeader {
        PakHeader {
            id: "PACK".to_string(),
            offset: 0,
            size: 0,
        }
    }

    /// Parses a `PakHeader` from a byte slice
    ///
    /// # Arguments
    ///
    /// * `buf` - A byte slice containing at least 12 bytes of header data
    ///
    /// # Errors
    ///
    /// Returns an error if the buffer is too short or contains invalid UTF-8 for the magic bytes
    #[must_use = "the result should be used, as it may contain parsing errors"]
    pub fn from_u8(buf: &[u8]) -> Result<PakHeader, Box<dyn Error>> {
        if buf.len() < 12 {
            return Err(pak_error("Buffer too short for header"));
        }
        Ok(PakHeader {
            id: String::from_utf8(buf[0..4].to_vec())?,
            offset: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
            size: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
        })
    }

    /// Writes the header to a writer
    ///
    /// # Arguments
    ///
    /// * `writer` - Any type implementing `std::io::Write`
    ///
    /// # Errors
    ///
    /// Returns an error if the magic is not 4 bytes or writing to the writer fails
    pub fn write_to<W: io::Write>(&self, mut writer: W) -> Result<(), Box<dyn Error>> {
        if self.id.len() != 4 {
            return Err(pak_error("Header magic must be exactly 4 bytes"));
        }
        writer.write_all(self.id.as_bytes())?;
        writer.write_all(&self.offset.to_le_bytes())?;
        writer.write_all(&self.size.to_le_bytes())?;
        Ok(())
    }
}

/// Represents a single file entry within a .pak archive
///
/// Each file entry consists of metadata (name, offset, size) and the
/// actual file data. Entries in the file table are always 64 bytes,
/// with the name padded to 56 bytes with null terminators.
#[derive(Debug)]
pub struct PakFileEntry {
    /// 56 byte null-terminated string including path.
    /// Example: "maps/e1m1.bsp"
    pub name: String,
    /// The offset from the beginning of the pak file to this file's contents
    pub offset: u32,
    /// The size of this file in bytes
    pub size: u32,
    /// The raw file data
    data: Vec<u8>,
}

impl PakFileEntry {
    /// Parses a `PakFileEntry` from header buffer and full file data
    ///
    /// # Arguments
    ///
    /// * `header_buf` - 64 bytes containing the file entry metadata
    /// * `file_buf` - Full .pak file data to extract file contents from
    ///
    /// # Errors
    ///
    /// Returns an error if buffer sizes are insufficient or data is out of bounds
    #[must_use = "the result should be used, as it may contain parsing errors"]
    pub fn from_u8(header_buf: &[u8], file_buf: &[u8]) -> Result<PakFileEntry, Box<dyn Error>> {
        let (name, offset, size) = parse_entry_record(header_buf)?;
        let start = offset as usize;
        let end = start
            .checked_add(size as usize)
            .ok_or_else(|| pak_error("File range overflows"))?;
        let data = file_buf
            .get(start..end)
            .ok_or_else(|| pak_error("File data is out of bounds"))?
            .to_vec();

        Ok(PakFileEntry {
            name,
            offset,
            size,
            data,
        })
    }

    /// Extracts this file's contents to disk
    ///
    /// # Arguments
    ///
    /// * `path` - Destination path for the extracted file
    /// * `with_full_path` - If true, writes to `path` and creates parent directories,
    ///   rejecting paths with `..`, root, or drive-prefix components;
    ///   if false, only uses the filename in the current directory
    ///
    /// # Errors
    ///
    /// Returns an error if the path escapes the current directory, traverses
    /// a symbolic link, or file operations fail
    pub fn save_to(&self, path: &str, with_full_path: bool) -> Result<String, std::io::Error> {
        let path = Path::new(path);
        let dest = if with_full_path {
            if path.as_os_str().is_empty()
                || path.is_absolute()
                || path.components().any(|component| {
                    matches!(
                        component,
                        path::Component::ParentDir
                            | path::Component::RootDir
                            | path::Component::Prefix(_)
                    )
                })
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Path escapes target directory",
                ));
            }
            path.to_path_buf()
        } else {
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "Path has no valid filename",
                    )
                })?;
            PathBuf::from(file_name)
        };

        ensure_no_symlink_components(&dest)?;
        if with_full_path {
            if let Some(parent) = dest.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
        }
        write_bytes_atomic(&dest, &self.data)?;
        dest.to_str().map(ToString::to_string).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Path contains invalid UTF-8 characters",
            )
        })
    }

    /// Returns a reference to the file's raw data
    #[must_use]
    pub fn get_data(&self) -> &Vec<u8> {
        &self.data
    }

    /// Creates a new `PakFileEntry` with the given parameters
    ///
    /// # Arguments
    ///
    /// * `name` - The file name/path (must be at most 55 bytes)
    /// * `offset` - Byte offset within the .pak file where data will be stored;
    ///   recalculated when added to a `Pak`
    /// * `data` - The actual file contents
    ///
    /// # Panics
    ///
    /// Panics if the data size exceeds `u32::MAX`
    #[must_use]
    pub fn new(name: String, offset: u32, data: &[u8]) -> PakFileEntry {
        PakFileEntry {
            name,
            offset,
            size: u32::try_from(data.len()).expect("file size exceeds u32::MAX"),
            data: data.to_vec(),
        }
    }

    fn from_vec(name: String, offset: u32, data: Vec<u8>) -> Result<PakFileEntry, Box<dyn Error>> {
        let size =
            u32::try_from(data.len()).map_err(|_| pak_error("File size exceeds u32::MAX"))?;
        Ok(PakFileEntry {
            name,
            offset,
            size,
            data,
        })
    }

    /// Writes the file entry metadata (64 bytes) to a writer
    ///
    /// The name is padded with null bytes to 56 bytes, followed by
    /// offset (4 bytes) and size (4 bytes).
    ///
    /// # Arguments
    ///
    /// * `writer` - Any type implementing `std::io::Write`
    ///
    /// # Errors
    ///
    /// Returns an error if the name is too long, contains a null byte, or writing fails
    pub fn write_to<W: io::Write>(&self, mut writer: W) -> Result<(), Box<dyn Error>> {
        validate_entry_name(&self.name)?;
        let mut buf = self.name.as_bytes().to_vec();
        buf.resize(56, 0);
        writer.write_all(&buf)?;
        writer.write_all(&self.offset.to_le_bytes())?;
        writer.write_all(&self.size.to_le_bytes())?;

        Ok(())
    }
}

/// Represents a complete .pak archive file
///
/// Contains the archive header and collection of file entries.
/// Provides methods for reading, writing, and manipulating archives.
#[derive(Debug)]
pub struct Pak {
    /// Path to the .pak file on disk (if loaded from file)
    pub pak_path: String,
    /// Archive header containing PACK magic, offset, and size
    pub header: PakHeader,
    /// All files contained in the archive
    pub files: Vec<PakFileEntry>,
}

impl Default for Pak {
    fn default() -> Self {
        Self::new()
    }
}

impl Pak {
    /// Creates a new empty Pak archive
    ///
    /// Returns a Pak with an empty path, a header pointing to the directory at
    /// byte 12 with size zero, and no files.
    #[must_use]
    pub fn new() -> Pak {
        Pak {
            pak_path: String::new(),
            header: PakHeader {
                offset: 12,
                ..PakHeader::new()
            },
            files: Vec::new(),
        }
    }

    /// Loads a .pak archive from disk
    ///
    /// # Arguments
    ///
    /// * `path` - Path to the .pak file to load
    ///
    /// # Errors
    ///
    /// Returns an error if the file doesn't exist, can't be read,
    /// or has an invalid format
    pub fn from_file(path: String) -> Result<Pak, Box<dyn Error>> {
        let mut file = File::open(&path)?;
        let file_len = file.metadata()?.len();
        let mut header_buf = [0u8; 12];
        if let Err(e) = file.read_exact(&mut header_buf) {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                return Err(pak_error("Buffer too short for header"));
            }
            return Err(Box::new(e));
        }
        let pakheader = PakHeader::from_u8(&header_buf)?;
        if pakheader.id != "PACK" {
            return Err(pak_error("Invalid pak magic"));
        }
        if pakheader.size % 64 != 0 {
            return Err(pak_error("Directory size is not a multiple of 64"));
        }

        let start = u64::from(pakheader.offset);
        let end = start
            .checked_add(u64::from(pakheader.size))
            .ok_or_else(|| pak_error("Directory range overflows"))?;
        if end > file_len {
            return Err(pak_error("Directory is out of bounds"));
        }
        let directory_len =
            usize::try_from(pakheader.size).map_err(|_| pak_error("Directory size too large"))?;
        let mut directory = vec![0u8; directory_len];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut directory)?;

        let mut records = Vec::new();
        let mut names = HashSet::new();
        let mut ranges = Vec::new();
        for entry_buf in directory.chunks_exact(64) {
            let (name, offset, size) = parse_entry_record(entry_buf)?;
            if !names.insert(name.clone()) {
                return Err(pak_error("Duplicate file name in directory"));
            }
            let data_start = u64::from(offset);
            let data_end = data_start
                .checked_add(u64::from(size))
                .ok_or_else(|| pak_error("File range overflows"))?;
            if data_end > file_len {
                return Err(pak_error("File data is out of bounds"));
            }
            if size > 0 {
                ranges.push((data_start, data_end));
            }
            records.push((name, offset, size));
        }
        ranges.sort_unstable();
        for pair in ranges.windows(2) {
            if pair[0].1 > pair[1].0 {
                return Err(pak_error("Overlapping file data ranges"));
            }
        }

        let mut pakfiles: Vec<PakFileEntry> = Vec::with_capacity(records.len());
        for (name, offset, size) in records {
            let data_len = usize::try_from(size)
                .map_err(|_| pak_error("File size exceeds addressable memory"))?;
            let mut data = vec![0u8; data_len];
            file.seek(SeekFrom::Start(u64::from(offset)))?;
            file.read_exact(&mut data)?;
            pakfiles.push(PakFileEntry {
                name,
                offset,
                size,
                data,
            });
        }

        Ok(Pak {
            pak_path: path,
            header: pakheader,
            files: pakfiles,
        })
    }

    /// Recomputes the canonical layout: directory at byte 12, payloads after it.
    fn sync_layout(&mut self) -> Result<(), Box<dyn Error>> {
        let dir_size = self
            .files
            .len()
            .checked_mul(64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| pak_error("Directory size exceeds u32::MAX"))?;
        let mut next = 12u32
            .checked_add(dir_size)
            .ok_or_else(|| pak_error("Archive layout exceeds u32::MAX"))?;
        let mut offsets = Vec::with_capacity(self.files.len());
        for file in &self.files {
            let data_len = u32::try_from(file.data.len())
                .map_err(|_| pak_error("File size exceeds u32::MAX"))?;
            if data_len != file.size {
                return Err(pak_error("File size does not match data length"));
            }
            offsets.push(next);
            next = next
                .checked_add(file.size)
                .ok_or_else(|| pak_error("Archive layout exceeds u32::MAX"))?;
        }

        self.header.offset = 12;
        self.header.size = dir_size;
        for (file, offset) in self.files.iter_mut().zip(offsets) {
            file.offset = offset;
        }
        Ok(())
    }

    /// Adds a file entry to the archive
    ///
    /// # Arguments
    ///
    /// * `file` - The `PakFileEntry` to add
    ///
    /// # Errors
    ///
    /// Returns an error if the name is invalid, a file with the same name
    /// already exists, or the archive layout overflows `u32`
    pub fn add_file(&mut self, file: PakFileEntry) -> Result<&mut Pak, Box<dyn Error>> {
        validate_entry_name(&file.name)?;
        if self.files.iter().any(|f| f.name.eq(&file.name)) {
            Err(Box::new(PakFileError {
                msg: "File already exists".to_string(),
            }))
        } else {
            self.files.push(file);
            if let Err(e) = self.sync_layout() {
                self.files.pop();
                return Err(e);
            }
            Ok(self)
        }
    }

    /// Removes a file from the archive by name
    ///
    /// # Arguments
    ///
    /// * `filename` - Name of the file to remove
    ///
    /// # Errors
    ///
    /// Returns an error if the file is not found or the archive layout overflows `u32`
    pub fn remove_file(&mut self, filename: &str) -> Result<(), Box<dyn Error>> {
        if let Some(p) = self.files.iter().position(|p| p.name.eq(&filename)) {
            self.files.remove(p);
            self.sync_layout()?;
            Ok(())
        } else {
            Err(Box::new(PakFileError {
                msg: "file entry not found".to_string(),
            }))
        }
    }

    /// Saves the archive to a file
    ///
    /// Repacks files contiguously after the directory and writes to a
    /// temporary file in the same directory before replacing `filename`.
    /// Existing destination permissions are preserved.
    ///
    /// # Arguments
    ///
    /// * `filename` - Path where the .pak file should be saved
    ///
    /// # Errors
    ///
    /// Returns an error if the layout overflows `u32`, an entry is invalid,
    /// or file creation, writing, or replacement fails
    pub fn save(&mut self, filename: String) -> Result<(), Box<dyn Error>> {
        self.sync_layout()?;

        let path = PathBuf::from(filename);
        let (temp_path, mut file) = create_temp_file(&path)?;
        let write_result = (|| -> Result<(), Box<dyn Error>> {
            self.header.write_to(&mut file)?;
            for entry in &self.files {
                entry.write_to(&mut file)?;
            }
            for entry in &self.files {
                file.seek(SeekFrom::Start(u64::from(entry.offset)))?;
                file.write_all(entry.get_data())?;
            }
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        drop(file);
        if let Err(e) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(e);
        }
        if let Err(e) = copy_existing_permissions(&path, &temp_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(Box::new(e));
        }
        if let Err(e) = fs::rename(&temp_path, &path) {
            let _ = fs::remove_file(&temp_path);
            return Err(Box::new(e));
        }
        Ok(())
    }

    /// Appends a file from disk to the archive
    ///
    /// Reads a file from disk and adds it to the archive with the
    /// path specified in `pakfilepath`.
    ///
    /// # Arguments
    ///
    /// * `infilepath` - Path to the file on disk to read
    /// * `pakfilepath` - Path/name to store within the .pak archive
    ///
    /// # Errors
    ///
    /// Returns an error if the input file doesn't exist or can't be read,
    /// exceeds `u32::MAX` bytes, has an invalid name, or a file with that
    /// name already exists in the archive
    pub fn append_file(
        &mut self,
        infilepath: String,
        pakfilepath: &str,
    ) -> Result<(), Box<dyn Error>> {
        let infile_path = PathBuf::from(infilepath);
        let data = match fs::read(&infile_path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(Box::new(PakFileError {
                    msg: "File does not exist!".to_string(),
                }));
            }
            Err(e) => return Err(Box::new(e)),
        };

        let fe = PakFileEntry::from_vec(pakfilepath.to_string(), 0, data)?;
        self.add_file(fe)?;
        Ok(())
    }
}

// shortcut: symlink checks are racy, use openat/O_NOFOLLOW if extracting untrusted archives concurrently
fn ensure_no_symlink_components(path: &Path) -> io::Result<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Path traverses a symbolic link",
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn copy_existing_permissions(destination: &Path, temp: &Path) -> io::Result<()> {
    match fs::metadata(destination) {
        Ok(metadata) => fs::set_permissions(temp, metadata.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn write_bytes_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let (temp_path, mut file) = create_temp_file(path)?;
    let write_result = file.write_all(data).and_then(|()| file.flush());
    drop(file);
    if let Err(e) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(e);
    }
    if let Err(e) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(e);
    }
    Ok(())
}

fn create_temp_file(path: &Path) -> io::Result<(PathBuf, File)> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Path has no filename"))?;
    for _ in 0..100 {
        let candidate = parent.join(format!(
            ".{}.{}.{}.tmp",
            file_name.to_string_lossy(),
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Could not create temporary file",
    ))
}

impl std::fmt::Display for Pak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "<Pak structure from file {} with {} files>",
            self.pak_path,
            self.files.len()
        )
    }
}

/// Error type for .pak file operations
///
/// Used to report errors during file loading, saving, and manipulation.
#[derive(Debug, Clone)]
pub struct PakFileError {
    /// Error message describing what went wrong
    pub msg: String,
}

impl std::fmt::Display for PakFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.msg)
    }
}

impl Error for PakFileError {}
