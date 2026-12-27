//! What a mesh's surface looks like, in main memory.

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};

use crate::import::TextureImport;
use crate::ModelError;

/// A picture in main memory: 8 bit RGBA, rows from the top. Colours are in sRGB;
/// the maps of a [`Detail`] are plain numbers.
///
/// A picture of a file ([`TextureData::of_file`]) is known by the bytes of
/// that file. Its pixels are read only when somebody asks for them: what
/// was imported before is found without them.
#[derive(Clone)]
pub struct TextureData {
    size: (u32, u32),
    from: From,
    import: TextureImport,
    /// See [`content_hash`](Self::content_hash).
    hash: OnceLock<u64>,
}

#[derive(Clone)]
enum From {
    /// Made in memory.
    Pixels(Vec<u8>),
    File(Arc<FilePicture>),
}

/// Gives the bytes of a file once more.
type Again = Box<dyn Fn() -> std::io::Result<Vec<u8>> + Send + Sync>;

/// The picture of a file whose pixels are not read yet.
struct FilePicture {
    /// For messages.
    name: PathBuf,
    /// The BLAKE3 hash of the bytes of the file.
    identity: [u8; 32],
    /// A longer side is made this small. 0: any size.
    max_size: u32,
    again: Again,
    /// With `false` if the file could not be read again: white then.
    pixels: OnceLock<(Vec<u8>, bool)>,
}

/// How many pictures of files were decoded since the program began.
static DECODED: AtomicUsize = AtomicUsize::new(0);

impl FilePicture {
    /// As large as `size` says, whatever happens.
    fn pixels(&self, size: (u32, u32)) -> &(Vec<u8>, bool) {
        self.pixels.get_or_init(|| match self.decode(size) {
            Ok(pixels) => (pixels, true),
            Err(reason) => {
                let file = self.name.display();
                tracing::warn!(%file, reason, "cannot read a picture; it is white");
                (vec![255; size.0 as usize * size.1 as usize * 4], false)
            }
        })
    }

    fn decode(&self, size: (u32, u32)) -> Result<Vec<u8>, String> {
        let bytes = (self.again)().map_err(|e| e.to_string())?;
        if *blake3::hash(&bytes).as_bytes() != self.identity {
            return Err("the file has changed since it was looked at".into());
        }
        DECODED.fetch_add(1, Ordering::Relaxed);
        let (full, pixels) = crate::import::decode_picture(&bytes)?;
        let (small, pixels) = crate::import::shrink(full, &pixels, self.max_size);
        if small != size {
            return Err("the picture is not as large as its file says".into());
        }
        Ok(pixels)
    }
}

impl PartialEq for TextureData {
    fn eq(&self, other: &Self) -> bool {
        // Whether the hash is known yet makes no difference.
        if self.size != other.size || self.import != other.import {
            return false;
        }
        match (&self.from, &other.from) {
            // Two files are the same picture if their bytes are; nothing is
            // decoded to find out.
            (From::File(one), From::File(two)) => one.identity == two.identity,
            _ => self.pixels() == other.pixels(),
        }
    }
}

/// Also lets two `Arc`s of the same picture be equal without a look at it.
impl Eq for TextureData {}

