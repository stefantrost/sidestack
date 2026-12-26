//! Where programs start, and which files are only there for tests.

use std::collections::HashSet;

use crate::code::Code;
use crate::symbols::{LinkKind, SymbolKind};
use crate::text::{folder, regex};

/// The function a program starts with, if there is one in this file. `own` are the symbols in there.
pub(super) fn program_in(code: &Code, own: &[usize], file: usize) -> Option<usize> {
    let f = &code.files[file];
    let python = f.lang == "python";
    let starts = match f.lang {
        "python" => regex!(r#"(?m)^if __name__ == ["']__main__["']"#).is_match(&f.text),
        lang => matches!(lang, "go" | "rust"),
    };
    if !starts {
        return None;
    }
    let is_main = |i: &&usize| {
        let s = &code.symbols[**i];
        s.kind == SymbolKind::Function && s.name == "main" && s.owner.is_none() && !s.test
    };
    let top = || own.iter().find(|i| python && code.symbols[**i].kind == SymbolKind::File);
    own.iter().find(is_main).or_else(top).copied()
}

/// Whether a folder looks like it is only there for tests.
fn is_for_tests(path: &str) -> bool {
    regex!(r"(?i)(^|[/_.-])(e2e|tests?|testdata|fixtures?|mocks?|fakes?)([/_.-]|$)|test(s|db|utils?|ing|kit|help|helpers?)?$").is_match(path)
}

/// By file, whether it counts: it is taken apart and isn't there for tests. A folder that only looks like that counts
/// when there is a program in it, or when other code uses it.
pub(super) fn live_files(code: &Code) -> Vec<bool> {
    let by_file = code.symbols_by_file();
    let folder_of = |file: usize| folder(&code.files[file].path);
    let is_code = |file: usize| code.files[file].parsed && !code.files[file].test;
    let mut live: Vec<bool> = (0..code.files.len())
        .map(|file| {
            let is_needed = || program_in(code, &by_file[file], file).is_some();
            is_code(file) && (!is_for_tests(folder_of(file)) || is_needed())
        })
        .collect();
    let links = code.links.iter().filter(|link| link.kind != LinkKind::Dispatch && !code.is_test(link.from));
    let ends = links.map(|link| [link.from, link.to].map(|symbol| code.symbols[symbol].file));
    let used: HashSet<&str> = ends.filter(|[from, _]| live[*from]).map(|[_, to]| folder_of(to)).collect();
    for (file, live) in live.iter_mut().enumerate() {
        *live |= is_code(file) && used.contains(folder_of(file));
    }
    live
}
