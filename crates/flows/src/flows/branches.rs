//! Which lines run for which command word.

use std::collections::HashMap;

use indexmap::IndexSet;

use super::finder::Finder;
use super::marks::{Branch, Fork, Variant, in_kebab_case};
use super::within;

/// What it takes for a value of an enum to be made.
#[derive(Debug, Default)]
struct Origin {
    /// Commands that make it.
    words: IndexSet<String>,
    /// Whether it is also made where no command word decides.
    is_open: bool,
}

type Origins = HashMap<Variant, Origin>;

impl Finder<'_> {
    /// By file: where a command word is looked at, and where what it was turned into is. In
    /// `match words { ["show"] => Request::Show }`, that is each `match request`.
    pub(super) fn find_branches(&self) -> Vec<Vec<Branch>> {
        let mut branches: Vec<Vec<Branch>> = vec![Vec::new(); self.code.files.len()];
        for (file, (marks, _)) in self.live_files() {
            branches[file].clone_from(&marks.branches);
        }
        let origins = self.origins();
        for (file, (marks, _)) in self.live_files() {
            let own = marks.forks.iter().filter_map(|fork| branch(&self.named(file, fork), &origins));
            branches[file].extend(own);
        }
        branches
    }

    fn origins(&self) -> Origins {
        let mut origins = Origins::new();
        for (file, (marks, _)) in self.live_files() {
            for (line, variant) in &marks.made {
                let Some(function) = self.at(file, *line).filter(|function| self.is_live(*function)) else {
                    continue;
                };
                let around = marks.branches.iter().filter(|branch| within(*line, branch.lines));
                let origin = origins.entry(self.owned(function, variant)).or_default();
                match around.min_by_key(|branch| branch.lines.1 - branch.lines.0) {
                    Some(branch) if !branch.not => origin.words.extend(branch.words.iter().cloned()),
                    // For all other words, which are no commands.
                    Some(_) => {}
                    None => origin.is_open = true,
                }
            }
        }
        origins
    }

    /// With the name of the enum in place of `Self`.
    fn owned(&self, function: usize, variant: &Variant) -> Variant {
        let owner = self.code.symbols[function].owner.as_ref().filter(|_| variant.of == "Self");
        Variant { of: owner.unwrap_or(&variant.of).clone(), name: variant.name.clone() }
    }

    fn named(&self, file: usize, fork: &Fork) -> Fork {
        let Some(function) = self.at(file, fork.lines.0) else { return fork.clone() };
        let variants = fork.variants.iter().map(|variant| self.owned(function, variant)).collect();
        Fork { variants, ..fork.clone() }
    }
}

/// `None` when it says nothing about commands.
fn branch(Fork { lines, variants, not, is_typed }: &Fork, origins: &Origins) -> Option<Branch> {
    let is_from_words =
        |(variant, origin): (&Variant, &Origin)| variant.of == variants[0].of && !origin.words.is_empty();
    if !origins.iter().any(is_from_words) {
        // A library reads the command words, and their names are those of the values.
        let words = variants.iter().map(|variant| in_kebab_case(&variant.name)).collect();
        return is_typed.then_some(Branch { lines: *lines, words, not: *not });
    }
    let known = || variants.iter().filter_map(|variant| origins.get(variant));
    let words: IndexSet<&String> = known().flat_map(|origin| &origin.words).collect();
    let is_open = !not && known().any(|origin| origin.is_open);
    (!is_open).then(|| Branch { lines: *lines, words: words.into_iter().cloned().collect(), not: *not })
}
