//! Files held at the notch on their way somewhere else. Dropped on the
//! notch, an item waits in transit, shown in a sliver under it, until it is
//! dragged out once. A pinned item stays, in the panel's Shelf tab, until
//! it is unpinned or removed. The shelf keeps where each file is, not a
//! copy; only what arrived without a file of its own (an image from a
//! browser, a promised file) is saved, in a folder of its own under
//! `Shelf/`. Removing the item deletes it; using it leaves it a while for
//! whatever it was dropped on to finish reading it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How long a used item's saved file stays for what it was dropped on.
const SWEEP_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub path: PathBuf,
    #[serde(default)]
    pub pinned: bool,
    /// Saved by Peal for this item, so removing the item deletes it.
    #[serde(default)]
    pub kept: bool,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    items: Vec<Item>,
    #[serde(default)]
    next: u64,
    /// At most this many wait in transit, where the sliver grows a tile for
    /// each; past the pinned limit, pinning waits until one is unpinned or
    /// removed. From the settings, not the saved shelf.
    #[serde(skip)]
    limits: crate::config::ShelfConfig,
    /// The saved shelf was there but couldn't be read, so what it held isn't
    /// known: nothing in `Shelf/` is swept.
    #[serde(skip)]
    unread: bool,
}

impl Shelf {
    /// The shelf as it was saved, without items whose file has gone.
    pub fn load() -> Self {
        let mut shelf = file().map(|path| Self::read(&path)).unwrap_or_default();
        if shelf.prune() {
            shelf.save();
        }
        shelf.sweep();
        shelf
    }

    fn read(path: &Path) -> Self {
        let unread = Shelf {
            unread: true,
            ..Default::default()
        };
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(unread),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Shelf::default(),
            Err(_) => unread,
        }
    }

    pub fn save(&self) {
        let Some(path) = file() else { return };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        // Written aside and renamed over, so a quit mid-write can't leave a
        // file that loads as an empty shelf.
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let aside = path.with_extension("json.new");
            if fs::write(&aside, json).is_ok() {
                let _ = fs::rename(&aside, &path);
            }
        }
    }

    /// Waiting to be used once, oldest first.
    pub fn transit(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| !item.pinned)
    }

    pub fn pinned(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.pinned)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn has_room(&self) -> bool {
        self.transit().count() < self.limits.in_transit
    }

    pub fn can_pin(&self) -> bool {
        self.pinned().count() < self.limits.pinned
    }

    pub fn in_transit_max(&self) -> usize {
        self.limits.in_transit
    }

    pub fn set_limits(&mut self, limits: crate::config::ShelfConfig) {
        self.limits = limits;
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Puts a file in transit. Not when the shelf already holds that file,
    /// nor when transit is full; a kept file that isn't taken is deleted.
    pub fn add(&mut self, path: PathBuf, kept: bool) -> bool {
        if self.items.iter().any(|item| item.path == path) || !self.has_room() {
            if kept {
                forget(&path);
            }
            return false;
        }
        self.next += 1;
        self.items.push(Item {
            id: self.next,
            path,
            pinned: false,
            kept,
        });
        true
    }

    pub fn remove(&mut self, id: u64) {
        let Some(at) = self.items.iter().position(|item| item.id == id) else {
            return;
        };
        let item = self.items.remove(at);
        if item.kept {
            forget(&item.path);
        }
    }

    /// Dragged out and dropped somewhere: used, so it leaves, unless pinned.
    /// A file Peal saved stays on disk for now: Finder copies, and a browser
    /// uploads, after the drop has ended. `sweep` deletes it later.
    pub fn used(&mut self, id: u64) {
        let Some(item) = self.get(id).filter(|item| !item.pinned) else {
            return;
        };
        // Its folder's age is what `sweep` goes by: from now, not from when
        // it was dropped on the shelf.
        if item.kept
            && let Some(dir) = item.path.parent()
            && let Ok(dir) = fs::File::open(dir)
        {
            let _ = dir.set_modified(std::time::SystemTime::now());
        }
        self.items.retain(|item| item.id != id);
    }

    /// Deletes the folders Peal saved files in that no item holds any more,
    /// once they're old enough that nothing can still be reading them, or
    /// waiting on a promised file to arrive in them.
    pub fn sweep(&self) {
        if self.unread {
            return;
        }
        let Some(shelf) = support().map(|dir| dir.join("Shelf")) else {
            return;
        };
        let Ok(entries) = fs::read_dir(&shelf) else {
            return;
        };
        // The drop's own folder, however deep a promised file landed in it.
        let held: Vec<PathBuf> = self
            .items
            .iter()
            .filter(|item| item.kept)
            .filter_map(|item| item.path.strip_prefix(&shelf).ok()?.components().next())
            .map(|first| shelf.join(first))
            .collect();
        for dir in entries.flatten().map(|entry| entry.path()) {
            let old = fs::metadata(&dir)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > SWEEP_AFTER);
            if old && dir.is_dir() && !held.contains(&dir) {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }

    /// Unpinning puts the item back in transit only if there's room there.
    pub fn set_pinned(&mut self, id: u64, pinned: bool) -> bool {
        let allowed = if pinned {
            self.can_pin()
        } else {
            self.has_room()
        };
        match self.items.iter_mut().find(|item| item.id == id) {
            Some(item) if item.pinned != pinned && allowed => {
                item.pinned = pinned;
                true
            }
            _ => false,
        }
    }

    /// Drops items whose file was moved or deleted since. True if any went.
    /// Only a file known to be gone from a folder that is still there: one
    /// that can't be looked at just now (a volume not mounted yet after
    /// waking, a folder the system won't open) stays.
    pub fn prune(&mut self) -> bool {
        let before = self.items.len();
        self.items.retain(|item| {
            let folder_here = item
                .path
                .parent()
                .is_some_and(|folder| folder.try_exists().unwrap_or(false));
            !(folder_here && matches!(item.path.try_exists(), Ok(false)))
        });
        self.items.len() != before
    }
}

fn support() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/Peal"))
}