impl TextureData {
    /// `pixels` holds four bytes for each pixel.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, ModelError> {
        let expected = u64::from(width) * u64::from(height) * 4;
        if expected == 0 || pixels.len() as u64 != expected {
            return Err(ModelError::InvalidMesh(format!(
                "a texture of {width}x{height} pixels has {} bytes",
                pixels.len()
            )));
        }
        Ok(Self {
            size: (width, height),
            from: From::Pixels(pixels),
            import: TextureImport::default(),
            hash: OnceLock::new(),
        })
    }

    /// The picture of a file (PNG or JPEG) as the file wants to be imported:
    /// made smaller if it is too large, and with what it says about the rest.
    /// See [`import::texture`](crate::import::texture).
    ///
    /// `bytes` are those of the file and `file` is where it is, for its
    /// settings. Only the size is read from them here. `again` gives the
    /// same bytes once more, when the pixels are asked for; if it cannot,
    /// the picture is white.
    pub fn of_file(
        bytes: &[u8],
        file: &Path,
        again: impl Fn() -> std::io::Result<Vec<u8>> + Send + Sync + 'static,
    ) -> Result<Self, ModelError> {
        let full = crate::import::picture_size(bytes).map_err(ModelError::InvalidMesh)?;
        if full.0 == 0 || full.1 == 0 {
            return Err(ModelError::InvalidMesh("a picture without pixels".into()));
        }
        if !crate::import::picture_is_whole(bytes) {
            return Err(ModelError::InvalidMesh("the picture is cut off".into()));
        }
        let import = crate::import::texture(file);
        let picture = FilePicture {
            name: file.to_owned(),
            identity: *blake3::hash(bytes).as_bytes(),
            max_size: import.max_size,
            again: Box::new(again),
            pixels: OnceLock::new(),
        };
        Ok(Self {
            size: crate::import::shrunk_size(full, import.max_size),
            from: From::File(Arc::new(picture)),
            // The size is done with here; what goes on says how it is shown.
            import: TextureImport {
                max_size: 0,
                ..import
            },
            hash: OnceLock::new(),
        })
    }

    /// The same for a file that can be opened.
    pub fn open(file: &Path) -> Result<Self, ModelError> {
        let bytes = std::fs::read(file).map_err(|e| ModelError::InvalidMesh(e.to_string()))?;
        let again = file.to_owned();
        Self::of_file(&bytes, file, move || std::fs::read(&again))
    }

    /// How the graphics device is to keep and to show it.
    pub fn with_import(mut self, import: TextureImport) -> Self {
        self.import = import;
        self.hash = OnceLock::new();
        self
    }

    pub fn import(&self) -> TextureImport {
        self.import
    }

    /// The file it is of, if it is of one.
    pub fn file(&self) -> Option<&Path> {
        match &self.from {
            From::Pixels(_) => None,
            From::File(file) => Some(&file.name),
        }
    }

    /// One white pixel, for a [`Material`] that has only a [`Detail`].
    pub fn white() -> Arc<Self> {
        static WHITE: LazyLock<Arc<TextureData>> = LazyLock::new(|| {
            Arc::new(TextureData {
                size: (1, 1),
                from: From::Pixels(vec![255; 4]),
                import: TextureImport::default(),
                hash: OnceLock::new(),
            })
        });
        WHITE.clone()
    }

    /// Of a file: after it was made smaller.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Of a file they are read now, if they were not before: that takes
    /// long, so ask only for what is needed.
    pub fn pixels(&self) -> &[u8] {
        match &self.from {
            From::Pixels(pixels) => pixels,
            From::File(file) => &file.pixels(self.size).0,
        }
    }

    /// Whether the pixels are in memory.
    pub fn is_decoded(&self) -> bool {
        match &self.from {
            From::Pixels(_) => true,
            From::File(file) => file.pixels.get().is_some(),
        }
    }

    /// `false` if the pixels are not those of the file, which could not be
    /// read again. Reads them, like [`pixels`](Self::pixels).
    pub(crate) fn is_sound(&self) -> bool {
        match &self.from {
            From::Pixels(_) => true,
            From::File(file) => file.pixels(self.size).1,
        }
    }

    /// How many pictures of files had their pixels read since the program
    /// began. A run that finds everything imported reads none.
    pub fn decoded() -> usize {
        DECODED.load(Ordering::Relaxed)
    }

    /// Says what the picture is: of the size and all pixels, or of the bytes
    /// of its file. Calculated once: every mesh asks for it, and for a
    /// large picture in memory it takes about a millisecond.
    pub(crate) fn content_hash(&self) -> u64 {
        *self.hash.get_or_init(|| {
            let mut hasher = DefaultHasher::new();
            match &self.from {
                From::Pixels(pixels) => (self.size, pixels, self.import).hash(&mut hasher),
                From::File(file) => {
                    ("file", file.identity, self.size, self.import).hash(&mut hasher);
                }
            }
            hasher.finish()
        })
    }
}

