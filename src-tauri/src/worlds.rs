use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::Engine;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::downloader::safe_join_rel;
use crate::error::{AppResult, LauncherError};
use crate::pack_io::detect_image_mime;
use crate::storage::Storage;

const MAX_LEVEL_DAT_UNCOMPRESSED: usize = 32 * 1024 * 1024;
const MAX_NBT_DEPTH: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldInfo {
    pub folder_name: String,
    pub display_name: String,
    pub game_mode: String,
    pub last_played: Option<i64>,
    pub size_bytes: u64,
    pub icon_data_url: Option<String>,
    pub datapack_count: usize,
    pub hardcore: bool,
    pub mc_version: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct LevelDatMeta {
    level_name: Option<String>,
    game_type: Option<i32>,
    last_played: Option<i64>,
    hardcore: bool,
    mc_version: Option<String>,
}

fn game_mode_name(game_type: Option<i32>) -> String {
    match game_type {
        Some(0) => "Survival".to_string(),
        Some(1) => "Creative".to_string(),
        Some(2) => "Adventure".to_string(),
        Some(3) => "Spectator".to_string(),
        _ => "Unknown".to_string(),
    }
}

/// Validates that `folder_name` is a single safe world directory name (no path traversal or separators).
fn validate_world_folder_name(saves_dir: &Path, folder_name: &str) -> AppResult<PathBuf> {
    let trimmed = folder_name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err(LauncherError::Validation(format!(
            "Invalid world folder name: {folder_name}"
        )));
    }
    let joined = safe_join_rel(saves_dir, trimmed)?;
    if joined.parent() != Some(saves_dir) {
        return Err(LauncherError::Validation(format!(
            "World path escapes saves directory: {folder_name}"
        )));
    }
    Ok(joined)
}

