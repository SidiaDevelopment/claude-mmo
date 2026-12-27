//! What is done to a file of the game between reading it and using it: a
//! picture is made smaller, compressed for the graphics device and kept in a
//! folder, so that the next run only reads the result.
//! Compressing is done on other threads, while the picture is already shown
//! as it is.
//!
//! How a file is imported is written beside it only if it differs from what
//! its folder says: `stone.png.meta` beside `stone.png`. What a folder says
//! is in the `import.json` above it. `crates/engine/IMPORT.md` has the rest.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Once, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use crate::color::{linear_to_srgb, srgb_to_linear};

/// What a picture does outside of 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrap {
    /// It begins again.
    #[default]
    Repeat,
    /// Its edge goes on.
    Clamp,
}

/// How a picture is imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureImport {
    /// Pixels: a picture with a longer side is made smaller. 0: any size.
    pub max_size: u32,
    /// Kept compressed on the graphics device: a quarter of the memory, and
    /// not quite the same colours. The maps of a surface take a half or less.
    pub compress: bool,
    /// Smaller versions for what is far away.
    pub mipmaps: bool,
    /// Enlarged pixels stay squares and are not blurred.
    pub sharp: bool,
    pub wrap: Wrap,
}

impl Default for TextureImport {
    fn default() -> Self {
        Self {
            max_size: 0,
            compress: true,
            mipmaps: true,
            sharp: false,
            wrap: Wrap::Repeat,
        }
    }
}

/// The parts of a [`TextureImport`] that a file or a folder says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compress: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mipmaps: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharp: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<Wrap>,
}

impl TextureRule {
    fn apply(&self, to: &mut TextureImport) {
        to.max_size = self.max_size.unwrap_or(to.max_size);
        to.compress = self.compress.unwrap_or(to.compress);
        to.mipmaps = self.mipmaps.unwrap_or(to.mipmaps);
        to.sharp = self.sharp.unwrap_or(to.sharp);
        to.wrap = self.wrap.unwrap_or(to.wrap);
    }

    /// What of `wanted` is not what `usual` says.
    fn between(usual: &TextureImport, wanted: &TextureImport) -> Self {
        fn other<T: PartialEq + Copy>(usual: T, wanted: T) -> Option<T> {
            (usual != wanted).then_some(wanted)
        }
        Self {
            max_size: other(usual.max_size, wanted.max_size),
            compress: other(usual.compress, wanted.compress),
            mipmaps: other(usual.mipmaps, wanted.mipmaps),
            sharp: other(usual.sharp, wanted.sharp),
            wrap: other(usual.wrap, wanted.wrap),
        }
    }
}

/// How a sound is imported.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SoundImport {
    /// Made as loud as every other sound that has this.
    pub normalize: bool,
    /// What is silent before it begins and after it ends is cut off.
    pub trim: bool,
}

/// The parts of a [`SoundImport`] that a file or a folder says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoundRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalize: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<bool>,
}

impl SoundRule {
    fn apply(&self, to: &mut SoundImport) {
        to.normalize = self.normalize.unwrap_or(to.normalize);
        to.trim = self.trim.unwrap_or(to.trim);
    }
}

/// A `.meta` file: what one file says about itself.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    /// The bundle the file is packed into: read by `crates/bundle`, kept here
    /// so that writing how the file is imported does not lose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    texture: Option<TextureRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sound: Option<SoundRule>,
}

/// One line of an `import.json`: what the files in a folder are like.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Folder {
    /// From the folder of the `import.json`, with `/`. Empty: all of it.
    folder: String,
    /// The bundle its files are packed into: for `crates/bundle`, not for here.
    #[serde(default, rename = "bundle")]
    _bundle: Option<String>,
    #[serde(default)]
    texture: Option<TextureRule>,
    #[serde(default)]
    sound: Option<SoundRule>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Folders {
    /// The bundles there are: for `crates/bundle`, not for here.
    #[serde(default, rename = "bundles")]
    _bundles: Vec<serde_json::Value>,
    #[serde(default)]
    folders: Vec<Folder>,
}

/// The name of the file that says what folders are like.
pub const FOLDERS: &str = "import.json";

/// Where a file says how it is imported, if it says so.
pub fn meta_path(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(".meta");
    file.with_file_name(name)
}

/// Files that are not in a folder any more but packed, as players get them.
/// The engine asks for what it does not find where it looks first.
pub trait Packed: Send + Sync {
    /// The bytes of a `.meta` or `import.json` that would be at this path.
    fn settings(&self, file: &Path) -> Option<Vec<u8>>;
    /// Whether [`kept`](Self::kept) has this.
    fn has_kept(&self, name: &str) -> bool;
    /// What was imported ahead of time, by its place in the folder of the
    /// import, with `/`: `textures/<number>.tex`.
    fn kept(&self, name: &str) -> Option<Vec<u8>>;
}

static PACKED: LazyLock<RwLock<Option<Arc<dyn Packed>>>> = LazyLock::new(RwLock::default);

/// Where settings and imported pictures come from that are in no folder.
/// `None` (as at the start): nowhere.
pub fn set_packed(packed: Option<Arc<dyn Packed>>) {
    *PACKED.write().unwrap_or_else(PoisonError::into_inner) = packed;
}

fn packed() -> Option<Arc<dyn Packed>> {
    PACKED
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// A file with settings: the one in the folder, else the packed one.
fn settings_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().or_else(|| {
        let bytes = packed()?.settings(path)?;
        String::from_utf8(bytes).ok()
    })
}

fn read_meta(file: &Path) -> Meta {
    let path = meta_path(file);
    let Some(text) = settings_text(&path) else {
        return Meta::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        tracing::warn!(file = %path.display(), %error, "cannot read how a file is imported");
        Meta::default()
    })
}

