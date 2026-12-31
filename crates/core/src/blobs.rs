//! Code as git has it: in commits, and staged for the next one. Nothing is checked out.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use code_metrics::{File, Manifest};

use crate::git::{self, Blob};
use crate::parallel;
use crate::scope::{LARGE, is_code, is_manifest};

/// The files of a commit that say something about the code, without tests.
pub(crate) fn tree(dir: &Path, commit: &str) -> Result<Vec<Blob>> {
    Ok(about_code(git::tree(dir, commit)?))
}

/// The same, as the next commit will have them.
pub(crate) fn staged(dir: &Path) -> Result<Vec<Blob>> {
    Ok(about_code(git::staged(dir)?))
}

fn about_code(files: Vec<Blob>) -> Vec<Blob> {
    let mut files = with_tests(files);
    files.retain(|file| !code_metrics::is_test(&file.path));
    files
}

/// Those of all files of a commit that say something about the code or its tests.
pub(crate) fn with_tests(mut files: Vec<Blob>) -> Vec<Blob> {
    files.retain(|Blob { path, size, .. }| (is_code(path) || is_manifest(path)) && *size <= LARGE);
    files
}

/// The files of several versions. Most are the same in some of them, and there only once.
pub(crate) struct Blobs<'a> {
    pub(crate) all: Vec<&'a Blob>,
    known: HashMap<&'a Blob, usize>,
}

/// What is in them, in the same order.
pub(crate) struct Code<'a> {
    known: HashMap<&'a Blob, usize>,
    files: Vec<Option<File>>,
    manifests: Vec<Option<Manifest>>,
}

impl<'a> Blobs<'a> {
    pub(crate) fn of(trees: &'a [Vec<Blob>]) -> Blobs<'a> {
        let (mut all, mut known) = (Vec::new(), HashMap::new());
        for blob in trees.iter().flatten() {
            known.entry(blob).or_insert_with(|| {
                all.push(blob);
                all.len() - 1
            });
        }
        Blobs { all, known }
    }

    pub(crate) fn read(self, dir: &Path) -> Result<Code<'a>> {
        let texts = git::contents(dir, &self.all.iter().map(|blob| &*blob.hash).collect::<Vec<_>>())?;
        let blobs: Vec<_> = self.all.into_iter().zip(texts).collect();
        let files = parallel::map(&blobs, |(blob, text)| {
            Ok(text.as_ref().map(|text| code_metrics::read(&blob.path, text)).transpose()?.flatten())
        })?;
        let manifest = |(blob, text): (&Blob, Option<String>)| {
            Some(Manifest { path: blob.path.clone(), text: text.filter(|_| is_manifest(&blob.path))? })
        };
        Ok(Code { known: self.known, files, manifests: blobs.into_iter().map(manifest).collect() })
    }
}

impl Code<'_> {
    pub(crate) fn of(&self, tree: &[Blob]) -> (Vec<&File>, Vec<&Manifest>) {
        let places = || tree.iter().map(|blob| self.known[blob]);
        let files = places().filter_map(|at| self.files[at].as_ref()).collect();
        (files, places().filter_map(|at| self.manifests[at].as_ref()).collect())
    }
}