/// Decompresses an RFC 1952 single-member gzip buffer using the `zip` crate's DEFLATE decoder.
/// If the input does not begin with gzip magic bytes (`1F 8B`), returns it as-is (uncompressed NBT).
fn gunzip_bytes(data: &[u8]) -> AppResult<Vec<u8>> {
    if data.len() < 2 || data[0] != 0x1f || data[1] != 0x8b {
        return Ok(data.to_vec());
    }
    if data.len() < 18 {
        return Err(LauncherError::Validation(
            "Truncated gzip stream in level.dat".into(),
        ));
    }
    if data[2] != 8 {
        return Err(LauncherError::Validation(format!(
            "Unsupported gzip compression method: {}",
            data[2]
        )));
    }

    let flags = data[3];
    let mut pos = 10usize;
    let trailer_start = data.len() - 8;

    // FEXTRA
    if (flags & 0x04) != 0 {
        if pos + 2 > trailer_start {
            return Err(LauncherError::Validation("Invalid gzip FEXTRA header".into()));
        }
        let xlen = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        pos = pos
            .checked_add(2 + xlen)
            .ok_or_else(|| LauncherError::Validation("Gzip FEXTRA overflow".into()))?;
    }
    // FNAME
    if (flags & 0x08) != 0 {
        while pos < trailer_start && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    // FCOMMENT
    if (flags & 0x10) != 0 {
        while pos < trailer_start && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    // FHCRC
    if (flags & 0x02) != 0 {
        pos += 2;
    }

    if pos > trailer_start {
        return Err(LauncherError::Validation(
            "Corrupt gzip header in level.dat".into(),
        ));
    }

    let deflate_stream = &data[pos..trailer_start];
    let crc32 = u32::from_le_bytes([
        data[trailer_start],
        data[trailer_start + 1],
        data[trailer_start + 2],
        data[trailer_start + 3],
    ]);
    let isize_val = u32::from_le_bytes([
        data[trailer_start + 4],
        data[trailer_start + 5],
        data[trailer_start + 6],
        data[trailer_start + 7],
    ]);
    if (isize_val as usize) > MAX_LEVEL_DAT_UNCOMPRESSED {
        return Err(LauncherError::Validation(
            "level.dat uncompressed size exceeds safety limit".into(),
        ));
    }

    // Wrap raw DEFLATE stream + CRC32 + ISIZE in a minimal single-entry ZIP in memory.
    let comp_len = u32::try_from(deflate_stream.len())
        .map_err(|_| LauncherError::Validation("Compressed level.dat too large".into()))?;
    let entry_name = b"d";
    let name_len = entry_name.len() as u16;
    let cd_offset = 30u32 + entry_name.len() as u32 + comp_len;
    let cd_size = 46u32 + entry_name.len() as u32;

    let mut zip_buf = Vec::with_capacity(
        30 + entry_name.len() + deflate_stream.len() + 46 + entry_name.len() + 22,
    );
    // Local file header
    zip_buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    zip_buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // flags
    zip_buf.extend_from_slice(&8u16.to_le_bytes()); // DEFLATE
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
    zip_buf.extend_from_slice(&crc32.to_le_bytes());
    zip_buf.extend_from_slice(&comp_len.to_le_bytes());
    zip_buf.extend_from_slice(&isize_val.to_le_bytes());
    zip_buf.extend_from_slice(&name_len.to_le_bytes());
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
    zip_buf.extend_from_slice(entry_name);
    zip_buf.extend_from_slice(deflate_stream);

    // Central directory header
    zip_buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    zip_buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
    zip_buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // flags
    zip_buf.extend_from_slice(&8u16.to_le_bytes()); // DEFLATE
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // mod date
    zip_buf.extend_from_slice(&crc32.to_le_bytes());
    zip_buf.extend_from_slice(&comp_len.to_le_bytes());
    zip_buf.extend_from_slice(&isize_val.to_le_bytes());
    zip_buf.extend_from_slice(&name_len.to_le_bytes());
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // disk start
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    zip_buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    zip_buf.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    zip_buf.extend_from_slice(entry_name);

    // End of central directory
    zip_buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // cd disk
    zip_buf.extend_from_slice(&1u16.to_le_bytes()); // entries on disk
    zip_buf.extend_from_slice(&1u16.to_le_bytes()); // total entries
    zip_buf.extend_from_slice(&cd_size.to_le_bytes());
    zip_buf.extend_from_slice(&cd_offset.to_le_bytes());
    zip_buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

    let mut archive = ZipArchive::new(Cursor::new(zip_buf))?;
    let entry = archive.by_index(0)?;
    let mut out = Vec::with_capacity((isize_val as usize).min(1024 * 1024));
    entry
        .take((MAX_LEVEL_DAT_UNCOMPRESSED + 1) as u64)
        .read_to_end(&mut out)?;
    if out.len() > MAX_LEVEL_DAT_UNCOMPRESSED {
        return Err(LauncherError::Validation(
            "Decompressed level.dat exceeded size limit".into(),
        ));
    }
    Ok(out)
}

// =========================================================
// Minimal Safe Big-Endian Java NBT Reader for level.dat
// =========================================================

struct NbtReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> NbtReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        if end > self.data.len() {
            return None;
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        self.read_bytes(1).map(|b| b[0])
    }

    fn read_i8(&mut self) -> Option<i8> {
        self.read_u8().map(|b| b as i8)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let b = self.read_bytes(2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i32(&mut self) -> Option<i32> {
        let b = self.read_bytes(4)?;
        Some(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i64(&mut self) -> Option<i64> {
        let b = self.read_bytes(8)?;
        Some(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_string(&mut self) -> Option<String> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_bytes(len)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn skip_payload(&mut self, tag_type: u8, depth: usize) -> Option<()> {
        if depth > MAX_NBT_DEPTH {
            return None;
        }
        match tag_type {
            0 => Some(()),
            1 => self.read_bytes(1).map(|_| ()),
            2 => self.read_bytes(2).map(|_| ()),
            3 | 5 => self.read_bytes(4).map(|_| ()),
            4 | 6 => self.read_bytes(8).map(|_| ()),
            7 => {
                let len = self.read_i32()?;
                if len < 0 {
                    return None;
                }
                self.read_bytes(len as usize).map(|_| ())
            }
            8 => {
                let len = self.read_u16()? as usize;
                self.read_bytes(len).map(|_| ())
            }
            9 => {
                let elem_type = self.read_u8()?;
                let len = self.read_i32()?;
                if len < 0 {
                    return None;
                }
                for _ in 0..(len as usize) {
                    self.skip_payload(elem_type, depth + 1)?;
                }
                Some(())
            }
            10 => {
                loop {
                    let child_type = self.read_u8()?;
                    if child_type == 0 {
                        break;
                    }
                    let name_len = self.read_u16()? as usize;
                    self.read_bytes(name_len)?;
                    self.skip_payload(child_type, depth + 1)?;
                }
                Some(())
            }
            11 => {
                let len = self.read_i32()?;
                if len < 0 {
                    return None;
                }
                let byte_len = (len as usize).checked_mul(4)?;
                self.read_bytes(byte_len).map(|_| ())
            }
            12 => {
                let len = self.read_i32()?;
                if len < 0 {
                    return None;
                }
                let byte_len = (len as usize).checked_mul(8)?;
                self.read_bytes(byte_len).map(|_| ())
            }
            _ => None,
        }
    }

    fn parse_version_compound(&mut self, depth: usize) -> Option<Option<String>> {
        if depth > MAX_NBT_DEPTH {
            return None;
        }
        let mut version_name: Option<String> = None;
        loop {
            let tag = self.read_u8()?;
            if tag == 0 {
                break;
            }
            let name = self.read_string()?;
            if tag == 8 && name == "Name" {
                let val = self.read_string()?;
                let trimmed = val.trim().to_string();
                if !trimmed.is_empty() {
                    version_name = Some(trimmed);
                }
            } else {
                self.skip_payload(tag, depth + 1)?;
            }
        }
        Some(version_name)
    }

    fn parse_data_compound(&mut self, depth: usize) -> Option<LevelDatMeta> {
        if depth > MAX_NBT_DEPTH {
            return None;
        }
        let mut meta = LevelDatMeta::default();
        loop {
            let tag = self.read_u8()?;
            if tag == 0 {
                break;
            }
            let name = self.read_string()?;
            match (tag, name.as_str()) {
                (8, "LevelName") => {
                    let val = self.read_string()?;
                    let trimmed = val.trim().to_string();
                    if !trimmed.is_empty() {
                        meta.level_name = Some(trimmed);
                    }
                }
                (3, "GameType") => {
                    meta.game_type = Some(self.read_i32()?);
                }
                (4, "LastPlayed") => {
                    let ts = self.read_i64()?;
                    if ts > 0 {
                        meta.last_played = Some(ts);
                    }
                }
                (1, "hardcore") => {
                    meta.hardcore = self.read_i8()? != 0;
                }
                (10, "Version") => {
                    meta.mc_version = self.parse_version_compound(depth + 1)?;
                }
                _ => {
                    self.skip_payload(tag, depth + 1)?;
                }
            }
        }
        Some(meta)
    }

    fn parse_root_level_dat(&mut self) -> Option<LevelDatMeta> {
        let root_tag = self.read_u8()?;
        if root_tag != 10 {
            return None;
        }
        let _root_name = self.read_string()?;
        loop {
            let tag = self.read_u8()?;
            if tag == 0 {
                break;
            }
            let name = self.read_string()?;
            if tag == 10 && name == "Data" {
                return self.parse_data_compound(1);
            } else {
                self.skip_payload(tag, 1)?;
            }
        }
        None
    }
}

fn parse_level_dat_bytes(raw_bytes: &[u8]) -> AppResult<LevelDatMeta> {
    let nbt_bytes = gunzip_bytes(raw_bytes)?;
    let mut reader = NbtReader::new(&nbt_bytes);
    reader
        .parse_root_level_dat()
        .ok_or_else(|| LauncherError::Validation("Invalid or unsupported level.dat NBT".into()))
}

fn dir_size_bounded(dir: &Path, depth: usize) -> u64 {
    if depth > 12 {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                total = total.saturating_add(dir_size_bounded(&p, depth + 1));
            } else if ft.is_file() {
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    total
}

fn count_world_datapacks(world_dir: &Path) -> usize {
    let dp_dir = world_dir.join("datapacks");
    let Ok(rd) = std::fs::read_dir(dp_dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            count += 1;
        } else if p.is_file() {
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".zip"))
            {
                count += 1;
            }
        }
    }
    count
}

fn read_world_icon_data_url(world_dir: &Path) -> Option<String> {
    let icon_path = world_dir.join("icon.png");
    if !icon_path.is_file() {
        return None;
    }
    let bytes = std::fs::read(&icon_path).ok()?;
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mime = detect_image_mime(&bytes, None);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

fn file_mtime_ms(path: &Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let dur = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(dur.as_millis()).ok()
}

/// Lists all valid Minecraft worlds in `<instance_dir>/saves/*` containing a `level.dat`.
pub fn list_instance_worlds(storage: &Storage, instance_id: &str) -> AppResult<Vec<WorldInfo>> {
    list_instance_worlds_with_options(storage, instance_id, true)
}

/// Lists valid worlds, optionally skipping recursive world directory size calculation on hot paths.
pub fn list_instance_worlds_with_options(
    storage: &Storage,
    instance_id: &str,
    include_size: bool,
) -> AppResult<Vec<WorldInfo>> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let saves_dir = Path::new(&inst.dir_path).join("saves");
    if !saves_dir.is_dir() {
        return Ok(vec![]);
    }

    let mut worlds = Vec::new();
    for entry in std::fs::read_dir(&saves_dir)? {
        let entry = entry?;
        let world_dir = entry.path();
        if !world_dir.is_dir() {
            continue;
        }
        let level_dat = world_dir.join("level.dat");
        if !level_dat.is_file() {
            continue;
        }

        let folder_name = entry.file_name().to_string_lossy().to_string();
        let meta = std::fs::read(&level_dat)
            .ok()
            .and_then(|bytes| parse_level_dat_bytes(&bytes).ok())
            .unwrap_or_default();

        let display_name = meta
            .level_name
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| folder_name.clone());
        let last_played = meta.last_played.or_else(|| file_mtime_ms(&level_dat));

        worlds.push(WorldInfo {
            folder_name,
            display_name,
            game_mode: game_mode_name(meta.game_type),
            last_played,
            size_bytes: if include_size {
                dir_size_bounded(&world_dir, 0)
            } else {
                0
            },
            icon_data_url: read_world_icon_data_url(&world_dir),
            datapack_count: count_world_datapacks(&world_dir),
            hardcore: meta.hardcore,
            mc_version: meta.mc_version,
        });
    }

    worlds.sort_by(|a, b| {
        b.last_played
            .cmp(&a.last_played)
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
    });
    Ok(worlds)
}

/// Fast O(N) readdir count of `.jar`/`.jar.disabled` mods and `level.dat` worlds (zero hashing/ZIP parsing).
pub fn get_instance_quick_counts(storage: &Storage, instance_id: &str) -> AppResult<(usize, usize)> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let inst_dir = Path::new(&inst.dir_path);

    let mods_dir = inst_dir.join("mods");
    let mod_count = if mods_dir.is_dir() {
        std::fs::read_dir(&mods_dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|entry| {
                        let p = entry.path();
                        p.is_file()
                            && entry
                                .file_name()
                                .to_str()
                                .is_some_and(|n| {
                                    let lower = n.to_ascii_lowercase();
                                    lower.ends_with(".jar") || lower.ends_with(".jar.disabled")
                                })
                    })
                    .count()
            })
            .unwrap_or(0)
    } else {
        0
    };

    let saves_dir = inst_dir.join("saves");
    let world_count = if saves_dir.is_dir() {
        std::fs::read_dir(&saves_dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|entry| {
                        let p = entry.path();
                        p.is_dir() && p.join("level.dat").is_file()
                    })
                    .count()
            })
            .unwrap_or(0)
    } else {
        0
    };

    Ok((mod_count, world_count))
}