/// The lines of the nearest `import.json` above a file that are about it,
/// the widest first.
fn folders(file: &Path) -> Vec<Folder> {
    for above in file.ancestors().skip(1) {
        let table = above.join(FOLDERS);
        let Some(text) = settings_text(&table) else {
            continue;
        };
        let folders: Folders = serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(file = %table.display(), %error, "cannot read what folders are like");
            Folders::default()
        });
        let inside = file.strip_prefix(above).unwrap_or(file);
        let inside = inside.to_string_lossy().replace('\\', "/");
        let mut about: Vec<Folder> = folders
            .folders
            .into_iter()
            .filter(|line| {
                let folder = line.folder.trim_matches('/');
                folder.is_empty()
                    || inside
                        .strip_prefix(folder)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .collect();
        about.sort_by_key(|line| line.folder.trim_matches('/').len());
        return about;
    }
    Vec::new()
}

/// How the pictures of the folder of this file are imported, if the file
/// says nothing else.
pub fn usual_texture(file: &Path) -> TextureImport {
    let mut import = TextureImport::default();
    for line in folders(file) {
        if let Some(rule) = line.texture {
            rule.apply(&mut import);
        }
    }
    import
}

/// How this picture is imported.
pub fn texture(file: &Path) -> TextureImport {
    let mut import = usual_texture(file);
    if let Some(rule) = read_meta(file).texture {
        rule.apply(&mut import);
    }
    import
}

pub fn usual_sound(file: &Path) -> SoundImport {
    let mut import = SoundImport::default();
    for line in folders(file) {
        if let Some(rule) = line.sound {
            rule.apply(&mut import);
        }
    }
    import
}

/// How this sound is imported.
pub fn sound(file: &Path) -> SoundImport {
    let mut import = usual_sound(file);
    if let Some(rule) = read_meta(file).sound {
        rule.apply(&mut import);
    }
    import
}

fn write_meta(file: &Path, meta: &Meta) -> std::io::Result<()> {
    let path = meta_path(file);
    if *meta == Meta::default() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let text = serde_json::to_string_pretty(meta).map_err(std::io::Error::other)?;
    std::fs::write(path, text + "\n")
}

/// Writes how this picture is imported: beside it what differs from its
/// folder, and nothing if nothing does.
pub fn set_texture(file: &Path, wanted: &TextureImport) -> std::io::Result<()> {
    let mut meta = read_meta(file);
    let rule = TextureRule::between(&usual_texture(file), wanted);
    meta.texture = (rule != TextureRule::default()).then_some(rule);
    write_meta(file, &meta)
}

/// The same for a sound.
pub fn set_sound(file: &Path, wanted: &SoundImport) -> std::io::Result<()> {
    let mut meta = read_meta(file);
    let usual = usual_sound(file);
    let rule = SoundRule {
        normalize: (usual.normalize != wanted.normalize).then_some(wanted.normalize),
        trim: (usual.trim != wanted.trim).then_some(wanted.trim),
    };
    meta.sound = (rule != SoundRule::default()).then_some(rule);
    write_meta(file, &meta)
}

static CACHE: LazyLock<RwLock<Option<PathBuf>>> = LazyLock::new(RwLock::default);

/// The folder that keeps what was imported, so that it is made only once. It
/// can be deleted at any time. `None` (as at the start): nothing is kept, and
/// pictures are not compressed, which takes too long to do in every run.
pub fn set_cache(folder: Option<PathBuf>) {
    if let Some(folder) = folder.clone() {
        // Once in a run of the program, and not in its way.
        static SWEPT: Once = Once::new();
        SWEPT.call_once(|| {
            let started = std::thread::Builder::new()
                .name("import sweep".to_owned())
                .spawn(move || {
                    let removed = sweep(&folder);
                    if removed > 0 {
                        let folder = folder.display();
                        tracing::info!(%folder, removed, "removed what an older version imported");
                    }
                });
            if let Err(error) = started {
                tracing::warn!(%error, "cannot start the thread that sweeps the import");
            }
        });
    }
    *CACHE.write().unwrap_or_else(PoisonError::into_inner) = folder;
}

/// Removes the kept files of older versions from a folder of the import:
/// nothing reads them any more. Only files directly in `textures` and
/// `meshes` that begin as a kept file does; links are not followed and
/// everything else stays. Returns how many went.
fn sweep(cache: &Path) -> usize {
    use std::io::Read;
    let kinds = [
        ("textures", MAGIC, VERSION),
        (
            "meshes",
            crate::model_import::MAGIC,
            crate::model_import::VERSION,
        ),
    ];
    let mut removed = 0;
    for (name, magic, version) in kinds {
        let folder = cache.join(name);
        // A link in place of the folder leads somewhere else.
        let real = std::fs::symlink_metadata(&folder).is_ok_and(|m| m.file_type().is_dir());
        let Some(entries) = std::fs::read_dir(&folder).ok().filter(|_| real) else {
            continue;
        };
        for entry in entries.flatten() {
            // Of the entry itself, not of what a link points to.
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let path = entry.path();
            let mut head = [0; 8];
            let read = std::fs::File::open(&path).and_then(|mut file| file.read_exact(&mut head));
            let of = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
            if read.is_ok() && head[..4] == magic[..] && of < version {
                removed += usize::from(std::fs::remove_file(&path).is_ok());
            }
        }
    }
    removed
}

/// The file in the folder of the import that lists the kept files that are in
/// use, and where each came from: a line for each, its name
/// (`textures/<number>.tex`), a tab and the file of the asset, or `-` for what
/// is of no file (made by the game). A name may be there several times; the
/// last line counts. `crates/bundle` reads it: it packs what was imported with
/// its asset, and leaves out what is not listed.
pub const SOURCES: &str = "sources.txt";

/// What [`came_from`] has said in this run or found said before, by folder.
type Sources = HashMap<String, Option<PathBuf>>;
static CAME_FROM: LazyLock<Mutex<HashMap<PathBuf, Sources>>> = LazyLock::new(Mutex::default);

