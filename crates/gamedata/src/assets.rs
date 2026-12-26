//! Everything that is identified by an [`AssetId`], over all kinds: components of maps and
//! of the interface, pieces of stories, and effects. Each kind is read and checked where it
//! belongs; this only sees to it that no id is there twice.

use std::path::Path;

use ids::asset::{file_in, files, AssetId, Claimed};
use serde::Deserialize;

/// Where they are, and the ending of their files. The first two are in the folder `data`,
/// the others in `assets`.
const IN_DATA: [(&str, &str); 2] = [("maps/components", "component"), ("stories/pieces", "json")];
const IN_ASSETS: [(&str, &str); 2] = [("ui/components", "component"), ("vfx", "vfx")];

/// Err: two files have the same id, or a folder cannot be read. A file without a readable id
/// is passed over: whoever loads it says what is wrong with it.
pub fn check(data: &Path, assets: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Head {
        id: AssetId,
    }
    let mut claimed = Claimed::default();
    let kinds = IN_DATA.map(|kind| (data, kind));
    let kinds = kinds
        .into_iter()
        .chain(IN_ASSETS.map(|kind| (assets, kind)));
    for (root, (folder, ending)) in kinds {
        let failed = |path: &Path, e| format!("cannot read {}: {e}", path.display());
        let folder = root.join(folder);
        for path in files(&folder, ending).map_err(|e| failed(&folder, e))? {
            let text = std::fs::read(&path).map_err(|e| failed(&path, e))?;
            if let Ok(head) = serde_json::from_slice::<Head>(&text) {
                claimed.claim(head.id, &file_in(root, &path))?;
            }
        }
    }
    Ok(())
}
