//! Which image a stage spawns: the program itself, or the interpreter its file asks for.

use super::NitroxHost;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use libkern::handle::{KOBJ_FILE_OBJECT, KOBJ_MEMORY_OBJECT};
use libos::{File, Handle, MapRead, Ref};
use librsproto::views::PROGRAMS;
use libstream::wire::Record;
use nxsh::exec::{HEAD_LEN, Runs, is_path_head, launch, what_runs};
use nxsh::host::StageSpec;
use nxsh::notes::{self, Kinds};
use nxsh::paths::program_path;

/// A stage resolved: the image it spawns, the argv it is sent and what its streams carry.
pub(crate) type Resolved = (Handle<File, MapRead>, Vec<String>, Kinds);

/// A pipeline's images, each closed once its stage is spawned and the rest on any return: the
/// spawner owns an image (`process-spawn-args.md`), and one left open holds its file, so a stick a
/// program ran from could not be ejected.
pub(crate) struct Images(pub(crate) Vec<Option<Handle<File, MapRead>>>);

impl Images {
    /// Close stage `i`'s image, which its spawn has read.
    pub(crate) fn release(&mut self, i: usize) {
        if let Some(slot) = self.0.get_mut(i) {
            *slot = None;
        }
    }

    /// Stage `i`'s image, if it is still open.
    pub(crate) fn image(&self, i: usize) -> Option<Ref<'_, File, MapRead>> {
        self.0.get(i)?.as_ref().map(|h| h.as_ref())
    }
}

impl NitroxHost {
    /// The image a stage spawns, the argv it is sent and what its streams carry: the stage's own
    /// program if it is ELF, else the interpreter or `nxsh` that [`what_runs`] picks, run on the
    /// file. The kinds are the image's, from its notes, or those of the program it runs where its
    /// note says it runs one, as `with`'s does ([`notes::of_stage`]): that program read from `/bin`,
    /// where the view broker finds it too.
    ///
    /// Every stage is read, a `/bin` name included, since the file is what says; the cost is a map
    /// of at most [`HEAD_LEN`] bytes, one of its program headers and one a note per stage, against
    /// a spawn that maps the whole image.
    pub(crate) fn resolve_stage(&mut self, spec: &StageSpec, env: &Record) -> Result<Resolved, String> {
        let h = self.resolve_program(&spec.program)?;
        // A bare name found at all is `/bin/{name}` while `PROGRAM_DIRS` has one entry; a second
        // entry must hand on the path its lookup found.
        let path =
            if is_path_head(&spec.program) { spec.program.clone() } else { alloc::format!("/bin/{}", spec.program) };
        let head = read_head(&h).ok_or_else(|| alloc::format!("`{}` is not a program", spec.program))?;
        let runs = what_runs(&head).map_err(|e| alloc::format!("`{path}`: {e}"))?;
        let Some(l) = launch(&runs, &path, &spec.argv) else {
            let kinds = kinds_of(&h, &head).map_err(|e| alloc::format!("`{path}`: {e}"))?;
            let kinds = notes::of_stage(kinds, &spec.argv, |name| self.program_kinds(name))
                .map_err(|e| alloc::format!("`{path}`'s program: {e}"))?;
            return Ok((h, spec.argv.clone(), kinds));
        };
        drop(h);
        let image =
            self.resolve_program(&program_path(&l.program, env).map_err(|e| alloc::format!("`{path}`: {e}"))?)?;
        let head = read_head(&image).filter(|head| matches!(what_runs(head), Ok(Runs::Program)));
        let Some(head) = head else {
            return Err(alloc::format!("`{}` runs `{}`, which is not itself a program", path, l.program));
        };
        let kinds = kinds_of(&image, &head).map_err(|e| alloc::format!("`{}`: {e}", l.program))?;
        Ok((image, l.argv, kinds))
    }

    /// What `/bin/{name}`, where the view broker finds it, says its streams carry, if it is a
    /// program there.
    fn program_kinds(&mut self, name: &str) -> Option<Result<Kinds, &'static str>> {
        let h: Handle<File, MapRead> = super::lookup(&self.namespace, &alloc::format!("{PROGRAMS}{name}"))?;
        let head = read_head(&h).filter(|head| matches!(what_runs(head), Ok(Runs::Program)))?;
        Some(kinds_of(&h, &head))
    }
}

/// What the program `h`, whose first bytes are `head`, says its streams carry
/// ([`notes::kinds_of`]).
fn kinds_of(h: &Handle<File, MapRead>, head: &[u8]) -> Result<Kinds, &'static str> {
    notes::kinds_of(head, |at, len| notes::read_at(h, at, len))
}

/// The first [`HEAD_LEN`] bytes of the file `h`, or `None` if `h` is not a readable file.
///
/// Read through a mapping, so a fill that fails is a fault that suspends the shell rather than
/// an error here, as `read_file`'s is — `TODO(mapped-read-faults)`.
///
/// Only a file or a memory object can be an image: a directory resolves to something else that
/// stats with no size, and would otherwise run as an empty script.
fn read_head(h: &Handle<File, MapRead>) -> Option<Vec<u8>> {
    let info = h.stat().ok()?;
    if !matches!(info.object_type, KOBJ_FILE_OBJECT | KOBJ_MEMORY_OBJECT) {
        return None;
    }
    let len = info.size.min(HEAD_LEN as u64) as usize;
    if len == 0 {
        return Some(Vec::new());
    }
    let map = h.map(len).ok()?;
    let mut head = vec![0; len];
    map.read_into(0, &mut head).ok()?;
    Some(head)
}