/// Safely deletes a world folder inside `<instance_dir>/saves/`.
pub fn delete_instance_world(
    storage: &Storage,
    instance_id: &str,
    folder_name: &str,
) -> AppResult<()> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let saves_dir = Path::new(&inst.dir_path).join("saves");
    let target = validate_world_folder_name(&saves_dir, folder_name)?;
    if !target.is_dir() {
        return Err(LauncherError::NotFound(format!(
            "World '{folder_name}' not found"
        )));
    }
    std::fs::remove_dir_all(&target)?;
    Ok(())
}

fn sanitize_backup_stem(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "world".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn add_world_dir_to_zip(
    zip: &mut ZipWriter<std::fs::File>,
    src_dir: &Path,
    zip_prefix: &str,
    opts: SimpleFileOptions,
    depth: usize,
) -> AppResult<()> {
    if depth > 16 || !src_dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if zip_prefix.is_empty() {
            name.clone()
        } else {
            format!("{zip_prefix}/{name}")
        };
        if path.is_dir() {
            add_world_dir_to_zip(zip, &path, &rel, opts, depth + 1)?;
        } else if path.is_file() {
            // Skip session.lock if it is currently locked by a running Minecraft process
            let bytes = match std::fs::read(&path) {
                Ok(b) => b,
                Err(_) if name.eq_ignore_ascii_case("session.lock") => continue,
                Err(e) => return Err(LauncherError::Io(e)),
            };
            zip.start_file(rel.replace('\\', "/"), opts)?;
            zip.write_all(&bytes)?;
        }
    }
    Ok(())
}

