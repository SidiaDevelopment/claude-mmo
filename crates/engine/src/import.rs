//! What is done to a file of the game between reading it and using it: a
//! picture is made smaller, compressed for the graphics device and kept in a
//! folder, so that the next run only reads the result.
//!
//! How a file is imported is written beside it only if it differs from what
//! its folder says: `stone.png.meta` beside `stone.png`. What a folder says
//! is in the `import.json` above it. `crates/engine/IMPORT.md` has the rest.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, PoisonError, RwLock};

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
    /// Kept compressed on the graphics device (BC7): a quarter of the memory,
    /// and not quite the same colours.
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
    #[serde(default)]
    texture: Option<TextureRule>,
    #[serde(default)]
    sound: Option<SoundRule>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Folders {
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

fn read_meta(file: &Path) -> Meta {
    let path = meta_path(file);
    let Ok(text) = std::fs::read_to_string(&path) else {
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
        let Ok(text) = std::fs::read_to_string(&table) else {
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
    *CACHE.write().unwrap_or_else(PoisonError::into_inner) = folder;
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

/// A picture made so small that its longer side is `max` pixels. Colours are
/// averaged as light, and what is transparent does not lend its colour.
pub fn shrink((width, height): (u32, u32), rgba: &[u8], max: u32) -> ((u32, u32), Vec<u8>) {
    let longer = width.max(height);
    if max == 0 || longer <= max || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return ((width, height), rgba.to_vec());
    }
    let scaled = |side: u32| ((u64::from(side) * u64::from(max)) / u64::from(longer)).max(1) as u32;
    let (new_width, new_height) = (scaled(width), scaled(height));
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

/// The bytes of a picture of this size as BC7 blocks.
pub(crate) fn bc7_len(width: u32, height: u32) -> usize {
    width.div_ceil(4) as usize * height.div_ceil(4) as usize * 16
}

/// One level of a picture as BC7 blocks. A side that is not a multiple of
/// four is filled up with its last pixels.
pub(crate) fn bc7(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let (wide, high) = (width.div_ceil(4) * 4, height.div_ceil(4) * 4);
    let padded;
    let pixels = if (wide, high) == (width, height) {
        rgba
    } else {
        let mut filled = Vec::with_capacity((wide * high * 4) as usize);
        for y in 0..high {
            let row = y.min(height - 1) as usize * width as usize;
            for x in 0..wide {
                let at = (row + x.min(width - 1) as usize) * 4;
                filled.extend_from_slice(&rgba[at..at + 4]);
            }
        }
        padded = filled;
        &padded
    };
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

/// Changes with how what is kept is made, so that old files are not read.
const VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"MMOI";

/// A picture that was imported before: its size, how many levels it has and
/// their blocks.
pub(crate) fn kept_texture(cache: &Path, key: u64) -> Option<((u32, u32), u32, Vec<u8>)> {
    let path = cache.join("textures").join(format!("{key:016x}.bc7"));
    let bytes = std::fs::read(path).ok()?;
    let number = |at: usize| {
        let part = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([part[0], part[1], part[2], part[3]]))
    };
    if bytes.get(..4) != Some(MAGIC) || number(4)? != VERSION {
        return None;
    }
    let (width, height, count) = (number(8)?, number(12)?, number(16)?);
    let blocks = bytes.get(20..)?.to_vec();
    (blocks.len() == levels_len(width, height, count)).then_some(((width, height), count, blocks))
}

/// The bytes of so many levels of a picture as BC7 blocks.
pub(crate) fn levels_len(mut width: u32, mut height: u32, count: u32) -> usize {
    let mut len = 0;
    for _ in 0..count {
        len += bc7_len(width, height);
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
    }
    len
}

pub(crate) fn keep_texture(
    cache: &Path,
    key: u64,
    (width, height): (u32, u32),
    count: u32,
    blocks: &[u8],
) {
    let folder = cache.join("textures");
    let mut bytes = Vec::with_capacity(blocks.len() + 20);
    bytes.extend_from_slice(MAGIC);
    for number in [VERSION, width, height, count] {
        bytes.extend(number.to_le_bytes());
    }
    bytes.extend_from_slice(blocks);
    // Written beside it first: a run that is stopped leaves no half a file.
    let path = folder.join(format!("{key:016x}.bc7"));
    let new = folder.join(format!("{key:016x}.new"));
    let written = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&new, bytes))
        .and_then(|()| std::fs::rename(&new, &path));
    if let Err(error) = written {
        tracing::warn!(file = %path.display(), %error, "cannot keep an imported picture");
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
        let blocks = bc7(12, 8, &smooth);
        assert_eq!(blocks.len(), bc7_len(12, 8));
        assert_eq!(bc7(6, 3, &smooth[..72]).len(), 32);
        assert_eq!(levels_len(12, 8, 4), (6 + 2 + 1 + 1) * 16);

        let cache = folder("kept");
        assert!(kept_texture(&cache, 7).is_none());
        let levels = [blocks.clone(), bc7(6, 4, &smooth[..96])].concat();
        keep_texture(&cache, 7, (12, 8), 2, &levels);
        assert_eq!(kept_texture(&cache, 7), Some(((12, 8), 2, levels)));
        // A file that was cut off is not used.
        let file = cache.join("textures").join(format!("{:016x}.bc7", 7));
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() - 1]).unwrap();
        assert!(kept_texture(&cache, 7).is_none());
        std::fs::remove_dir_all(cache).unwrap();
    }
}