impl fmt::Debug for TextureData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TextureData({}x{})", self.size.0, self.size.1)
    }
}

/// A textured surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// Multiplied with the vertex colours and the tint. Repeats outside 0..1.
    pub texture: Arc<TextureData>,
    /// `Some`: what has less alpha than this is a hole (leaves, fences).
    /// `None`: alpha is ignored.
    pub alpha_cutoff: Option<f32>,
    /// Up to two more textures on top of the first, for ground: earth over
    /// grass, stones over both. [`Vertex::layers`](crate::Vertex::layers) says
    /// where. Not for materials with holes or models with a skeleton, which
    /// show only the first texture.
    pub layers: Vec<Layer>,
    /// What light does on the first texture.
    pub detail: Detail,
    /// Moves the mesh by the height maps of all layers; for ground that is made
    /// of small enough triangles.
    pub displacement: Option<Displacement>,
    /// `Some`: the second of the [`layers`](Self::layers) is what steep
    /// ground shows. It is laid on from the sides instead of by
    /// [`Vertex::uv`](crate::Vertex::uv), which would stretch it there. The
    /// number is how far the uv of the other textures gets in a metre. The mesh
    /// must not be turned.
    pub cliff: Option<f32>,
}

impl Material {
    /// Matte, without holes and layers.
    pub fn new(texture: Arc<TextureData>) -> Self {
        Self {
            texture,
            alpha_cutoff: None,
            layers: Vec::new(),
            detail: Detail::default(),
            displacement: None,
            cliff: None,
        }
    }
}

/// A texture that covers parts of a [`Material`].
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub texture: Arc<TextureData>,
    /// Factor on [`Vertex::uv`](crate::Vertex::uv) for this texture: 2 shows it
    /// at half the size.
    pub scale: f32,
    /// How much its bright parts are ahead of its dark ones where the layer
    /// begins, from 0 (it fades in evenly) to about 1 (stones end one by one,
    /// and what is below fills their joints first).
    pub relief: f32,
    /// Its `metallic` is not used.
    pub detail: Detail,
}

/// What light does on a surface, apart from its colour. The default is matte
/// and smooth. `crates/engine/TEXTURES.md` describes the pictures.
///
/// Only visible with [`Effects::surface_detail`](crate::Effects::surface_detail).
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    /// Bumps that are only seen in the light.
    pub normal: Option<NormalMap>,
    /// From 0 (a mirror) to 1 (matte).
    pub roughness: f32,
    /// 1 for bare metal, else 0.
    pub metallic: f32,
    /// Factors on the two for each place, as glTF has them: green is the
    /// roughness, blue the metallic part.
    pub metallic_roughness: Option<Arc<TextureData>>,
    /// Only used for ground: by [`Layer::relief`] and [`Material::displacement`].
    pub height: Option<HeightMap>,
}

impl Default for Detail {
    fn default() -> Self {
        Self {
            normal: None,
            roughness: 1.0,
            metallic: 0.0,
            metallic_roughness: None,
            height: None,
        }
    }
}

/// Which way a surface faces at each place, in the directions of its texture:
/// red to the right, green up, blue away from it.
#[derive(Debug, Clone, PartialEq)]
pub struct NormalMap {
    pub texture: Arc<TextureData>,
    /// 1 as it is, 0 flat.
    pub scale: f32,
}

/// How high a surface is at each place, in the red channel. White is highest.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightMap {
    pub texture: Arc<TextureData>,
    /// From black to white.
    pub metres: f32,
    /// The height, from 0 to 1, that stays where the mesh is.
    pub level: f32,
}

/// Moves the vertices of a [`Material`] along their normals by its height maps,
/// so that it gets a real outline. Shadows and ambient occlusion follow. For
/// bounds and picking the mesh stays as it was made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Displacement {
    /// Distance between neighbouring vertices, in the unit of
    /// [`Vertex::uv`](crate::Vertex::uv). Anything finer in the height maps is
    /// left out, or it would flicker.
    pub spacing: f32,
    /// Metres from the camera to where it begins to get less...
    pub fade_start: f32,
    /// ...and from where on the mesh is exactly as it was made.
    pub fade_end: f32,
}