/// Notes that the kept file `name` (from the folder of the import, with `/`)
/// is in use, and made from the asset `source` if it is of one. Written only
/// when it is news; that it is of no file is no news about one that has one.
pub(crate) fn came_from(cache: &Path, name: &str, source: Option<&Path>) {
    use std::io::Write;
    if !writes() {
        return;
    }
    let mut known = CAME_FROM.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.entry(cache.to_owned()).or_insert_with(|| {
        let text = std::fs::read_to_string(cache.join(SOURCES)).unwrap_or_default();
        let lines = text.lines().filter_map(|line| line.split_once('\t'));
        lines
            .map(|(name, source)| (name.to_owned(), (source != "-").then(|| source.into())))
            .collect()
    });
    match (known.get(name), source) {
        (Some(_), None) => return,
        (Some(Some(said)), Some(source)) if said == source => return,
        _ => {}
    }
    known.insert(name.to_owned(), source.map(Path::to_owned));
    let source = source.map_or("-".into(), |source| {
        source.to_string_lossy().replace('\\', "/")
    });
    let line = format!("{name}\t{source}\n");
    let written = std::fs::create_dir_all(cache).and_then(|()| {
        let mut file = std::fs::OpenOptions::new();
        let mut file = file.create(true).append(true).open(cache.join(SOURCES))?;
        file.write_all(line.as_bytes())
    });
    if let Err(error) = written {
        tracing::warn!(%error, "cannot note where an imported file came from");
    }
}

static WRITES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// `false`: nothing is written into the folder of the import from now on. What
/// is there or was packed is still used; what is not is made in every run. For
/// a game that was packed and must leave nothing of itself as files.
pub fn set_writes(writes: bool) {
    WRITES.store(writes, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn writes() -> bool {
    WRITES.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn cache() -> Option<PathBuf> {
    CACHE.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The folder for [`set_cache`] that belongs to these assets: `.import`
/// beside them, or what `MMO_IMPORT_CACHE` names. A worktree of an agent
/// (`.claude/worktrees/<name>`) shares that of the checkout it belongs to:
/// what is kept is named by its contents, so nothing can be mixed up.
pub fn cache_beside(assets: &Path) -> PathBuf {
    if let Some(folder) = std::env::var_os("MMO_IMPORT_CACHE").filter(|f| !f.is_empty()) {
        return PathBuf::from(folder);
    }
    let whole = std::path::absolute(assets).unwrap_or_else(|_| assets.to_owned());
    let root = whole.parent().unwrap_or(&whole);
    let named = |folder: &Path, name: &str| folder.file_name().is_some_and(|n| n == name);
    let shared = root.parent().filter(|w| named(w, "worktrees"));
    let shared = shared
        .and_then(Path::parent)
        .filter(|c| named(c, ".claude"));
    match shared.and_then(Path::parent) {
        Some(checkout) => checkout.join(".import"),
        None => root.join(".import"),
    }
}

/// The size [`shrink`] gives a picture of this size.
pub fn shrunk_size((width, height): (u32, u32), max: u32) -> (u32, u32) {
    let longer = width.max(height);
    if max == 0 || longer <= max {
        return (width, height);
    }
    let scaled = |side: u32| ((u64::from(side) * u64::from(max)) / u64::from(longer)).max(1) as u32;
    (scaled(width), scaled(height))
}

fn picture_format(bytes: &[u8]) -> Result<image::ImageFormat, String> {
    match image::guess_format(bytes) {
        Ok(format @ (image::ImageFormat::Png | image::ImageFormat::Jpeg)) => Ok(format),
        _ => Err("neither a PNG nor a JPEG picture".into()),
    }
}

/// Width and height of a PNG or JPEG file, from its first bytes: nothing is
/// decoded.
pub fn picture_size(bytes: &[u8]) -> Result<(u32, u32), String> {
    let format = picture_format(bytes)?;
    let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.into_dimensions().map_err(|e| e.to_string())
}

/// Whether a PNG or JPEG file has its end, without decoding it: a file that
/// was cut off has not.
pub(crate) fn picture_is_whole(bytes: &[u8]) -> bool {
    let end: &[u8] = match picture_format(bytes) {
        Ok(image::ImageFormat::Png) => b"IEND",
        Ok(_) => &[0xff, 0xd9],
        Err(_) => return false,
    };
    // Some programs write a few bytes more after it.
    let last = &bytes[bytes.len().saturating_sub(256)..];
    last.windows(end.len()).any(|part| part == end)
}

/// Size and RGBA of a PNG or JPEG file, grey or coloured, with 8 bits for
/// each number whatever the file has.
pub fn decode_picture(bytes: &[u8]) -> Result<((u32, u32), Vec<u8>), String> {
    use image::DynamicImage as Image;
    let format = picture_format(bytes)?;
    let image = image::load_from_memory_with_format(bytes, format).map_err(|e| e.to_string())?;
    let (channels, each) = match &image {
        Image::ImageLuma8(_) => (1, 1),
        Image::ImageLumaA8(_) => (2, 1),
        Image::ImageRgb8(_) => (3, 1),
        Image::ImageRgba8(_) => (4, 1),
        Image::ImageLuma16(_) => (1, 2),
        Image::ImageLumaA16(_) => (2, 2),
        Image::ImageRgb16(_) => (3, 2),
        Image::ImageRgba16(_) => (4, 2),
        Image::ImageRgb32F(_) => (3, 4),
        Image::ImageRgba32F(_) => (4, 4),
        _ => return Err("a kind of picture that is not known".into()),
    };
    let size = (image.width(), image.height());
    Ok((size, rgba8(channels, each, &image.into_bytes())))
}

/// Pixels of `channels` numbers with `each` bytes (1, 2, or 4 for a
/// fraction) as RGBA with one byte each.
pub(crate) fn rgba8(channels: usize, each: usize, raw: &[u8]) -> Vec<u8> {
    let channel = |pixel: &[u8], i: usize| match each {
        1 => pixel[i],
        2 => u16::from_ne_bytes([pixel[i * 2], pixel[i * 2 + 1]]).to_be_bytes()[0],
        _ => {
            let at = i * 4;
            let value = [pixel[at], pixel[at + 1], pixel[at + 2], pixel[at + 3]];
            (f32::from_ne_bytes(value) * 255.0 + 0.5) as u8
        }
    };
    let pixels = raw.chunks_exact(channels * each);
    pixels
        .flat_map(|pixel| {
            let c = |i| channel(pixel, i);
            match channels {
                1 => [c(0), c(0), c(0), 255],
                2 => [c(0), c(0), c(0), c(1)],
                3 => [c(0), c(1), c(2), 255],
                _ => [c(0), c(1), c(2), c(3)],
            }
        })
        .collect()
}

/// A picture made so small that its longer side is `max` pixels. Colours are
/// averaged as light, and what is transparent does not lend its colour.
pub fn shrink((width, height): (u32, u32), rgba: &[u8], max: u32) -> ((u32, u32), Vec<u8>) {
    let (new_width, new_height) = shrunk_size((width, height), max);
    let same = (new_width, new_height) == (width, height);
    if same || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return ((width, height), rgba.to_vec());
    }
    static LINEAR: LazyLock<[f32; 256]> =
        LazyLock::new(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)));
    let linear = &*LINEAR;
    let pixels = rgba.as_chunks::<4>().0;
    // The part of the old picture that one new pixel covers, and how much of
    // each old pixel at its ends.
    let span = |at: u32, new: u32, old: u32| {
        let from = at as f32 * old as f32 / new as f32;
        let to = (at + 1) as f32 * old as f32 / new as f32;
        (from, to)
    };
    let share = |pixel: usize, (from, to): (f32, f32)| {
        ((pixel + 1) as f32).min(to) - (pixel as f32).max(from)
    };
    let mut small = Vec::with_capacity(new_width as usize * new_height as usize * 4);
    for y in 0..new_height {
        let rows = span(y, new_height, height);
        for x in 0..new_width {
            let columns = span(x, new_width, width);
            let mut color = [0.0f32; 3];
            let (mut alpha, mut weights, mut area) = (0.0f32, 0.0f32, 0.0f32);
            for row in rows.0 as usize..(rows.1.ceil() as usize).min(height as usize) {
                for column in columns.0 as usize..(columns.1.ceil() as usize).min(width as usize) {
                    let part = share(row, rows) * share(column, columns);
                    let pixel = pixels[row * width as usize + column];
                    let a = f32::from(pixel[3]) / 255.0;
                    let weight = part * (a + 1e-4);
                    for (sum, value) in color.iter_mut().zip(pixel) {
                        *sum += linear[usize::from(value)] * weight;
                    }
                    alpha += a * part;
                    weights += weight;
                    area += part;
                }
            }
            let weights = weights.max(1e-9);
            let color = color.map(|c| (linear_to_srgb(c / weights) * 255.0).round() as u8);
            let alpha = (alpha / area.max(1e-9) * 255.0).round() as u8;
            small.extend([color[0], color[1], color[2], alpha]);
        }
    }
    ((new_width, new_height), small)
}

/// How a picture is kept compressed on the graphics device, in blocks of
/// four by four pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Blocks {
    /// Colours with or without alpha.
    Bc7,
    /// Two numbers that have nothing to do with each other.
    Bc5,
    /// One number.
    Bc4,
}