fn file() -> Option<PathBuf> {
    Some(support()?.join("shelf.json"))
}

/// A new folder for what one drop brought without a file of its own, so
/// its name can be the one it came with.
pub fn kept_dir() -> Option<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let dir = support()?.join("Shelf").join(nanos.to_string());
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// A file in a temporary folder (a screenshot's thumbnail, an app's drag
/// export) is gone once its app tidies up, so the shelf keeps its own: a
/// hard link where it can, which costs nothing, else a copy. True with the
/// path when Peal now holds it.
pub fn hold_temporary(path: PathBuf) -> (PathBuf, bool) {
    let temporary = [
        "/private/var/folders/",
        "/var/folders/",
        "/private/tmp/",
        "/tmp/",
    ]
    .iter()
    .any(|dir| path.starts_with(dir));
    if !temporary {
        return (path, false);
    }
    hold_in(path, kept_dir)
}

fn hold_in(path: PathBuf, dir: impl FnOnce() -> Option<PathBuf>) -> (PathBuf, bool) {
    let Some(name) = path.file_name().filter(|_| path.is_file()) else {
        return (path, false);
    };
    let Some(kept) = dir().map(|dir| dir.join(name)) else {
        return (path, false);
    };
    if fs::hard_link(&path, &kept).is_ok() || fs::copy(&path, &kept).is_ok() {
        (kept, true)
    } else {
        forget(&kept);
        (path, false)
    }
}

/// Deletes a file Peal saved, and the folder it was saved in once empty.
fn forget(path: &Path) {
    let _ = fs::remove_file(path).or_else(|_| fs::remove_dir_all(path));
    if let Some(dir) = path.parent() {
        let _ = fs::remove_dir(dir);
    }
}

/// What an item is, for the line under its name: a folder, or the file's
/// kind and size.
pub fn describe(path: &Path) -> String {
    let Ok(meta) = fs::metadata(path) else {
        return "Missing".to_string();
    };
    if meta.is_dir() {
        return "Folder".to_string();
    }
    let kind = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_uppercase())
        .unwrap_or_else(|| "File".to_string());
    format!("{kind} · {}", size(meta.len()))
}

fn size(bytes: u64) -> String {
    const KB: f64 = 1000.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} bytes")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

