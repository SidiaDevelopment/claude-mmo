//! Where the files under `assets` come from, and which of them are in use.
//! Nothing else in the client opens one of them.
//!
//! A file that is in the folder is read from there. One that is not comes
//! out of the bundles, if there are any: in `bundles` beside the folder, or
//! where `--bundles` says. See `crates/bundle/BUNDLES.md`.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{bail, Context as _};
use bundle::Bundles;
use engine::{
    load_animated_gltf_from, load_gltf_from, load_gltf_marks_from, AnimatedModelData, Beside, Mark,
    MeshData, ModelError, Pictures, Sound, SoundError, TextureData,
};

/// The bundles `--bundles` named, for every [`Files`] that is made after.
static GIVEN: Mutex<Option<Arc<Bundles>>> = Mutex::new(None);

/// Where folders were taken out of the bundles, see [`unpack`].
static UNPACKED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Takes the folder `name` out of a set of bundles into `into/name`, as files: for
/// what reads and lists its folder by itself (the interface, the effects, the game
/// data). Call it at every start: what is there already and is as it was packed
/// stays, so it costs reading these files once. `None`: the set has no such folder.
///
/// From then on [`Reader::path`] finds there what is not in the folder of the assets.
pub fn unpack(bundles: &Path, name: &str, into: &Path) -> anyhow::Result<Option<PathBuf>> {
    let set = Bundles::open(bundles)
        .with_context(|| format!("cannot open the bundles in {}", bundles.display()))?;
    let (files, written) = set
        .unpack(name, into)
        .with_context(|| format!("cannot take {name} out of the bundles"))?;
    if files == 0 {
        return Ok(None);
    }
    tracing::info!(name, files, written, "taken out of the bundles");
    *UNPACKED.lock().unwrap_or_else(PoisonError::into_inner) = Some(into.to_owned());
    Ok(Some(into.join(name)))
}

/// The folder in a set of bundles that holds what was imported ahead of
/// time: `mmo-bundle pack assets OUT --with import=.import`.
const IMPORTED: &str = "import";

/// Lets the engine find in the bundles what it looks for in folders: how
/// files are imported, and what was imported ahead of time.
struct Packed {
    root: PathBuf,
    bundles: Arc<Bundles>,
}

impl engine::import::Packed for Packed {
    fn settings(&self, file: &Path) -> Option<Vec<u8>> {
        let inside = file.strip_prefix(&self.root).ok()?;
        let asset = inside.to_string_lossy().replace('\\', "/");
        self.bundles.read(&asset).ok()
    }

    fn has_kept(&self, name: &str) -> bool {
        self.bundles.has(&format!("{IMPORTED}/{name}"))
    }

    fn kept(&self, name: &str) -> Option<Vec<u8>> {
        let path = format!("{IMPORTED}/{name}");
        let read = self.bundles.read(&path);
        if let Err(error) = &read {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::warn!(path, %error, "cannot read what was imported from the bundles");
            }
        }
        read.ok()
    }
}