impl Blocks {
    /// The bytes of one block.
    fn len(self) -> usize {
        match self {
            Self::Bc7 | Self::Bc5 => 16,
            Self::Bc4 => 8,
        }
    }

    /// The bytes of one pixel of the picture it is made of. [`Blocks::Bc4`]
    /// keeps the first of two.
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Bc7 => 4,
            Self::Bc5 | Self::Bc4 => 2,
        }
    }
}

/// What the bytes of a picture are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Form {
    /// Four for each pixel.
    Rgba,
    /// Two for each pixel: two numbers.
    Rg,
    /// Compressed.
    Blocks(Blocks),
}

impl Form {
    const ALL: [Self; 5] = [
        Self::Rgba,
        Self::Rg,
        Self::Blocks(Blocks::Bc7),
        Self::Blocks(Blocks::Bc5),
        Self::Blocks(Blocks::Bc4),
    ];

    /// In a kept file.
    fn number(self) -> u32 {
        match self {
            Self::Rgba => 1,
            Self::Rg => 2,
            Self::Blocks(Blocks::Bc7) => 7,
            Self::Blocks(Blocks::Bc5) => 5,
            Self::Blocks(Blocks::Bc4) => 4,
        }
    }

    fn of_number(number: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|form| form.number() == number)
    }

    /// The bytes of a level of this size.
    pub fn level_len(self, width: u32, height: u32) -> usize {
        let pixels = width as usize * height as usize;
        match self {
            Self::Rgba => pixels * 4,
            Self::Rg => pixels * 2,
            Self::Blocks(blocks) => blocks_len(blocks, width, height),
        }
    }
}

/// The bytes of a picture of this size as blocks.
pub(crate) fn blocks_len(blocks: Blocks, width: u32, height: u32) -> usize {
    width.div_ceil(4) as usize * height.div_ceil(4) as usize * blocks.len()
}

/// One level of a picture as blocks. A side that is not a multiple of four
/// is filled up with its last pixels.
pub(crate) fn compress(blocks: Blocks, width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let each = blocks.bytes_per_pixel();
    let (wide, high) = (width.div_ceil(4) * 4, height.div_ceil(4) * 4);
    let padded;
    let pixels = if (wide, high) == (width, height) {
        pixels
    } else {
        let mut filled = Vec::with_capacity(wide as usize * high as usize * each);
        for y in 0..high {
            let row = y.min(height - 1) as usize * width as usize;
            for x in 0..wide {
                let at = (row + x.min(width - 1) as usize) * each;
                filled.extend_from_slice(&pixels[at..at + each]);
            }
        }
        padded = filled;
        &padded
    };
    match blocks {
        Blocks::Bc7 => {
            let opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
            let settings = if opaque {
                intel_tex_2::bc7::opaque_basic_settings()
            } else {
                intel_tex_2::bc7::alpha_basic_settings()
            };
            let surface = intel_tex_2::RgbaSurface {
                data: pixels,
                width: wide,
                height: high,
                stride: wide * 4,
            };
            intel_tex_2::bc7::compress_blocks(&settings, &surface)
        }
        Blocks::Bc5 => intel_tex_2::bc5::compress_blocks(&intel_tex_2::RgSurface {
            data: pixels,
            width: wide,
            height: high,
            stride: wide * 2,
        }),
        Blocks::Bc4 => {
            let first: Vec<u8> = pixels.as_chunks::<2>().0.iter().map(|p| p[0]).collect();
            intel_tex_2::bc4::compress_blocks(&intel_tex_2::RSurface {
                data: &first,
                width: wide,
                height: high,
                stride: wide,
            })
        }
    }
}