/// Pictures show as themselves; anything else as its Finder icon.
pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "heic" | "tif" | "tiff" | "webp" | "bmp"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cant_be_looked_at_stays_and_a_deleted_one_goes() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, paths) = files(2);
        let mut shelf = Shelf::default();
        shelf.add(paths[0].clone(), false);
        shelf.add(paths[1].clone(), false);
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o000)).unwrap();
        let pruned = shelf.prune();
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!pruned);
        assert_eq!(shelf.transit().count(), 2);
        fs::remove_file(&paths[1]).unwrap();
        assert!(shelf.prune());
        assert_eq!(shelf.transit().count(), 1);
    }

    #[test]
    fn a_temporary_file_is_held_by_the_shelf_and_outlives_its_app_tidying_up() {
        let (from, paths) = files(1);
        let into = from.0.join("kept");
        fs::create_dir(&into).unwrap();
        let (held, kept) = hold_in(paths[0].clone(), || Some(into.clone()));
        assert!(kept);
        assert_eq!(held, into.join("f0.txt"));
        fs::remove_file(&paths[0]).unwrap();
        assert_eq!(fs::read_to_string(&held).unwrap(), "x");
        assert_eq!(
            hold_in(into.clone(), || Some(from.0.clone())),
            (into, false)
        );
        let elsewhere = PathBuf::from("/Users/me/Desktop/a.png");
        assert_eq!(hold_temporary(elsewhere.clone()), (elsewhere, false));
    }

    fn files(n: usize) -> (tempdir::Dir, Vec<PathBuf>) {
        let dir = tempdir::Dir::new();
        let paths = (0..n)
            .map(|i| {
                let path = dir.0.join(format!("f{i}.txt"));
                fs::write(&path, "x").unwrap();
                path
            })
            .collect();
        (dir, paths)
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "peal-shelf-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Dir(path)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn a_shelf_that_cant_be_read_is_not_an_empty_one() {
        let (dir, _) = files(0);
        let path = dir.0.join("shelf.json");
        assert!(!Shelf::read(&path).unread, "none saved yet");
        fs::write(&path, "{").unwrap();
        assert!(Shelf::read(&path).unread);
        fs::write(&path, r#"{"items":[],"next":3}"#).unwrap();
        assert!(!Shelf::read(&path).unread);
    }

    #[test]
    fn transit_holds_four_and_never_the_same_file_twice() {
        let (_dir, paths) = files(5);
        let mut shelf = Shelf::default();
        for path in &paths[..4] {
            assert!(shelf.add(path.clone(), false));
        }
        assert!(!shelf.add(paths[4].clone(), false), "full");
        assert!(!shelf.add(paths[0].clone(), false), "already held");
        assert_eq!(shelf.transit().count(), 4);
    }

    #[test]
    fn an_item_is_used_once_unless_pinned() {
        let (_dir, paths) = files(2);
        let mut shelf = Shelf::default();
        shelf.add(paths[0].clone(), false);
        shelf.add(paths[1].clone(), false);
        let (a, b) = (shelf.items[0].id, shelf.items[1].id);
        assert!(shelf.set_pinned(b, true));
        shelf.used(a);
        shelf.used(b);
        assert!(shelf.get(a).is_none());
        assert!(shelf.get(b).is_some_and(|item| item.pinned));
        // Pinning frees a place in transit.
        assert!(shelf.has_room());
    }

    #[test]
    fn unpinning_needs_room_in_transit() {
        let (_dir, paths) = files(5);
        let mut shelf = Shelf::default();
        shelf.add(paths[0].clone(), false);
        let pinned = shelf.items[0].id;
        shelf.set_pinned(pinned, true);
        for path in &paths[1..5] {
            shelf.add(path.clone(), false);
        }
        assert!(!shelf.set_pinned(pinned, false));
        assert!(shelf.get(pinned).is_some_and(|item| item.pinned));
    }

    #[test]
    fn a_kept_file_goes_with_its_item_and_a_moved_one_drops_off() {
        let (_dir, paths) = files(2);
        let mut shelf = Shelf::default();
        shelf.add(paths[0].clone(), true);
        shelf.add(paths[1].clone(), false);
        let kept = shelf.items[0].id;
        shelf.remove(kept);
        assert!(!paths[0].exists(), "Peal's own copy is deleted");
        fs::remove_file(&paths[1]).unwrap();
        assert!(shelf.prune());
        assert!(shelf.is_empty());
    }

    #[test]
    fn a_used_kept_file_stays_on_disk_for_what_it_was_dropped_on() {
        let (_dir, paths) = files(1);
        let mut shelf = Shelf::default();
        shelf.add(paths[0].clone(), true);
        shelf.used(shelf.items[0].id);
        assert!(shelf.is_empty());
        assert!(paths[0].exists());
    }

    #[test]
    fn sizes_read_as_finder_shows_them() {
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(2_400_000), "2.4 MB");
        assert!(is_picture(Path::new("/tmp/Screenshot 12.24.PNG")));
        assert!(!is_picture(Path::new("/tmp/spec.pdf")));
    }
}
