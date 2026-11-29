//! Calls back on the main queue when a file may have changed, whether it was
//! written in place or replaced by an editor's save-and-rename. Kernel events
//! through dispatch sources, so nothing polls.

use std::cell::RefCell;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_vnode, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};

const DELETE: usize = 0x1;
const WRITE: usize = 0x2;
const EXTEND: usize = 0x4;
const RENAME: usize = 0x20;

/// The folder's source sees a new file renamed into place; the file's sees
/// one written in place. A renamed-in file is a new inode, so the file's
/// source is re-armed after every change.
pub struct Watch {
    path: PathBuf,
    on_change: fn(),
    _folder: Option<Source>,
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
        let folder = path.parent().and_then(|dir| {
            std::fs::create_dir_all(dir).ok()?;
            source(dir, WRITE, on_change)
        });
        Self {
            path: path.to_path_buf(),
            on_change,
            _folder: folder,
            file: source(path, WRITE | EXTEND | DELETE | RENAME, on_change),
        }
    }

    pub fn rearm(&mut self) {
        self.file = None;
        self.file = source(&self.path, WRITE | EXTEND | DELETE | RENAME, self.on_change);
    }
}

fn source(path: &Path, mask: usize, on_change: fn()) -> Option<Source> {
    let file = File::open(path).ok()?;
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
    Some(Source(source))
}