/// A picture and its smaller versions, one after the other, as blocks.
pub(crate) fn compress_levels(
    blocks: Blocks,
    (mut width, mut height): (u32, u32),
    count: u32,
    pixels: &[u8],
) -> Vec<u8> {
    let mut made = Vec::with_capacity(levels_len(Form::Blocks(blocks), width, height, count));
    let mut at = 0;
    for _ in 0..count {
        let len = width as usize * height as usize * blocks.bytes_per_pixel();
        made.extend(compress(blocks, width, height, &pixels[at..at + len]));
        at += len;
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
    }
    made
}

/// Changes with how what is kept is made, so that old files are not read.
const VERSION: u32 = 4;
const MAGIC: &[u8; 4] = b"MMOI";
/// The bytes before the blocks.
const HEADER: usize = 24;

/// A picture that was imported before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub form: Form,
    pub size: (u32, u32),
    /// How many levels it has.
    pub count: u32,
    /// Their bytes, the largest level first.
    pub bytes: Vec<u8>,
}

/// Where a picture is kept, from the folder of the import.
pub(crate) fn kept_name(key: u64) -> String {
    format!("textures/{key:016x}.tex")
}

fn kept_path(cache: &Path, key: u64) -> PathBuf {
    cache.join(kept_name(key))
}

/// What the folder of the import has under this name, else what was packed.
pub(crate) fn kept_file<T>(
    cache: &Path,
    name: &str,
    read: impl Fn(Vec<u8>) -> Option<T>,
) -> Option<T> {
    let here = std::fs::read(cache.join(name)).ok().and_then(&read);
    here.or_else(|| read(packed()?.kept(name)?))
}

/// The pictures each folder of the import had when it was first asked.
static LISTED: LazyLock<Mutex<HashMap<PathBuf, HashSet<u64>>>> = LazyLock::new(Mutex::default);

/// Whether a picture was kept before this run, without opening it: the
/// folder is listed once. A picture that is kept during the run is not
/// noticed, and a file that is listed may still turn out to be of no use.
pub(crate) fn is_kept(cache: &Path, key: u64) -> bool {
    let listed = {
        let mut listed = LISTED.lock().unwrap_or_else(PoisonError::into_inner);
        let keys = listed.entry(cache.to_owned()).or_insert_with(|| {
            let entries = std::fs::read_dir(cache.join("textures")).ok();
            let names = entries.into_iter().flatten().flatten();
            names
                .filter_map(|entry| {
                    let name = entry.file_name();
                    let number = name.to_str()?.strip_suffix(".tex")?;
                    u64::from_str_radix(number, 16).ok()
                })
                .collect()
        });
        keys.contains(&key)
    };
    listed || packed().is_some_and(|packed| packed.has_kept(&kept_name(key)))
}

pub(crate) fn kept_texture(cache: &Path, key: u64) -> Option<Kept> {
    kept_file(cache, &kept_name(key), read_kept)
}

fn read_kept(mut bytes: Vec<u8>) -> Option<Kept> {
    let number = |at: usize| {
        let part = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([part[0], part[1], part[2], part[3]]))
    };
    if bytes.get(..4) != Some(MAGIC) || number(4)? != VERSION {
        return None;
    }
    let form = Form::of_number(number(8)?)?;
    let (width, height, count) = (number(12)?, number(16)?, number(20)?);
    if bytes.len() != HEADER + levels_len(form, width, height, count) {
        return None;
    }
    bytes.drain(..HEADER);
    Some(Kept {
        form,
        size: (width, height),
        count,
        bytes,
    })
}

/// The bytes of so many levels of a picture.
pub(crate) fn levels_len(form: Form, mut width: u32, mut height: u32, count: u32) -> usize {
    let mut len = 0;
    for _ in 0..count.min(32) {
        len += form.level_len(width, height);
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
    }
    len
}

pub(crate) fn keep_texture(cache: &Path, key: u64, kept: &Kept) {
    if !writes() {
        return;
    }
    let mut bytes = Vec::with_capacity(kept.bytes.len() + HEADER);
    bytes.extend_from_slice(MAGIC);
    let (width, height) = kept.size;
    for number in [VERSION, kept.form.number(), width, height, kept.count] {
        bytes.extend(number.to_le_bytes());
    }
    bytes.extend_from_slice(&kept.bytes);
    // Written beside it first: a run that is stopped leaves no half a file.
    // Each program has a name of its own for that, so that two of them
    // never write into the same one.
    let path = kept_path(cache, key);
    let new = path.with_extension(format!("{}.new", std::process::id()));
    let written = std::fs::create_dir_all(cache.join("textures"))
        .and_then(|()| std::fs::write(&new, bytes))
        .and_then(|()| std::fs::rename(&new, &path));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&new);
        tracing::warn!(file = %path.display(), %error, "cannot keep an imported picture");
    }
}

/// A picture that waits to be kept, and to be compressed before that if
/// `form` says so.
struct Later {
    cache: PathBuf,
    key: u64,
    form: Form,
    size: (u32, u32),
    count: u32,
    /// All levels as they are, the largest first.
    pixels: Vec<u8>,
}

#[derive(Default)]
struct Waiting {
    pictures: VecDeque<Later>,
    /// Those that wait and those that are worked on, by folder and key.
    known: HashSet<(PathBuf, u64)>,
    /// The pixels of those that wait.
    bytes: usize,
    /// How many are worked on.
    busy: usize,
    /// The threads were started.
    working: bool,
}