/// Creates a compressed ZIP backup at `<instance_dir>/world-backups/<folder>-<timestamp>.zip`
/// and returns the backup file path.
pub fn backup_instance_world(
    storage: &Storage,
    instance_id: &str,
    folder_name: &str,
) -> AppResult<String> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let inst_dir = Path::new(&inst.dir_path);
    let saves_dir = inst_dir.join("saves");
    let world_dir = validate_world_folder_name(&saves_dir, folder_name)?;
    if !world_dir.is_dir() {
        return Err(LauncherError::NotFound(format!(
            "World '{folder_name}' not found"
        )));
    }

    let backups_dir = inst_dir.join("world-backups");
    std::fs::create_dir_all(&backups_dir)?;

    let stem = sanitize_backup_stem(folder_name);
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let mut zip_path = backups_dir.join(format!("{stem}-{ts}.zip"));
    let mut counter = 1u32;
    while zip_path.exists() {
        zip_path = backups_dir.join(format!("{stem}-{ts}-{counter}.zip"));
        counter += 1;
    }

    let file = std::fs::File::create(&zip_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    add_world_dir_to_zip(&mut zip, &world_dir, folder_name, opts, 0)?;
    zip.finish()?;

    Ok(zip_path.to_string_lossy().to_string())
}

/// Opens a world's directory in the OS file manager.
pub fn open_world_folder(
    storage: &Storage,
    instance_id: &str,
    folder_name: &str,
) -> AppResult<()> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let saves_dir = Path::new(&inst.dir_path).join("saves");
    let world_dir = validate_world_folder_name(&saves_dir, folder_name)?;
    if !world_dir.is_dir() {
        return Err(LauncherError::NotFound(format!(
            "World '{folder_name}' not found"
        )));
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&world_dir)
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&world_dir)
            .spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&world_dir)
            .spawn()?;
    }
    Ok(())
}

