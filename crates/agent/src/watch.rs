//! Calls back on the main queue when a file may have changed, whether it was
//! written in place or replaced by an editor's save-and-rename. Kernel events
//! through dispatch sources, so nothing polls.

use std::cell::RefCell;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_vnode, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};

const DELETE: usize = 0x1;
const WRITE: usize = 0x2;
const EXTEND: usize = 0x4;
const RENAME: usize = 0x20;

const FILE: usize = WRITE | EXTEND | DELETE | RENAME;
const FOLDER: usize = WRITE | DELETE | RENAME;

/// The folder's source sees a new file renamed into place; the file's sees
/// one written in place. A renamed-in file is a new inode, and a deleted
/// folder can come back as a new one, so both are re-armed after every
/// change. While the folder is gone, the nearest folder above it is watched
/// for it to come back.
pub struct Watch {
    path: PathBuf,
    on_change: fn(),
    folder: Option<Source>,
    file: Option<Source>,
}

struct Source(DispatchRetained<DispatchSource>);

impl Drop for Source {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Watch {
    pub fn new(path: &Path, on_change: fn()) -> Self {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut watch = Self {
            path: path.to_path_buf(),
            on_change,
            folder: None,
            file: None,
        };
        watch.rearm();
        watch
    }

    pub fn rearm(&mut self) {
        self.file = None;
        self.folder = None;
        self.file = source(&self.path, FILE, self.on_change);
        self.folder = self
            .path
            .ancestors()
            .skip(1)
            .find_map(|dir| source(dir, FOLDER, self.on_change));
    }
}

fn source(path: &Path, mask: usize, on_change: fn()) -> Option<Source> {
    let file = File::open(path).ok()?;
    let identity = |at: std::fs::Metadata| (at.dev(), at.ino());
    let watched = file.metadata().ok().map(identity);
    let fd = file.as_raw_fd() as usize;
    let source = unsafe {
        DispatchSource::new(
            &raw const _dispatch_source_type_vnode as *mut _,
            fd,
            mask,
            Some(DispatchQueue::main()),
        )
    };
    let handler = RcBlock::new(on_change);
    // Dispatch copies both blocks. The descriptor has to stay open until the
    // source is cancelled, so the cancel handler owns it.
    unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&handler)) };
    let file = RefCell::new(Some(file));
    let close = RcBlock::new(move || drop(file.borrow_mut().take()));
    unsafe { source.set_cancel_handler_with_block(RcBlock::as_ptr(&close)) };
    source.resume();
    // Deleted between the open and the resume, the event was missed: the
    // source is watching something no longer at the path. Checked only now
    // that the source is live, so a change from here on is seen either way.
    let at_path = std::fs::metadata(path).ok().map(identity);
    if watched.is_none() || watched != at_path {
        source.cancel();
        return None;
    }
    Some(Source(source))
}