#[derive(Default)]
struct Work {
    waiting: Mutex<Waiting>,
    /// A picture was added or is done.
    changed: Condvar,
}

static WORK: LazyLock<Work> = LazyLock::new(Work::default);

/// More pixels than this do not wait: whoever brings more waits until
/// there is room, so that a long list of pictures does not fill the memory.
const MOST_WAITING: usize = 512 << 20;

impl Work {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, waiting: MutexGuard<'a, Waiting>) -> MutexGuard<'a, Waiting> {
        self.changed
            .wait(waiting)
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Compresses and keeps the next picture, if one waits.
    fn work(&self, mut waiting: MutexGuard<'_, Waiting>) -> bool {
        let Some(later) = waiting.pictures.pop_front() else {
            return false;
        };
        waiting.bytes -= later.pixels.len();
        waiting.busy += 1;
        drop(waiting);
        // Also when compressing fails, or `wait` would never end.
        struct Done<'a>(&'a Work, (PathBuf, u64));
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                let mut waiting = self.0.waiting();
                waiting.busy -= 1;
                waiting.known.remove(&self.1);
                drop(waiting);
                self.0.changed.notify_all();
            }
        }
        let _done = Done(self, (later.cache.clone(), later.key));
        // Room for the next one.
        self.changed.notify_all();
        let bytes = match later.form {
            Form::Blocks(blocks) => compress_levels(blocks, later.size, later.count, &later.pixels),
            Form::Rgba | Form::Rg => later.pixels,
        };
        let kept = Kept {
            form: later.form,
            size: later.size,
            count: later.count,
            bytes,
        };
        keep_texture(&later.cache, later.key, &kept);
        true
    }

    fn work_forever(&self) {
        loop {
            let waiting = self.waiting();
            if !self.work(waiting) {
                let waiting = self.waiting();
                if waiting.pictures.is_empty() {
                    drop(self.wait(waiting));
                }
            }
        }
    }
}

/// Keeps a picture in `cache` under `key`, where [`kept_texture`] finds it
/// once that is done: in the next run at the latest. Another thread does
/// it, and compresses the picture first if `form` is blocks. A picture
/// that already waits is not taken twice. `pixels`: all `count` levels as
/// they are, the largest first.
pub(crate) fn keep_later(
    cache: &Path,
    key: u64,
    form: Form,
    size: (u32, u32),
    count: u32,
    pixels: Vec<u8>,
) {
    if !writes() {
        return;
    }
    let work = &*WORK;
    let mut waiting = work.waiting();
    if !waiting.known.insert((cache.to_owned(), key)) {
        return;
    }
    if !waiting.working {
        waiting.working = true;
        // Half of the processor stays for the game.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
        for _ in 0..threads.max(1) {
            let started = std::thread::Builder::new()
                .name("import".to_owned())
                .spawn(|| WORK.work_forever());
            if let Err(error) = started {
                tracing::warn!(%error, "cannot start a thread that imports");
            }
        }
    }
    while waiting.bytes > 0 && waiting.bytes + pixels.len() > MOST_WAITING {
        waiting = work.wait(waiting);
    }
    waiting.bytes += pixels.len();
    waiting.pictures.push_back(Later {
        cache: cache.to_owned(),
        key,
        form,
        size,
        count,
        pixels,
    });
    drop(waiting);
    work.changed.notify_all();
}

/// How many pictures are not kept yet. They are dropped
/// when the program ends, and imported again in its next run.
pub fn waiting() -> usize {
    WORK.waiting().known.len()
}