fn sanitize_world_dir_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "Downloaded World".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

/// Safely extracts a world ZIP archive (containing `level.dat` at root or inside a wrapper folder)
/// directly into `<instance_dir>/saves/<unique_folder>`.
pub fn install_world_from_zip(
    saves_dir: &Path,
    zip_path: &Path,
    preferred_name: Option<&str>,
) -> AppResult<crate::models::WorldInstallResult> {
    std::fs::create_dir_all(saves_dir)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut level_prefix: Option<String> = None;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let norm = entry.name().replace('\\', "/");
        let trimmed = norm.trim_start_matches('/');
        if trimmed.eq_ignore_ascii_case("level.dat")
            || trimmed.to_ascii_lowercase().ends_with("/level.dat")
        {
            let pref = match trimmed.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/"),
                None => String::new(),
            };
            if level_prefix
                .as_ref()
                .is_none_or(|cur| pref.len() < cur.len())
            {
                level_prefix = Some(pref);
            }
        }
    }

    let prefix = level_prefix.ok_or_else(|| {
        LauncherError::Validation(
            "Archive does not contain a valid Minecraft world (level.dat missing)".into(),
        )
    })?;

    let derived_name = preferred_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            let trimmed = prefix.trim_end_matches('/');
            trimmed
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .map(String::from)
        })
        .or_else(|| {
            zip_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(String::from)
        })
        .unwrap_or_else(|| "World".into());

    let base_folder = sanitize_world_dir_name(&derived_name);
    let mut folder_name = base_folder.clone();
    let mut counter = 2u32;
    while saves_dir.join(&folder_name).exists() {
        folder_name = format!("{base_folder} {counter}");
        counter += 1;
    }

    let target_dir = validate_world_folder_name(saves_dir, &folder_name)?;
    std::fs::create_dir_all(&target_dir)?;

    let mut extracted_files = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let trimmed = norm.trim_start_matches('/');
        let rel = if prefix.is_empty() {
            trimmed
        } else if let Some(rest) = trimmed.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };
        if rel.is_empty() || rel.ends_with('/') {
            continue;
        }
        let dest = safe_join_rel(&target_dir, rel)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_file = std::fs::File::create(&dest)?;
        std::io::copy(&mut entry, &mut out_file)?;
        extracted_files += 1;
    }

    let display_name = std::fs::read(target_dir.join("level.dat"))
        .ok()
        .and_then(|b| parse_level_dat_bytes(&b).ok())
        .and_then(|m| m.level_name)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| folder_name.clone());

    Ok(crate::models::WorldInstallResult {
        folder_name,
        display_name,
        extracted_files,
    })
}

