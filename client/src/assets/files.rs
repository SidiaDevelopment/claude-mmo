//! Where the files under `assets` come from, and which of them are in use.
//! Nothing else in the client opens one of them.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{bail, Context as _};
use engine::{
    load_animated_gltf, load_gltf_marks, load_gltf_sharing, AnimatedModelData, Mark, MeshData,
    ModelError, Pictures, Sound, SoundError, TextureData,
};

/// The folder with the assets. Needs no window, and threads may share it.
pub struct Files {
    root: PathBuf,
    /// Those of the models: many are painted with the same few.
    pictures: Pictures,
    /// How many readers use each file, by its path under `assets`.
    used: Mutex<HashMap<String, usize>>,
}

impl Files {
    pub fn new(root: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            root: root.into(),
            pictures: Pictures::default(),
            used: Mutex::default(),
        })
    }

    /// The file of an asset. This and [`Self::read`] are the two places where a
    /// path under `assets` becomes a file: what comes out of a bundle one day
    /// changes here.
    fn file(&self, asset: &str) -> PathBuf {
        self.root.join(asset)
    }

    fn read(&self, asset: &str) -> anyhow::Result<Vec<u8>> {
        let file = self.file(asset);
        std::fs::read(&file).with_context(|| format!("cannot read {}", file.display()))
    }

    fn exists(&self, asset: &str) -> bool {
        self.file(asset).is_file()
    }

    /// Every file that somebody uses, with the number of its users, in the
    /// order of the paths. This is what would be loaded again if a file changed.
    pub fn in_use(&self) -> Vec<(String, usize)> {
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all: Vec<_> = used.iter().map(|(path, n)| (path.clone(), *n)).collect();
        all.sort();
        all
    }

    /// Lets go of the pictures of models that are gone. Call it when a map was left.
    pub fn forget_unused(&self) {
        self.pictures.forget_unused();
    }

    /// How many pictures of models are kept.
    pub fn pictures(&self) -> usize {
        self.pictures.len()
    }

    fn begin(&self, asset: &str) {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used.entry(asset.to_owned()).or_default() += 1;
    }

    fn end(&self, asset: &str) {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(users) = used.get_mut(asset) {
            *users -= 1;
            if *users == 0 {
                used.remove(asset);
            }
        }
    }
}

/// Reads files for one user, and remembers which: whoever makes something of
/// a file keeps the reader beside it, and with the reader the files are no
/// longer in use. Threads may share one.
pub struct Reader {
    files: Arc<Files>,
    read: Mutex<BTreeSet<String>>,
}

impl Reader {
    pub fn new(files: &Arc<Files>) -> Self {
        Self {
            files: files.clone(),
            read: Mutex::default(),
        }
    }

    fn note(&self, asset: &str) {
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        if read.insert(asset.to_owned()) {
            self.files.begin(asset);
        }
    }

    /// Counts a file as used that somebody else has read for this user.
    pub fn uses(&self, asset: &str) {
        self.note(asset);
    }

    /// Whether there is such a file. Asking is not using.
    pub fn exists(&self, asset: &str) -> bool {
        self.files.exists(asset)
    }

    pub fn bytes(&self, asset: &str) -> anyhow::Result<Vec<u8>> {
        self.note(asset);
        self.files.read(asset)
    }

    pub fn text(&self, asset: &str) -> anyhow::Result<String> {
        let bytes = self.bytes(asset)?;
        String::from_utf8(bytes).with_context(|| format!("{asset} is no text"))
    }

    /// A model as one mesh; see [`engine::load_gltf`].
    pub fn shape(&self, asset: &str) -> Result<MeshData, ModelError> {
        self.note(asset);
        // The engine opens the model and the pictures beside it by itself.
        load_gltf_sharing(self.files.file(asset), &self.files.pictures)
    }

    /// The empty nodes of a model; see [`engine::load_gltf_marks`].
    pub fn marks(&self, asset: &str) -> Result<Vec<Mark>, ModelError> {
        self.note(asset);
        load_gltf_marks(self.files.file(asset))
    }

    /// A model with its skeleton and clips; see [`engine::load_animated_gltf`].
    pub fn animated(&self, asset: &str) -> Result<AnimatedModelData, ModelError> {
        self.note(asset);
        load_animated_gltf(self.files.file(asset))
    }