/// `name` as a model in `folder` writes it, as a path under `assets`.
fn beside(folder: &str, name: &str) -> String {
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// The folder with the assets. Needs no window, and threads may share it.
pub struct Files {
    root: PathBuf,
    /// Where a file comes from that is not in the folder.
    bundles: Option<Arc<Bundles>>,
    /// Those of the models: many are painted with the same few.
    pictures: Pictures,
    /// How many readers use each file, by its path under `assets`.
    used: Mutex<HashMap<String, usize>>,
}

impl Files {
    /// Takes what is not in the folder of the assets from this set of
    /// bundles, in every `Files` made from now on. Without this call they
    /// look for `bundles` beside their folder.
    pub fn use_bundles(folder: &Path) -> anyhow::Result<()> {
        let bundles = Bundles::open(folder)
            .with_context(|| format!("cannot open the bundles in {}", folder.display()))?;
        *GIVEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(bundles));
        Ok(())
    }

    pub fn new(root: impl Into<PathBuf>) -> Arc<Self> {
        let root = root.into();
        let given = GIVEN.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let bundles = given.or_else(|| {
            // Beside the folder, if somebody packed a set there.
            let folder = root.parent().unwrap_or(Path::new("")).join("bundles");
            if !folder.join(bundle::MANIFEST).is_file() {
                return None;
            }
            match Bundles::open(&folder) {
                Ok(bundles) => Some(Arc::new(bundles)),
                Err(error) => {
                    let folder = folder.display();
                    tracing::warn!(%folder, %error, "cannot open the bundles; going on without");
                    None
                }
            }
        });
        Self::with(root, bundles)
    }

    fn with(root: PathBuf, bundles: Option<Arc<Bundles>>) -> Arc<Self> {
        if let Some(bundles) = &bundles {
            let packed = Packed {
                root: root.clone(),
                bundles: bundles.clone(),
            };
            engine::import::set_packed(Some(Arc::new(packed)));
        }
        Arc::new(Self {
            root,
            bundles,
            pictures: Pictures::default(),
            used: Mutex::default(),
        })
    }

    /// Where an asset is as a file, or would be: a file in a bundle is
    /// named like this too, in messages and for how it is imported.
    fn file(&self, asset: &str) -> PathBuf {
        self.root.join(asset)
    }

    /// The bytes of an asset. This is the one place where a path under
    /// `assets` becomes a file: the one in the folder, else the one in the
    /// bundles.
    fn bytes(&self, asset: &str) -> io::Result<Vec<u8>> {
        match (std::fs::read(self.file(asset)), &self.bundles) {
            (Err(error), Some(bundles)) if error.kind() == io::ErrorKind::NotFound => {
                bundles.read(asset)
            }
            (read, _) => read,
        }
    }

    fn read(&self, asset: &str) -> anyhow::Result<Vec<u8>> {
        self.bytes(asset)
            .with_context(|| format!("cannot read {}", self.file(asset).display()))
    }

    fn exists(&self, asset: &str) -> bool {
        self.file(asset).is_file() || self.bundles.as_ref().is_some_and(|b| b.has(asset))
    }

    /// The bytes of a model and what gives the files it names.
    fn model(self: &Arc<Self>, asset: &str) -> Result<(Vec<u8>, Beside), ModelError> {
        let bytes = self.bytes(asset).map_err(|error| ModelError::Unsupported {
            path: self.file(asset),
            reason: error.to_string(),
        })?;
        let folder = asset.rsplit_once('/').map_or("", |(folder, _)| folder);
        let (files, folder) = (self.clone(), folder.to_owned());
        let named: Beside = Arc::new(move |name| files.bytes(&beside(&folder, name)));
        Ok((bytes, named))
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
        let (bytes, beside) = self.files.model(asset)?;
        let file = self.files.file(asset);
        load_gltf_from(&bytes, &file, &beside, &self.files.pictures)
    }

    /// The empty nodes of a model; see [`engine::load_gltf_marks`].
    pub fn marks(&self, asset: &str) -> Result<Vec<Mark>, ModelError> {
        self.note(asset);
        let (bytes, beside) = self.files.model(asset)?;
        load_gltf_marks_from(&bytes, &self.files.file(asset), &beside)
    }

    /// A model with its skeleton and clips; see [`engine::load_animated_gltf`].
    pub fn animated(&self, asset: &str) -> Result<AnimatedModelData, ModelError> {
        self.note(asset);
        let (bytes, beside) = self.files.model(asset)?;
        load_animated_gltf_from(&bytes, &self.files.file(asset), &beside)
    }

    /// A `.wav` file.
    pub fn sound(&self, asset: &str) -> Result<Sound, SoundError> {
        self.note(asset);
        let file = self.files.file(asset);
        let bytes = self.files.bytes(asset).map_err(|error| SoundError {
            path: file.clone(),
            reason: error.to_string(),
        })?;
        Sound::from_bytes(bytes, file)
    }

    /// A PNG file that no model refers to, grey or coloured. It is imported as
    /// the file says. Its pixels are only read when somebody asks for them.
    pub fn picture(&self, asset: &str) -> anyhow::Result<Arc<TextureData>> {
        let bytes = self.bytes(asset)?;
        let file = self.files.file(asset);
        let (files, again) = (self.files.clone(), asset.to_owned());
        let texture = TextureData::of_file(&bytes, &file, move || files.bytes(&again));
        let texture = texture.with_context(|| format!("cannot read {}", file.display()))?;
        Ok(Arc::new(texture))
    }

    /// For what still opens its files by itself: the library of the effects and
    /// their pictures. The file counts as used. Such files have to be in the
    /// folder, or in one that [`unpack`] took out of the bundles.
    pub fn path(&self, asset: &str) -> PathBuf {
        self.note(asset);
        let file = self.files.file(asset);
        if file.exists() {
            return file;
        }
        let unpacked = UNPACKED.lock().unwrap_or_else(PoisonError::into_inner);
        let unpacked = unpacked.as_ref().map(|folder| folder.join(asset));
        unpacked.filter(|file| file.exists()).unwrap_or(file)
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
    use crate::testing;

    const SOUND: &str = "sounds/click.wav";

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
    fn what_is_not_in_the_folder_comes_out_of_the_bundles() {
        let assets = testing::assets();
        let loose = Reader::new(&Files::new(&assets));
        let barrel = loose.shape("models/barrel.glb").unwrap();

        // Which pictures the barrel names.
        let named = Arc::new(Mutex::new(BTreeSet::new()));
        let noting: Beside = Arc::new({
            let (named, folder) = (named.clone(), assets.join("models"));
            move |name: &str| {
                named.lock().unwrap().insert(beside("models", name));
                std::fs::read(folder.join(name))
            }
        });
        let file = assets.join("models/barrel.glb");
        let model = std::fs::read(&file).unwrap();
        load_gltf_from(&model, &file, &noting, &Pictures::default()).unwrap();
        let named = named.lock().unwrap().clone();
        let picture = named.first().expect("the barrel names a picture").clone();

        // These, the barrel, a sound and what folders are like, packed.
        let more = ["models/barrel.glb", "import.json", SOUND].map(str::to_owned);
        let files = named.into_iter().chain(more);
        let files = files.map(|asset| (asset.clone(), assets.join(asset)));
        let out = std::env::temp_dir().join(format!("mmo-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        bundle::pack(&files.collect(), &out).unwrap();
        let empty = out.join("assets");
        std::fs::create_dir_all(empty.join("models")).unwrap();
        let bundles = Arc::new(Bundles::open(&out).unwrap());
        let packed = Reader::new(&Files::with(empty.clone(), Some(bundles)));

        assert!(packed.exists("models/barrel.glb") && !packed.exists("models/nothing.glb"));
        // The same mesh, with pictures that are the same files and are
        // imported the same way, which `import.json` says.
        assert_eq!(packed.shape("models/barrel.glb").unwrap(), barrel);
        let marks = |reader: &Reader| reader.marks("models/barrel.glb").unwrap();
        assert_eq!(marks(&packed), marks(&loose));
        packed.sound(SOUND).unwrap();
        let (one, two) = (
            packed.picture(&picture).unwrap(),
            loose.picture(&picture).unwrap(),
        );
        assert_eq!(one, two);
        assert!(!one.is_decoded(), "nobody asked for its pixels");
        assert_eq!(one.pixels(), two.pixels());
        let missing = packed.shape("models/nothing.glb").unwrap_err();
        assert!(missing.to_string().contains("nothing.glb"), "{missing}");

        // A file in the folder wins over the one in the bundle.
        std::fs::write(empty.join("models/barrel.glb"), b"no model").unwrap();
        assert!(packed.shape("models/barrel.glb").is_err());
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn a_model_names_its_files_from_its_own_folder() {
        assert_eq!(beside("models", "textures/a.png"), "models/textures/a.png");
        assert_eq!(
            beside("models/town", "../textures/a.png"),
            "models/textures/a.png"
        );
        assert_eq!(beside("", "./a.bin"), "a.bin");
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