/// The triangles of a [`MeshData`](crate::MeshData) that have a texture.
#[derive(Debug, Clone, PartialEq)]
pub struct TexturedPart {
    /// Range in [`MeshData::indices`](crate::MeshData::indices).
    pub indices: Range<u32>,
    pub material: Material,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_of_the_contents() {
        let picture = |w, h, last| TextureData::new(w, h, vec![1, 2, 3, 4, 5, 6, 7, last]).unwrap();
        let one = picture(2, 1, 8);
        assert_eq!(one.content_hash(), picture(2, 1, 8).content_hash());
        assert_ne!(one.content_hash(), picture(2, 1, 9).content_hash());
        assert_ne!(one.content_hash(), picture(1, 2, 8).content_hash());
        // Only one of them knows its hash.
        assert_eq!(one, picture(2, 1, 8));
        assert_ne!(one, picture(2, 1, 9));
    }

    /// A PNG file of 4 by 2 pixels whose red is `red`.
    fn png(red: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 4, 2);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[red, 2, 3, 255].repeat(8))
            .unwrap();
        writer.finish().unwrap();
        bytes
    }

    fn of_file(bytes: &[u8], name: &str) -> TextureData {
        let again = bytes.to_vec();
        TextureData::of_file(bytes, Path::new(name), move || Ok(again.clone())).unwrap()
    }

    #[test]
    fn a_picture_of_a_file_is_known_by_its_bytes_and_read_late() {
        let (one, same, other) = (
            of_file(&png(9), "no folder/a.png"),
            of_file(&png(9), "no folder/b.png"),
            of_file(&png(8), "no folder/a.png"),
        );
        assert_eq!(one.size(), (4, 2));
        assert_eq!(one, same);
        assert_ne!(one, other);
        assert_eq!(one.content_hash(), same.content_hash());
        assert_ne!(one.content_hash(), other.content_hash());
        // How it is imported is part of what it is.
        let sharp = TextureImport {
            sharp: true,
            ..one.import()
        };
        assert_ne!(
            one.content_hash(),
            same.clone().with_import(sharp).content_hash()
        );
        assert!(!one.is_decoded() && !same.is_decoded() && !other.is_decoded());

        // The same pixels made in memory are the same picture; to see that
        // the file is read.
        let made = TextureData::new(4, 2, [9, 2, 3, 255].repeat(8)).unwrap();
        assert_eq!(one.clone().with_import(TextureImport::default()), made);
        assert!(one.is_decoded() && one.is_sound());
        assert_eq!(one.pixels(), made.pixels());
        assert!(!same.is_decoded());
    }

    #[test]
    fn a_file_that_is_gone_or_changed_gives_a_white_picture() {
        let bytes = png(9);
        let file = Path::new("no folder/a.png");
        let gone = TextureData::of_file(&bytes, file, || Err(std::io::ErrorKind::NotFound.into()));
        let changed = TextureData::of_file(&bytes, file, || Ok(png(7)));
        for picture in [gone.unwrap(), changed.unwrap()] {
            assert_eq!(picture.size(), (4, 2));
            assert_eq!(picture.pixels(), [255; 32]);
            assert!(!picture.is_sound());
        }
        let nothing = TextureData::of_file(b"no picture", file, || Ok(Vec::new()));
        assert!(nothing.is_err());
    }

    #[test]
    fn a_picture_of_a_file_is_as_small_as_its_folder_says() {
        let folder = std::env::temp_dir().join(format!("mmo-lazy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let table = r#"{"folders": [{"folder": "", "texture": {"max_size": 2, "sharp": true}}]}"#;
        std::fs::write(folder.join(crate::import::FOLDERS), table).unwrap();
        let file = folder.join("a.png");
        std::fs::write(&file, png(9)).unwrap();
        let small = TextureData::open(&file).unwrap();
        // Known before a pixel was read.
        assert_eq!((small.size(), small.is_decoded()), ((2, 1), false));
        assert!(small.import().sharp && small.import().max_size == 0);
        assert_eq!(small.pixels(), [9, 2, 3, 255].repeat(2));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