/// Returns when every picture that was to be kept is: compressed, if it
/// is to be, and written. The thread that waits helps with it.
pub fn wait() {
    let work = &*WORK;
    loop {
        let waiting = work.waiting();
        if work.work(waiting) {
            continue;
        }
        let waiting = work.waiting();
        if !waiting.pictures.is_empty() {
            continue;
        }
        if waiting.busy == 0 {
            return;
        }
        drop(work.wait(waiting));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mmo-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("ui/images")).unwrap();
        folder
    }

    #[test]
    fn a_file_says_only_what_differs_from_its_folder() {
        let assets = folder("rules");
        std::fs::write(
            assets.join(FOLDERS),
            r#"{"folders": [
                {"folder": "ui/images", "texture": {"sharp": true}},
                {"folder": "ui", "texture": {"compress": false, "wrap": "clamp"}},
                {"folder": "", "texture": {"max_size": 1024}, "sound": {"trim": true}}
            ]}"#,
        )
        .unwrap();
        let frame = assets.join("ui/images/frame.png");
        let usual = TextureImport {
            max_size: 1024,
            compress: false,
            mipmaps: true,
            sharp: true,
            wrap: Wrap::Clamp,
        };
        assert_eq!(texture(&frame), usual);
        // "ui" is not the beginning of "ui2".
        assert!(texture(&assets.join("ui2/a.png")).compress);
        assert!(sound(&assets.join("sounds/a.wav")).trim);

        // The same as the folder: no file.
        set_texture(&frame, &usual).unwrap();
        assert!(!meta_path(&frame).exists());
        let wanted = TextureImport {
            max_size: 256,
            sharp: false,
            ..usual
        };
        set_texture(&frame, &wanted).unwrap();
        assert_eq!(texture(&frame), wanted);
        let text = std::fs::read_to_string(meta_path(&frame)).unwrap();
        assert!(
            text.contains("max_size") && !text.contains("compress"),
            "{text}"
        );
        // What it says of a sound stays when the picture changes.
        set_sound(
            &frame,
            &SoundImport {
                normalize: true,
                trim: true,
            },
        )
        .unwrap();
        set_texture(&frame, &usual).unwrap();
        assert!(sound(&frame).normalize);
        assert_eq!(texture(&frame), usual);
        set_sound(&frame, &usual_sound(&frame)).unwrap();
        assert!(!meta_path(&frame).exists());
        std::fs::remove_dir_all(assets).unwrap();
    }

    #[test]
    fn settings_and_kept_pictures_are_found_among_packed_files() {
        struct Set(PathBuf);
        impl Packed for Set {
            fn settings(&self, file: &Path) -> Option<Vec<u8>> {
                let inside = file.strip_prefix(&self.0).ok()?;
                match inside.to_str()?.replace('\\', "/").as_str() {
                    "import.json" => Some(
                        br#"{"folders": [{"folder": "ui", "texture": {"sharp": true}}]}"#.to_vec(),
                    ),
                    "ui/a.png.meta" => Some(br#"{"texture": {"max_size": 64}}"#.to_vec()),
                    _ => None,
                }
            }
            fn has_kept(&self, name: &str) -> bool {
                name == kept_name(77)
            }
            fn kept(&self, name: &str) -> Option<Vec<u8>> {
                let mut bytes = MAGIC.to_vec();
                for number in [VERSION, Form::Rgba.number(), 1, 1, 1] {
                    bytes.extend(number.to_le_bytes());
                }
                bytes.extend([1, 2, 3, 4]);
                (name == kept_name(77)).then_some(bytes)
            }
        }
        // Nothing of this is in a folder.
        let assets = folder("packed");
        let cache = assets.join("cache");
        set_packed(Some(Arc::new(Set(assets.clone()))));
        let how = texture(&assets.join("ui/a.png"));
        assert_eq!((how.sharp, how.max_size), (true, 64));
        assert_eq!(texture(&assets.join("ui/b.png")).max_size, 0);
        assert!(!texture(&assets.join("models/a.png")).sharp);
        assert!(is_kept(&cache, 77) && !is_kept(&cache, 78));
        let kept = kept_texture(&cache, 77).expect("packed");
        assert_eq!((kept.size, kept.bytes), ((1, 1), vec![1, 2, 3, 4]));
        assert!(kept_texture(&cache, 78).is_none());
        // What is in the folder comes first.
        std::fs::write(
            assets.join("ui/a.png.meta"),
            r#"{"texture": {"max_size": 8}}"#,
        )
        .unwrap();
        assert_eq!(texture(&assets.join("ui/a.png")).max_size, 8);
        set_packed(None);
        std::fs::remove_dir_all(assets).unwrap();
    }

    #[test]
    fn only_what_an_older_version_kept_is_swept() {
        let cache = folder("sweep");
        let file = |name: &str, magic: &[u8; 4], version: u32| {
            let path = cache.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = [&magic[..], &version.to_le_bytes(), &[0; 20]].concat();
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let mesh = (crate::model_import::MAGIC, crate::model_import::VERSION);
        let old = [
            file("textures/old.tex", MAGIC, VERSION - 1),
            file("textures/older.tex", MAGIC, 0),
        ];
        let stay = [
            file("textures/now.tex", MAGIC, VERSION),
            file("textures/newer.tex", MAGIC, VERSION + 1),
            file("textures/other.bc7", b"BC7!", 0),
            // A mesh in the wrong folder is not a picture of an older version.
            file("textures/mesh.tex", mesh.0, 0),
            file("meshes/now.mesh", mesh.0, mesh.1),
            file("textures/deeper/old.tex", MAGIC, 0),
            file("elsewhere/old.tex", MAGIC, 0),
            file("old.tex", MAGIC, 0),
        ];
        std::fs::write(cache.join("textures/short.tex"), b"MMO").unwrap();
        assert_eq!(sweep(&cache), 2);
        assert!(old.iter().all(|file| !file.exists()));
        assert!(stay.iter().all(|file| file.exists()));
        assert!(cache.join("textures/short.tex").exists());
        assert_eq!(sweep(&cache), 0);
        // A folder that is not there is no trouble.
        assert_eq!(sweep(&cache.join("nothing")), 0);
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn the_size_of_a_picture_is_read_without_its_pixels() {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 3000, 1000);
        encoder.set_color(png::ColorType::Grayscale);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![7; 3_000_000]).unwrap();
        writer.finish().unwrap();
        // The beginning of the file is enough.
        assert_eq!(picture_size(&bytes[..64]), Ok((3000, 1000)));
        assert_eq!(shrunk_size((3000, 1000), 2048), (2048, 682));
        assert_eq!(shrunk_size((3000, 1000), 0), (3000, 1000));
        let (size, pixels) = decode_picture(&bytes).unwrap();
        assert_eq!(
            (size, &pixels[..8]),
            ((3000, 1000), &[7, 7, 7, 255, 7, 7, 7, 255][..])
        );
        assert_eq!(shrink(size, &pixels, 2048).0, shrunk_size(size, 2048));
        assert!(picture_size(b"GIF89a").is_err() && decode_picture(&bytes[..64]).is_err());
        assert!(picture_is_whole(&bytes) && !picture_is_whole(&bytes[..bytes.len() - 12]));
    }

    #[test]
    fn a_worktree_shares_what_its_checkout_keeps() {
        if std::env::var_os("MMO_IMPORT_CACHE").is_some() {
            return;
        }
        let checkout = folder("shared");
        let assets = checkout.join(".claude/worktrees/one/assets");
        std::fs::create_dir_all(&assets).unwrap();
        let whole = std::path::absolute(&checkout).unwrap();
        assert_eq!(cache_beside(&assets), whole.join(".import"));
        assert_eq!(cache_beside(&checkout.join("ui")), whole.join(".import"));
        std::fs::remove_dir_all(checkout).unwrap();
    }

    #[test]
    fn a_smaller_picture_keeps_its_light_and_its_edges() {
        // Black and white stripes of one pixel, 8 by 4.
        let stripes: Vec<u8> = (0..32)
            .flat_map(|i| {
                let c = if i % 2 == 0 { 255 } else { 0 };
                [c, c, c, 255]
            })
            .collect();
        let (size, small) = shrink((8, 4), &stripes, 4);
        assert_eq!(size, (4, 2));
        for pixel in small.as_chunks::<4>().0 {
            // Half of the light, not half of the number.
            assert!(pixel[0].abs_diff(188) <= 1 && pixel[3] == 255, "{pixel:?}");
        }
        // Red beside nothing stays red, and half as solid.
        let edge = [255, 0, 0, 255, 0, 255, 0, 0];
        let (size, small) = shrink((2, 1), &edge, 1);
        assert_eq!((size, small.as_slice()), ((1, 1), &[255, 0, 0, 128][..]));
        // Not a whole number of old pixels for each new one.
        let (size, small) = shrink((3, 3), &[90; 36], 2);
        assert_eq!((size, small), ((2, 2), vec![90; 16]));
        // Small enough already.
        assert_eq!(shrink((2, 1), &edge, 2), ((2, 1), edge.to_vec()));
        assert_eq!(shrink((2, 1), &edge, 0).0, (2, 1));
    }

    #[test]
    fn blocks_are_close_to_the_picture_and_are_kept() {
        // A smooth picture, 12 by 8, and one that is not a multiple of four.
        let smooth: Vec<u8> = (0..8u32)
            .flat_map(|y| (0..12u32).flat_map(move |x| [(x * 20) as u8, (y * 30) as u8, 128, 255]))
            .collect();
        let blocks = compress(Blocks::Bc7, 12, 8, &smooth);
        assert_eq!(blocks.len(), blocks_len(Blocks::Bc7, 12, 8));
        assert_eq!(compress(Blocks::Bc7, 6, 3, &smooth[..72]).len(), 32);
        assert_eq!(levels_len(Form::Blocks(Blocks::Bc7), 12, 8, 4), 10 * 16);
        // Two numbers for each pixel, or the first of them.
        assert_eq!(compress(Blocks::Bc5, 12, 8, &smooth[..192]).len(), 6 * 16);
        assert_eq!(compress(Blocks::Bc4, 6, 3, &smooth[..36]).len(), 2 * 8);
        assert_eq!(levels_len(Form::Blocks(Blocks::Bc4), 12, 8, 2), (6 + 2) * 8);
        assert_eq!(levels_len(Form::Rg, 12, 8, 2), (96 + 24) * 2);

        let cache = folder("kept");
        assert!(kept_texture(&cache, 7).is_none());
        let bytes = [blocks.clone(), compress(Blocks::Bc7, 6, 4, &smooth[..96])].concat();
        let kept = Kept {
            form: Form::Blocks(Blocks::Bc7),
            size: (12, 8),
            count: 2,
            bytes,
        };
        keep_texture(&cache, 7, &kept);
        assert_eq!(kept_texture(&cache, 7), Some(kept));
        // A file that was cut off is not used.
        let file = kept_path(&cache, 7);
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() - 1]).unwrap();
        assert!(kept_texture(&cache, 7).is_none());
        std::fs::remove_dir_all(cache).unwrap();
    }

    /// What the graphics device makes of a block of one number: two ends
    /// and six steps between them, or four steps, 0 and 255.
    fn one_number(block: &[u8]) -> [u8; 16] {
        let (a, b) = (f32::from(block[0]), f32::from(block[1]));
        let between = |i: usize, parts: usize| {
            ((parts + 1 - i) as f32 * a + (i - 1) as f32 * b) / parts as f32
        };
        let step = |i: usize| match i {
            0 => a,
            1 => b,
            _ if block[0] > block[1] => between(i, 7),
            6 => 0.0,
            7 => 255.0,
            _ => between(i, 5),
        };
        let which = block[2..8]
            .iter()
            .rev()
            .fold(0u64, |all, byte| all << 8 | u64::from(*byte));
        std::array::from_fn(|i| step((which >> (3 * i) & 7) as usize).round() as u8)
    }

    #[test]
    fn two_numbers_stay_what_they_are() {
        // A slope in the first number and a step in the second one, which
        // would disturb each other in one block of colours.
        let pixel = |x: u32, y: u32| [(100 + x * 3 + y) as u8, if x < 2 { 20 } else { 230 }];
        let pixels: Vec<u8> = (0..4u32)
            .flat_map(|y| (0..4u32).flat_map(move |x| pixel(x, y)))
            .collect();
        let block = compress(Blocks::Bc5, 4, 4, &pixels);
        let (first, second) = (one_number(&block[..8]), one_number(&block[8..]));
        for (i, pixel) in pixels.as_chunks::<2>().0.iter().enumerate() {
            assert!(first[i].abs_diff(pixel[0]) <= 1, "{first:?}");
            assert!(second[i].abs_diff(pixel[1]) <= 1, "{second:?}");
        }
        // Flat stays exactly flat.
        let flat = compress(Blocks::Bc5, 4, 4, &[128; 32]);
        assert_eq!(one_number(&flat[..8]), [128; 16]);
        let only = compress(Blocks::Bc4, 4, 4, &pixels);
        assert_eq!(one_number(&only), first);
    }

    #[test]
    fn pictures_are_compressed_later_and_only_once() {
        let cache = folder("later");
        let smooth: Vec<u8> = (0..64u32)
            .flat_map(|i| [(i * 4) as u8, 9, 9, 255])
            .collect();
        // Many at once, and each of them twice.
        for key in 0..40 {
            for _ in 0..2 {
                keep_later(
                    &cache,
                    key,
                    Form::Blocks(Blocks::Bc7),
                    (8, 8),
                    1,
                    smooth.clone(),
                );
            }
        }
        // And one as it is.
        keep_later(&cache, 99, Form::Rgba, (8, 8), 1, smooth.clone());
        wait();
        let plain = kept_texture(&cache, 99).expect("kept after the wait");
        assert_eq!((plain.form, &plain.bytes), (Form::Rgba, &smooth));
        let made = compress(Blocks::Bc7, 8, 8, &smooth);
        for key in 0..40 {
            let kept = kept_texture(&cache, key).expect("kept after the wait");
            assert_eq!((kept.size, kept.count, &kept.bytes), ((8, 8), 1, &made));
        }
        // Nothing is left of the files they were written to first.
        let files = std::fs::read_dir(cache.join("textures")).unwrap();
        assert_eq!(files.count(), 41);
        std::fs::remove_dir_all(cache).unwrap();
    }
}