    /// A `.wav` file.
    pub fn sound(&self, asset: &str) -> Result<Sound, SoundError> {
        self.note(asset);
        Sound::load(self.files.file(asset))
    }

    /// A PNG file that no model refers to, grey or coloured. It is imported as
    /// the file says.
    pub fn picture(&self, asset: &str) -> anyhow::Result<Arc<TextureData>> {
        let bytes = self.bytes(asset)?;
        let file = self.files.file(asset);
        let texture = decode_png(&bytes).and_then(|(width, height, pixels)| {
            Ok(TextureData::imported(width, height, pixels, &file)?)
        });
        let texture = texture.with_context(|| format!("cannot read {}", file.display()))?;
        Ok(Arc::new(texture))
    }

    /// For what still opens its files by itself: the library of the effects and
    /// their pictures. The file counts as used.
    pub fn path(&self, asset: &str) -> PathBuf {
        self.note(asset);
        self.files.file(asset)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let read = self.read.get_mut().unwrap_or_else(PoisonError::into_inner);
        for asset in read.iter() {
            self.files.end(asset);
        }
    }
}

impl Files {
    /// Forgets the decoded pictures of models whose files have changed, so
    /// that the next model reads them again. `changed` is asked with paths
    /// under `assets`.
    pub fn forget_pictures(&self, changed: impl Fn(&str) -> bool) {
        self.pictures.forget_changed(|file| {
            super::watch::below(&self.root, file).is_some_and(|asset| changed(&asset))
        });
    }
}

impl Reader {
    /// The files this one has read, in the order of their paths.
    pub fn files_read(&self) -> Vec<String> {
        let read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.iter().cloned().collect()
    }
}

/// Width, height and RGBA of a PNG file, grey or coloured.
pub fn decode_png(png: &[u8]) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let size = reader.output_buffer_size().context("too large")?;
    let mut data = vec![0; size];
    let info = reader.next_frame(&mut data)?;
    data.truncate(info.buffer_size());
    let pixels = match info.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::Rgb => {
            let pixels = data.as_chunks::<3>().0.iter();
            pixels.flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect()
        }
        png::ColorType::Grayscale => data.iter().flat_map(|c| [*c, *c, *c, 255]).collect(),
        other => bail!("{other:?} instead of RGB or grey"),
    };
    Ok((info.width, info.height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn a_file_is_in_use_as_long_as_a_reader_has_read_it() {
        let files = Files::new(testing::assets());
        let (one, two) = (Reader::new(&files), Reader::new(&files));
        one.shape("models/barrel.glb").unwrap();
        // Twice by the same one is once.
        one.marks("models/barrel.glb").unwrap();
        two.shape("models/barrel.glb").unwrap();
        two.picture("models/textures/ground_grass.png").unwrap();
        let used = |files: &Files| files.in_use();
        assert_eq!(
            used(&files),
            [
                ("models/barrel.glb".to_owned(), 2),
                ("models/textures/ground_grass.png".to_owned(), 1)
            ]
        );
        drop(two);
        assert_eq!(used(&files), [("models/barrel.glb".to_owned(), 1)]);
        drop(one);
        assert_eq!(used(&files), []);
    }

    #[test]
    fn pictures_of_models_that_are_gone_are_forgotten() {
        let files = Files::new(testing::assets());
        let reader = Reader::new(&files);
        let barrel = reader.shape("models/barrel.glb").unwrap();
        let kept = files.pictures();
        assert!(kept > 0, "the barrel has a texture");
        files.forget_unused();
        assert_eq!(files.pictures(), kept, "the barrel still uses them");
        drop(barrel);
        files.forget_unused();
        assert_eq!(files.pictures(), 0);
    }

    #[test]
    fn pictures_are_readable_and_a_missing_file_is_named() {
        let reader = Reader::new(&Files::new(testing::assets()));
        let grass = reader.picture("models/textures/ground_grass.png").unwrap();
        assert_eq!(grass.size(), (1024, 1024));
        let missing = reader.picture("models/textures/no such file.png");
        assert!(format!("{:#}", missing.unwrap_err()).contains("no such file.png"));
        assert!(reader.exists("models/barrel.glb") && !reader.exists("models/nothing.glb"));
    }
}