/// Downloads a remote world ZIP (from CurseForge Worlds or direct HTTPS link) and installs it into an instance's `saves/`.
pub async fn download_and_install_world(
    client: &reqwest::Client,
    storage: &Storage,
    instance_id: &str,
    download_urls: &[String],
    preferred_name: Option<&str>,
    sha1: Option<&str>,
    task_id: &str,
    progress: Option<crate::downloader::ProgressCallback>,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> AppResult<crate::models::WorldInstallResult> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    if download_urls.is_empty() {
        return Err(LauncherError::NotFound(
            "No downloadable world archive URL found".into(),
        ));
    }

    let label = preferred_name.unwrap_or("World");
    if let Some(cb) = &progress {
        cb(crate::models::DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Downloading world {label}"),
            completed: 10,
            total: 100,
            current_file: label.to_string(),
            percent: 10.0,
        });
    }

    let tmp_zip = storage
        .meta_root()
        .join(format!("dl-world-{}.zip", crate::auth::new_random_id("w")));
    let mut last_err: Option<LauncherError> = None;
    let mut ok = false;
    for url in download_urls {
        match crate::downloader::download_file_verified_cancellable(
            client,
            url,
            &tmp_zip,
            sha1,
            None,
            None,
            cancel.as_ref(),
        )
        .await
        {
            Ok(()) => {
                ok = true;
                break;
            }
            Err(LauncherError::Cancelled) => {
                let _ = std::fs::remove_file(&tmp_zip);
                return Err(LauncherError::Cancelled);
            }
            Err(e) => last_err = Some(e),
        }
    }
    if !ok {
        let _ = std::fs::remove_file(&tmp_zip);
        return Err(last_err.unwrap_or_else(|| {
            LauncherError::Other("Failed to download world archive".into())
        }));
    }

    if let Some(cb) = &progress {
        cb(crate::models::DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Extracting world {label}"),
            completed: 75,
            total: 100,
            current_file: label.to_string(),
            percent: 75.0,
        });
    }

    let saves_dir = PathBuf::from(&inst.dir_path).join("saves");
    let pref = preferred_name.map(String::from);
    let tmp_clone = tmp_zip.clone();
    let res = tokio::task::spawn_blocking(move || {
        install_world_from_zip(&saves_dir, &tmp_clone, pref.as_deref())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    let _ = std::fs::remove_file(&tmp_zip);

    if let Ok(ref installed) = res {
        if let Some(cb) = &progress {
            cb(crate::models::DownloadProgressEvent {
                task_id: task_id.to_string(),
                stage: format!("Installed world {}", installed.display_name),
                completed: 100,
                total: 100,
                current_file: installed.folder_name.clone(),
                percent: 100.0,
            });
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Instance;

    fn write_nbt_string(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u16).to_be_bytes());
        buf.extend_from_slice(s.as_bytes());
    }

    fn build_sample_level_dat_nbt(
        level_name: &str,
        game_type: i32,
        last_played: i64,
        hardcore: bool,
        mc_version: &str,
    ) -> Vec<u8> {
        let mut buf = Vec::new();
        // Root TAG_Compound ""
        buf.push(10);
        write_nbt_string(&mut buf, "");

        // Child TAG_Compound "Data"
        buf.push(10);
        write_nbt_string(&mut buf, "Data");

        // Include complex nested tags before target fields to test skipping
        buf.push(11); // TAG_Int_Array
        write_nbt_string(&mut buf, "DummyInts");
        buf.extend_from_slice(&2i32.to_be_bytes());
        buf.extend_from_slice(&42i32.to_be_bytes());
        buf.extend_from_slice(&99i32.to_be_bytes());

        buf.push(9); // TAG_List of TAG_String
        write_nbt_string(&mut buf, "DummyList");
        buf.push(8);
        buf.extend_from_slice(&1i32.to_be_bytes());
        write_nbt_string(&mut buf, "ignored");

        // LevelName
        buf.push(8);
        write_nbt_string(&mut buf, "LevelName");
        write_nbt_string(&mut buf, level_name);

        // GameType
        buf.push(3);
        write_nbt_string(&mut buf, "GameType");
        buf.extend_from_slice(&game_type.to_be_bytes());

        // LastPlayed
        buf.push(4);
        write_nbt_string(&mut buf, "LastPlayed");
        buf.extend_from_slice(&last_played.to_be_bytes());

        // hardcore
        buf.push(1);
        write_nbt_string(&mut buf, "hardcore");
        buf.push(if hardcore { 1 } else { 0 });

        // Version compound
        buf.push(10);
        write_nbt_string(&mut buf, "Version");
        buf.push(3);
        write_nbt_string(&mut buf, "Id");
        buf.extend_from_slice(&3955i32.to_be_bytes());
        buf.push(8);
        write_nbt_string(&mut buf, "Name");
        write_nbt_string(&mut buf, mc_version);
        buf.push(0); // end Version

        buf.push(0); // end Data
        buf.push(0); // end Root
        buf
    }

    /// Produces a genuine RFC 1952 gzip payload using `ZipWriter` DEFLATE + local header CRC32.
    fn gzip_compress_for_test(raw: &[u8]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("d", opts).unwrap();
            zw.write_all(raw).unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = cursor.into_inner();
        assert_eq!(&zip_bytes[0..4], b"PK\x03\x04");
        let crc32 = u32::from_le_bytes([zip_bytes[14], zip_bytes[15], zip_bytes[16], zip_bytes[17]]);
        let comp_len =
            u32::from_le_bytes([zip_bytes[18], zip_bytes[19], zip_bytes[20], zip_bytes[21]]) as usize;
        let name_len = u16::from_le_bytes([zip_bytes[26], zip_bytes[27]]) as usize;
        let extra_len = u16::from_le_bytes([zip_bytes[28], zip_bytes[29]]) as usize;
        let data_start = 30 + name_len + extra_len;
        let deflate_payload = &zip_bytes[data_start..data_start + comp_len];

        let mut gz = Vec::with_capacity(10 + deflate_payload.len() + 8);
        gz.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 255]);
        gz.extend_from_slice(deflate_payload);
        gz.extend_from_slice(&crc32.to_le_bytes());
        gz.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        gz
    }

    fn make_test_instance(db: &Storage, inst_id: &str) -> PathBuf {
        let inst_dir = db.instances_root().join(inst_id);
        let inst = Instance {
            id: inst_id.to_string(),
            name: "WorldsTest".to_string(),
            mc_version: "1.21.4".to_string(),
            loader: "fabric".to_string(),
            loader_version: Some("0.16.10".to_string()),
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "modpack_g1gc".to_string(),
            jvm_args: String::new(),
            quick_play_server: None,
            dir_path: inst_dir.to_string_lossy().to_string(),
            icon: None,
            playtime_seconds: 0,
            last_played: None,
            created_at: Utc::now().to_rfc3339(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        db.insert_instance(&inst).unwrap();
        inst_dir
    }

    #[test]
    fn parses_gzipped_level_dat_nbt_and_lists_sorted_worlds() {
        let tmp = std::env::temp_dir().join(format!("conq_worlds_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let inst_dir = make_test_instance(&db, "inst_w1");

        // World 1: older creative world
        let w1 = inst_dir.join("saves").join("creative_lab");
        std::fs::create_dir_all(w1.join("datapacks").join("custom_pack")).unwrap();
        std::fs::write(w1.join("datapacks").join("terralith.zip"), b"PK\x03\x04dp").unwrap();
        let nbt1 = build_sample_level_dat_nbt("Redstone Lab", 1, 1_700_000_000_000, false, "1.21.1");
        std::fs::write(w1.join("level.dat"), gzip_compress_for_test(&nbt1)).unwrap();

        // World 2: newer hardcore survival world with icon
        let w2 = inst_dir.join("saves").join("hardcore_run");
        std::fs::create_dir_all(&w2).unwrap();
        let nbt2 = build_sample_level_dat_nbt("Conquest Hardcore", 0, 1_750_000_000_000, true, "1.21.4");
        std::fs::write(w2.join("level.dat"), gzip_compress_for_test(&nbt2)).unwrap();
        std::fs::write(w2.join("icon.png"), b"\x89PNG\r\n\x1a\n12345678").unwrap();

        // Non-world folder (no level.dat) should be ignored
        std::fs::create_dir_all(inst_dir.join("saves").join("not_a_world")).unwrap();

        let worlds = list_instance_worlds(&db, "inst_w1").unwrap();
        assert_eq!(worlds.len(), 2);

        // Sorted by last_played descending
        assert_eq!(worlds[0].folder_name, "hardcore_run");
        assert_eq!(worlds[0].display_name, "Conquest Hardcore");
        assert_eq!(worlds[0].game_mode, "Survival");
        assert_eq!(worlds[0].last_played, Some(1_750_000_000_000));
        assert!(worlds[0].hardcore);
        assert_eq!(worlds[0].mc_version.as_deref(), Some("1.21.4"));
        assert_eq!(worlds[0].datapack_count, 0);
        assert!(worlds[0]
            .icon_data_url
            .as_deref()
            .is_some_and(|u| u.starts_with("data:image/png;base64,")));

        assert_eq!(worlds[1].folder_name, "creative_lab");
        assert_eq!(worlds[1].display_name, "Redstone Lab");
        assert_eq!(worlds[1].game_mode, "Creative");
        assert!(!worlds[1].hardcore);
        assert_eq!(worlds[1].mc_version.as_deref(), Some("1.21.1"));
        assert_eq!(worlds[1].datapack_count, 2);
        assert!(worlds[1].size_bytes > 0);

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn backup_delete_and_path_traversal_rejection() {
        let tmp = std::env::temp_dir().join(format!("conq_worlds_ops_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let inst_dir = make_test_instance(&db, "inst_w2");

        let w = inst_dir.join("saves").join("My Survival");
        std::fs::create_dir_all(w.join("region")).unwrap();
        let nbt = build_sample_level_dat_nbt("My Survival", 0, 1_760_000_000_000, false, "1.21.4");
        std::fs::write(w.join("level.dat"), gzip_compress_for_test(&nbt)).unwrap();
        std::fs::write(w.join("region").join("r.0.0.mca"), b"chunkdata").unwrap();

        // Reject path traversal attempts
        assert!(delete_instance_world(&db, "inst_w2", "../mods").is_err());
        assert!(delete_instance_world(&db, "inst_w2", "..\\mods").is_err());
        assert!(delete_instance_world(&db, "inst_w2", "a/b").is_err());
        assert!(backup_instance_world(&db, "inst_w2", "..").is_err());
        assert!(open_world_folder(&db, "inst_w2", "../saves").is_err());

        // Backup creates valid zip under world-backups/
        let backup_path = backup_instance_world(&db, "inst_w2", "My Survival").unwrap();
        let bp = Path::new(&backup_path);
        assert!(bp.is_file());
        assert!(bp.starts_with(inst_dir.join("world-backups")));
        {
            let mut arch = ZipArchive::new(std::fs::File::open(bp).unwrap()).unwrap();
            assert!(arch.by_name("My Survival/level.dat").is_ok());
            assert!(arch.by_name("My Survival/region/r.0.0.mca").is_ok());
        }

        // Delete removes world cleanly
        delete_instance_world(&db, "inst_w2", "My Survival").unwrap();
        assert!(!w.exists());
        assert!(delete_instance_world(&db, "inst_w2", "My Survival").is_err());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn get_instance_quick_counts_counts_mods_and_worlds_without_hashing() {
        let tmp = std::env::temp_dir().join(format!("conq_quick_cnt_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let inst_dir = make_test_instance(&db, "inst_qc");

        std::fs::write(inst_dir.join("mods").join("sodium.jar"), b"not-a-zip").unwrap();
        std::fs::write(inst_dir.join("mods").join("lithium.jar.disabled"), b"disabled").unwrap();
        std::fs::write(inst_dir.join("mods").join("readme.txt"), b"ignore").unwrap();

        let w1 = inst_dir.join("saves").join("world_a");
        let w_invalid = inst_dir.join("saves").join("empty_folder");
        std::fs::create_dir_all(&w1).unwrap();
        std::fs::create_dir_all(&w_invalid).unwrap();
        std::fs::write(w1.join("level.dat"), b"dummy").unwrap();

        let (mods, worlds) = get_instance_quick_counts(&db, "inst_qc").unwrap();
        assert_eq!(mods, 2);
        assert_eq!(worlds, 1);

        let no_size = list_instance_worlds_with_options(&db, "inst_qc", false).unwrap();
        assert_eq!(no_size.len(), 1);
        assert_eq!(no_size[0].size_bytes, 0);

        let _ = std::fs::remove_dir_all(tmp);
    }
}
