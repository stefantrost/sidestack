//! The code as a picture: which parts it has, which of them use which, where work piles up, and what a request or
//! command passes. Why it is shown this way is in `docs/decisions.md`, numbers 58 and 61.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::thread;

use anyhow::{Result, anyhow};
use code_metrics::{File, Links, Manifest};

use crate::calls::{self, Calls, Flow, SymbolKind, Way};
use crate::facts::Facts;
use crate::insights::{self, Code, Place, Sources};
use crate::leads::Leads;
use crate::river::{Kind, River};

/// More boxes than this are too many to take in.
pub const MOST: usize = 30;
/// How much of the heat is in the modules of the strongest color, of the strongest two, and of all with a color.
const SHARES: [usize; 3] = [50, 80, 95];

#[derive(Debug, Default)]
pub struct Map {
    /// The project's name.
    pub name: String,
    pub modules: Vec<Module>,
    /// Which module uses which, by their places.
    links: Vec<Arrow>,
    /// Who calls whom, and what happens on a request or command.
    pub calls: Calls,
    leads: Leads,
    /// By file, its module, by its place in the list.
    of_files: HashMap<String, usize>,
    /// Languages that don't say in a file what it uses from others, with their lines of code.
    pub unknown: Vec<(&'static str, usize)>,
    /// The least heat for each color, the weakest first.
    limits: [usize; 3],
}

/// A module as the insights have it, or a file that a crate begins with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Module {
    pub name: String,
    /// Where it is: a file, or in Go a folder.
    pub path: String,
    /// The file to begin with.
    pub file: String,
    /// The folder of its package. Empty for the top one.
    pub package: String,
    /// Whether a crate begins with it. Those are no modules for the insights, but the way into a picture.
    pub begins: bool,
    /// Whether others in its crate use it, too. Then it would be in a loop with nearly all of them, which says
    /// nothing, so it is in no picture.
    pub is_hidden: bool,
    /// What it says about itself in one sentence. Empty when it doesn't.
    pub about: String,
    /// With their lines of code, without tests.
    pub files: Vec<(String, usize)>,
    /// With how often each was changed since it was written.
    pub functions: Vec<(Place, usize)>,
}

/// That one uses another one, both by their places in a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrow {
    pub from: usize,
    pub to: usize,
    /// How many different things it takes from there, as far as the code says.
    pub things: usize,
}

/// What a picture is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    /// A package, by its folder.
    Package(String),
    /// Everything below a folder.
    Folder(String),
    /// A module, by its path, with those it uses and those that use it.
    Module(String),
    /// A single file. Only a flow has boxes for these: there is no picture of what is inside.
    File(String),
}

/// A box in a picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    /// The picture of what is inside.
    pub scope: Scope,
    pub name: String,
    /// What it says about itself in one sentence. Empty when it doesn't.
    pub about: String,
    /// By their places in [`Map::modules`], those with the most code first.
    pub modules: Vec<usize>,
    pub lines: usize,
}

/// Parts that aren't in a picture, with how many things are taken from one to the other. The most first.
pub type Outside = Vec<(Part, usize)>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    /// Those with the most code first.
    pub parts: Vec<Part>,
    /// Which part uses which, by their places.
    pub arrows: Vec<Arrow>,
    /// All parts, those that need each other together. What uses others comes before them.
    pub groups: Vec<Vec<usize>>,
    /// What isn't in the picture and uses something in there.
    pub used_by: Outside,
    /// The other way round.
    pub uses: Outside,
    /// The way from the whole project to here.
    pub trail: Vec<(Scope, String)>,
}

impl Scope {
    /// Where it is in the project.
    fn path(&self) -> &str {
        match self {
            Scope::All => "",
            Scope::Package(path) | Scope::Folder(path) | Scope::Module(path) | Scope::File(path) => path,
        }
    }

    /// A name that no other one has.
    pub fn key(&self) -> String {
        let kind = match self {
            Scope::All => "all",
            Scope::Package(_) => "package",
            Scope::Folder(_) => "folder",
            Scope::Module(_) => "module",
            Scope::File(_) => "file",
        };
        format!("{kind}/{}", self.path())
    }
}

impl Module {
    pub fn lines(&self) -> usize {
        self.files.iter().map(|(_, lines)| lines).sum()
    }

    /// Functions that are hard to follow and were changed again and again, the worst first.
    pub fn hotspots(&self) -> Vec<(&Place, usize)> {
        let all = self.functions.iter().map(|(place, changes)| (place, *changes));
        let mut hot: Vec<_> =
            all.filter(|(place, changes)| insights::is_hot(&place.function, *changes)).collect();
        hot.sort_by_key(|(place, changes)| Reverse(place.function.cognitive * changes));
        hot
    }

    /// How much work piles up there.
    fn heat(&self) -> usize {
        self.hotspots().iter().map(|(place, changes)| place.function.cognitive * changes).sum()
    }
}

/// Reads all code of the project and its history, so it takes a moment.
pub fn read(facts: &Facts) -> Result<Map> {
    let (sources, calls) = thread::scope(|scope| {
        let calls = scope.spawn(|| calls::read(facts).map(|calls| (Leads::new(&calls), calls)));
        (insights::sources(facts), calls.join().map_err(|_| anyhow!("following the calls crashed")))
    });
    let Sources { code: Code { files, manifests }, by_function, .. } = sources?;
    let (leads, calls) = calls??;
    Ok(Map { calls, leads, ..Map::new(&facts.project.name, &files, &manifests, &by_function) })
}

impl Map {
    /// Without calls.
    fn new(name: &str, files: &[File], manifests: &[Manifest], by_function: &[Vec<usize>]) -> Map {
        let links = code_metrics::links(files, manifests);
        let modules = links.modules();
        let mut of_files = modules.of_files;
        let mut map = Map { name: name.into(), ..Map::default() };
        map.modules.extend(modules.all.into_iter().map(|module| {
            let package = modules.packages[module.package].folder.clone();
            Module { name: module.name, path: module.path, file: module.file, package, ..Module::default() }
        }));
        map.add_beginnings(files, &links, &mut of_files);
        for (at, file) in files.iter().enumerate().filter(|(_, file)| file.lines > 0) {
            match of_files[at] {
                Some(module) => map.modules[module].add(file, by_function.get(at)),
                // Style sheets and the like use nothing that one would look for.
                None if file.is_parsed => map.miss(file),
                None => {}
            }
        }
        map.connect(&links.between(), &of_files);
        map.measure();
        let paths = files.iter().map(|file| file.path.clone()).zip(of_files);
        map.of_files = paths.filter_map(|(path, module)| Some((path, module?))).collect();
        map
    }

    /// Adds the files that crates begin with, which are in no module until now. See [`Module::begins`].
    fn add_beginnings(&mut self, files: &[File], links: &Links, of_files: &mut [Option<usize>]) {
        for (at, file) in files.iter().enumerate().filter(|(_, file)| file.lines > 0) {
            if of_files[at].is_none()
                && let Some(package) = links.package(at)
            {
                of_files[at] = Some(self.modules.len());
                let (path, name) = (file.path.clone(), last(&file.path).to_owned());
                let package = package.to_owned();
                self.modules.push(Module {
                    name,
                    file: path.clone(),
                    path,
                    package,
                    begins: true,
                    ..Module::default()
                });
            }
        }
    }

    fn miss(&mut self, file: &File) {
        match self.unknown.iter_mut().find(|(language, _)| *language == file.language) {
            Some((_, lines)) => *lines += file.lines,
            None => self.unknown.push((file.language, file.lines)),
        }
    }

    fn connect(&mut self, between: &BTreeMap<(usize, usize), usize>, of_files: &[Option<usize>]) {
        let places = between.iter().filter_map(|((from, to), things)| {
            Some(Arrow { from: of_files[*from]?, to: of_files[*to]?, things: *things })
        });
        self.links = joined(places);
        for Arrow { from, to, .. } in &self.links {
            let is_inside = self.modules[*from].package == self.modules[*to].package;
            let is_used = is_inside && !self.modules[*from].begins;
            let used = &mut self.modules[*to];
            used.is_hidden |= used.begins && is_used;
        }
    }

    /// Finds out how much heat it takes for each color.
    fn measure(&mut self) {
        let mut heats: Vec<usize> = self.modules.iter().map(Module::heat).filter(|heat| *heat > 0).collect();
        heats.sort_by_key(|heat| Reverse(*heat));
        let all: usize = heats.iter().sum();
        self.limits = SHARES.map(|share| {
            let mut sum = 0;
            let least = heats.iter().find(|heat| {
                sum += **heat;
                sum * 100 >= all * share
            });
            least.copied().unwrap_or(usize::MAX)
        });
    }

    /// Which color a part has for its hotspots: 3 when one of its modules is among the hottest, 0 for none.
    pub fn shade(&self, part: &Part) -> usize {
        let heats = part.modules.iter().map(|at| self.modules[*at].heat());
        let shade = |heat: usize| self.limits.iter().filter(|least| heat > 0 && heat >= **least).count();
        heats.map(shade).max().unwrap_or(0)
    }

    /// Everything that leads to a function, and all that it leads to. With `is_by_file`, the functions of a file share a
    /// box. `groups` are requests and commands that belong together, each with a name.
    pub fn river(&self, function: usize, groups: &[(String, Vec<usize>)], is_by_file: bool) -> River {
        self.leads.river(&self.calls, function, groups, is_by_file)
    }

    /// All requests, commands and programs, and all that they lead to. The functions of a part of `picture` share a box, or
    /// without a picture, those of a file.
    pub fn whole(&self, groups: &[(String, Vec<usize>)], picture: Option<&Picture>) -> River {
        let Some(picture) = picture else {
            return self.leads.whole(groups, |at| Kind::File(self.calls.code.symbols[at].file));
        };
        let numbers = self.numbers(picture);
        let parts: Vec<usize> = numbers.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
        let names = self.passed(picture, &parts).into_iter().map(|part| part.name);
        let names: HashMap<usize, String> = parts.iter().copied().zip(names).collect();
        self.leads.whole(groups, |at| Kind::Part(names[&numbers[at]].clone()))
    }

    /// How many functions no request, command or program leads to, as far as that is known, and how many there are.
    pub fn beside(&self) -> [usize; 2] {
        let code = &self.calls.code;
        let is_function = |at: &usize| code.symbols[*at].kind == SymbolKind::Function && !code.is_test(*at);
        let all = (0..code.symbols.len()).filter(is_function).count();
        [all.saturating_sub(self.leads.functions()), all]
    }

    /// What happens on a way through the code, and a picture of only the parts it passes. Each step visits one of
    /// them, which it has by its place. These are the parts of `picture`, or single modules when they aren't in there.
    /// Without a picture, each file is a part.
    pub fn follow(&self, way: &Way, picture: Option<&Picture>, errors: bool) -> (Flow, Picture) {
        let Calls { code, flows, .. } = &self.calls;
        let of_files = || code.symbols.iter().map(|symbol| symbol.file).collect();
        let numbers = picture.map_or_else(of_files, |picture| self.numbers(picture));
        let mut flow = flows.follow(code, way, &numbers, errors);
        let mut passed: Vec<usize> = Vec::new();
        for step in &mut flow.steps {
            let place = passed.iter().position(|part| *part == step.part);
            step.part = place.unwrap_or_else(|| {
                passed.push(step.part);
                passed.len() - 1
            });
        }
        let parts = match picture {
            Some(picture) => self.passed(picture, &passed),
            None => self.files(&passed),
        };
        let arrows = steps_between(&flow);
        let picture = Picture { groups: groups(parts.len(), &arrows), parts, arrows, ..Picture::default() };
        (flow, picture)
    }

    /// The parts with these numbers, see [`Map::numbers`].
    fn passed(&self, picture: &Picture, numbers: &[usize]) -> Vec<Part> {
        let mut parts: Vec<Part> = numbers.iter().map(|number| self.numbered(picture, *number)).collect();
        let scope = picture.trail.last().map_or(&Scope::All, |(scope, _)| scope);
        self.name(&mut parts, &self.members(scope));
        parts
    }

    /// Files as parts, by their places in the code.
    fn files(&self, files: &[usize]) -> Vec<Part> {
        let part = |(file, name): (&usize, String)| {
            let path = &self.calls.code.files[*file].path;
            let module = self.of_files.get(path).copied();
            let own = module.and_then(|at| self.modules[at].files.iter().find(|(own, _)| own == path));
            Part {
                scope: Scope::File(path.clone()),
                name,
                about: String::new(),
                modules: module.into_iter().collect(),
                lines: own.map_or(0, |(_, lines)| *lines),
            }
        };
        files.iter().zip(self.file_names(files)).map(part).collect()
    }

    /// The names of files, each with as many of its folders as make clear which of these files it is.
    pub fn file_names(&self, files: &[usize]) -> Vec<String> {
        let path = |file: &usize| &*self.calls.code.files[*file].path;
        let short = |file: &usize| {
            let own = path(file);
            let is_clear = |name: &&str| {
                let is_same = |other: &str| other != own && other.strip_suffix(name).is_some_and(is_end);
                !files.iter().any(|other| is_same(path(other)))
            };
            let begins = own.rmatch_indices('/').map(|(at, _)| &own[at + 1..]);
            begins.chain([own]).find(is_clear).unwrap_or(own).to_owned()
        };
        files.iter().map(short).collect()
    }

    /// The name of the part of a picture that a file or module is in, or else of its package.
    pub fn home_of(&self, part: &Part, picture: &Picture) -> String {
        let Some(at) = part.modules.first() else { return String::new() };
        let module = &self.modules[*at];
        let around = picture.parts.iter().find(|part| part.holds(*at, module));
        around.map_or_else(|| self.package_name(&module.package), |part| part.name.clone())
    }

    /// Where to go for a scope: to the module of a file, and to the whole project when it is gone.
    pub fn page_of(&self, scope: Scope) -> Scope {
        match &scope {
            Scope::File(path) => {
                let module = self.of_files.get(path).map(|at| self.modules[*at].path.clone());
                module.map_or(Scope::All, Scope::Module)
            }
            _ if self.has(&scope) => scope,
            _ => Scope::All,
        }
    }

    /// For each symbol of the code, a number for the part it is in: its place in the picture, or behind those one for
    /// each module that isn't in there. The last one is for code that is in no module.
    fn numbers(&self, picture: &Picture) -> Vec<usize> {
        let part = |at: usize| picture.parts.iter().position(|part| part.holds(at, &self.modules[at]));
        let of_modules: Vec<usize> =
            (0..self.modules.len()).map(|at| part(at).unwrap_or(picture.parts.len() + at)).collect();
        let code = &self.calls.code;
        let of_files: Vec<usize> = code
            .files
            .iter()
            .map(|file| {
                let module = self.of_files.get(&file.path);
                module.map_or(picture.parts.len() + self.modules.len(), |at| of_modules[*at])
            })
            .collect();
        code.symbols.iter().map(|symbol| of_files[symbol.file]).collect()
    }

    /// The part with this number, see [`Map::numbers`].
    fn numbered(&self, picture: &Picture, number: usize) -> Part {
        match picture.parts.get(number) {
            Some(part) => part.clone(),
            None if number == picture.parts.len() + self.modules.len() => {
                Part { name: "elsewhere".into(), ..Part::default() }
            }
            None => self.single(number - picture.parts.len()),
        }
    }

    /// Whether a picture has the module that a function is in.
    pub fn shows(&self, function: usize, picture: &Picture) -> bool {
        let module = self.of_files.get(self.calls.code.path_of(function));
        module.is_some_and(|at| picture.parts.iter().any(|part| part.holds(*at, &self.modules[*at])))
    }

    /// The function of the insights, in the code that calls are followed in.
    pub fn function(&self, place: &Place) -> Option<usize> {
        self.calls.code.function_at(&place.path, place.function.line - 1)
    }

    /// Whether there is something to show.
    pub fn has(&self, scope: &Scope) -> bool {
        !self.members(scope).is_empty()
    }

    /// The module with this path.
    pub fn module(&self, scope: &Scope) -> Option<&Module> {
        let Scope::Module(path) = scope else { return None };
        self.modules.iter().find(|module| module.path == *path)
    }

    fn members(&self, scope: &Scope) -> Vec<usize> {
        let is_member = |module: &Module| match scope {
            Scope::All => !module.is_hidden,
            Scope::Package(folder) => !module.is_hidden && module.package == *folder,
            Scope::Folder(folder) => !module.is_hidden && below(folder, &module.path).is_some(),
            Scope::Module(path) => module.path == *path,
            Scope::File(path) => module.files.iter().any(|(file, _)| file == path),
        };
        (0..self.modules.len()).filter(|at| is_member(&self.modules[*at])).collect()
    }

    pub fn picture(&self, scope: &Scope) -> Picture {
        let parts = self.parts(scope);
        let mut arrows = arrows(&parts, &self.links);
        if matches!(scope, Scope::Module(_)) {
            // How the others use each other isn't what this one is about.
            let own = parts.iter().position(|part| part.scope == *scope);
            arrows.retain(|arrow| Some(arrow.from) == own || Some(arrow.to) == own);
        }
        let groups = groups(parts.len(), &arrows);
        let trail = self.trail(scope);
        let (used_by, uses) = self.outside(scope, &trail);
        Picture { parts, arrows, groups, used_by, uses, trail }
    }

    /// The boxes: modules while they are few, and otherwise packages or folders.
    fn parts(&self, scope: &Scope) -> Vec<Part> {
        let members = self.members(scope);
        let mut parts = if matches!(scope, Scope::Module(_)) {
            members.first().map(|at| self.around(*at)).unwrap_or_default()
        } else {
            // Next to nearly everything in one box, the others would say nothing.
            let parts = if members.len() > MOST && self.home(&members).is_none() {
                let packages = self.packages(&members).into_iter();
                packages.map(|(folder, modules)| self.package(folder, modules)).collect()
            } else {
                members.iter().map(|at| self.single(*at)).collect()
            };
            self.gathered(parts, scope.path())
        };
        self.name(&mut parts, &members);
        parts.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.scope.path().cmp(b.scope.path())));
        parts
    }

    /// The modules of each package, by its folder.
    fn packages(&self, members: &[usize]) -> BTreeMap<&str, Vec<usize>> {
        let mut packages: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        members.iter().for_each(|at| packages.entry(&self.modules[*at].package).or_default().push(*at));
        packages
    }

    /// The package that has more than two thirds of the code.
    fn home(&self, members: &[usize]) -> Option<&str> {
        let lines = |members: &[usize]| members.iter().map(|at| self.modules[*at].lines()).sum::<usize>();
        let packages = self.packages(members);
        let is_only = packages.len() == 1;
        let has_most = |modules: &[usize]| is_only || lines(modules) * 3 > lines(members) * 2;
        packages.into_iter().find(|(_, modules)| has_most(modules)).map(|(folder, _)| folder)
    }

    /// A module with all it uses and all that use it.
    fn around(&self, own: usize) -> Vec<Part> {
        let others = |others: BTreeSet<usize>| {
            let others = others.into_iter().filter(|at| !self.modules[*at].is_hidden);
            self.gathered(others.map(|at| self.single(at)).collect(), "")
        };
        let used_by: BTreeSet<usize> =
            self.links.iter().filter(|link| link.to == own).map(|link| link.from).collect();
        let uses = self.links.iter().filter(|link| link.from == own).map(|link| link.to);
        let uses = uses.filter(|at| !used_by.contains(at)).collect();
        [vec![self.single(own)], others(used_by), others(uses)].concat()
    }

    fn single(&self, at: usize) -> Part {
        let module = &self.modules[at];
        Part {
            scope: Scope::Module(module.path.clone()),
            name: module.name.clone(),
            about: module.about.clone(),
            modules: vec![at],
            lines: module.lines(),
        }
    }

    fn package(&self, folder: &str, modules: Vec<usize>) -> Part {
        let begins = |file: &&str| {
            let path = join(folder, file);
            self.modules.iter().find(|module| module.path == path && !module.about.is_empty())
        };
        let about = ["src/lib.rs", "src/main.rs"].iter().find_map(begins).map(|module| module.about.clone());
        let part = self.several(Scope::Package(folder.into()), self.package_name(folder), modules);
        Part { about: about.unwrap_or_default(), ..part }
    }

    /// A box with others inside.
    fn several(&self, scope: Scope, name: String, mut modules: Vec<usize>) -> Part {
        modules.sort_by_key(|at| Reverse(self.modules[*at].lines()));
        let lines = modules.iter().map(|at| self.modules[*at].lines()).sum();
        Part { scope, name, about: String::new(), modules, lines }
    }

    /// Puts neighbors into one box each until there are few enough. Goes from the top down and opens the folder with
    /// the most in it, as long as there is room for what is inside.
    fn gathered(&self, parts: Vec<Part>, top: &str) -> Vec<Part> {
        if parts.len() <= MOST {
            return parts;
        }
        let (mut open, mut done) = (vec![(top.to_owned(), parts)], Vec::new());
        while !open.is_empty() {
            let largest = (0..open.len()).max_by_key(|at| open[*at].1.len()).unwrap_or(0);
            let (folder, parts) = open.swap_remove(largest);
            let inside: BTreeSet<String> = parts.iter().map(|part| next_below(&folder, part)).collect();
            // One box with everything in it would say nothing.
            let is_all = open.is_empty() && done.is_empty();
            if parts.len() == 1 || !is_all && open.len() + done.len() + inside.len() > MOST {
                done.push((folder, parts));
                continue;
            }
            let mut folders: BTreeMap<String, Vec<Part>> = BTreeMap::new();
            for part in parts {
                folders.entry(next_below(&folder, &part)).or_default().push(part);
            }
            open.extend(folders);
        }
        let boxed = |(folder, mut parts): (String, Vec<Part>)| {
            if parts.len() == 1 {
                return parts.remove(0);
            }
            let name = format!("{}/", below(top, &folder).unwrap_or(&folder));
            let modules = parts.into_iter().flat_map(|part| part.modules).collect();
            self.several(Scope::Folder(folder), name, modules)
        };
        done.into_iter().map(boxed).collect()
    }

    /// Makes clear which module is meant: with its package, if that is another one than that of most `members`, or
    /// with its whole path.
    fn name(&self, parts: &mut [Part], members: &[usize]) {
        // Without a package around them, they need no name in front.
        let home = self.home(members).unwrap_or_default();
        for part in parts.iter_mut().filter(|part| matches!(part.scope, Scope::Module(_))) {
            let module = &self.modules[part.modules[0]];
            let package = self.package_name(&module.package);
            // In Go, a folder can be both.
            if home != module.package && package != module.name {
                part.name = format!("{package}/{}", module.name);
            }
        }
        let mut known: HashMap<String, usize> = HashMap::new();
        parts.iter().for_each(|part| *known.entry(part.name.clone()).or_default() += 1);
        for part in parts.iter_mut().filter(|part| known[&part.name] > 1) {
            part.name = part.scope.path().to_owned();
        }
    }

    fn package_name(&self, folder: &str) -> String {
        if folder.is_empty() { self.name.clone() } else { last(folder).to_owned() }
    }

    /// See [`Picture::trail`]. Each step is a box in the picture before.
    fn trail(&self, scope: &Scope) -> Vec<(Scope, String)> {
        let members = self.members(scope);
        let mut trail = vec![(Scope::All, self.name.clone())];
        let mut at = Scope::All;
        while at != *scope {
            let has_all = |part: &Part| members.iter().all(|at| part.modules.contains(at));
            let is_way = |part: &Part| !matches!(part.scope, Scope::Module(_)) && part.scope != at;
            let mut parts = self.parts(&at).into_iter().filter(|_| !members.is_empty());
            let next = parts.find(|part| has_all(part) && (part.scope == *scope || is_way(part)));
            // One that is in no picture has a way back, too.
            let next = next.map(|part| (part.scope, part.name));
            let next = next.unwrap_or_else(|| (scope.clone(), last(scope.path()).to_owned()));
            at = next.0.clone();
            trail.push(next);
        }
        trail
    }

    /// The parts around those in the picture, on each step of the way there.
    fn outside(&self, scope: &Scope, trail: &[(Scope, String)]) -> (Outside, Outside) {
        // For a module, they are in the picture.
        if matches!(scope, Scope::All | Scope::Module(_)) {
            return Default::default();
        }
        let own: HashSet<usize> = self.members(scope).into_iter().collect();
        let above = trail.iter().filter(|(step, _)| step != scope).flat_map(|(step, _)| self.parts(step));
        let (mut used_by, mut uses) = (Vec::new(), Vec::new());
        for part in above.filter(|part| !part.modules.iter().any(|at| own.contains(at))) {
            let is_there = |at: &usize| part.modules.contains(at);
            let things =
                |links: &mut dyn Iterator<Item = &Arrow>| links.map(|link| link.things).sum::<usize>();
            let inward =
                things(&mut self.links.iter().filter(|link| is_there(&link.from) && own.contains(&link.to)));
            let outward =
                things(&mut self.links.iter().filter(|link| own.contains(&link.from) && is_there(&link.to)));
            used_by.extend((inward > 0).then(|| (part.clone(), inward)));
            uses.extend((outward > 0).then_some((part, outward)));
        }
        used_by.sort_by_key(|(_, things)| Reverse(*things));
        uses.sort_by_key(|(_, things)| Reverse(*things));
        (used_by, uses)
    }
}

impl Part {
    /// Whether it stands for this module, also for one that is in no picture itself. `at` is its place in the list.
    fn holds(&self, at: usize, module: &Module) -> bool {
        self.modules.contains(&at)
            || match &self.scope {
                Scope::Package(folder) => module.package == *folder,
                Scope::Folder(folder) => below(folder, &module.path).is_some(),
                Scope::All | Scope::Module(_) | Scope::File(_) => false,
            }
    }
}

impl Module {
    fn add(&mut self, file: &File, changes: Option<&Vec<usize>>) {
        // The file to begin with says it best. In Go, it can be in any.
        if self.about.is_empty() || file.path == self.file && !file.about.is_empty() {
            self.about.clone_from(&file.about);
        }
        self.files.push((file.path.clone(), file.lines));
        let changes = changes.into_iter().flatten().copied().chain(std::iter::repeat(0));
        let functions = file.functions.iter().zip(changes);
        self.functions
            .extend(functions.map(|(function, changes)| (insights::place(file, function), changes)));
    }
}

/// See [`Picture::groups`].
fn groups(parts: usize, arrows: &[Arrow]) -> Vec<Vec<usize>> {
    let mut next = vec![Vec::new(); parts];
    arrows.iter().for_each(|arrow| next[arrow.from].push(arrow.to));
    let mut groups = code_metrics::circles(&next);
    groups.reverse();
    groups.iter_mut().for_each(|group| group.sort_unstable());
    groups
}

/// From which part to which the steps of a flow lead.
fn steps_between(flow: &Flow) -> Vec<Arrow> {
    let between = flow.steps.iter().filter_map(|step| {
        Some(Arrow { from: flow.steps[step.from?].part, to: step.part, things: step.times })
    });
    joined(between)
}

/// The links between modules, as links between the parts they are in.
fn arrows(parts: &[Part], links: &[Arrow]) -> Vec<Arrow> {
    let part_of: HashMap<usize, usize> =
        parts.iter().enumerate().flat_map(|(at, part)| part.modules.iter().map(move |m| (*m, at))).collect();
    joined(links.iter().filter_map(|Arrow { from, to, things }| {
        Some(Arrow { from: *part_of.get(from)?, to: *part_of.get(to)?, things: *things })
    }))
}

/// One arrow for all with the same ends, and none from something to itself.
fn joined(arrows: impl Iterator<Item = Arrow>) -> Vec<Arrow> {
    let mut joined: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for Arrow { from, to, things } in arrows.filter(|arrow| arrow.from != arrow.to) {
        *joined.entry((from, to)).or_default() += things;
    }
    joined.into_iter().map(|((from, to), things)| Arrow { from, to, things }).collect()
}

/// The name at the end of a path.
fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether what is left of a path in front of a name ends with a folder, or is nothing.
fn is_end(before: &str) -> bool {
    before.is_empty() || before.ends_with('/')
}

/// The rest of a path, when it is in that folder or the folder itself.
fn below<'a>(folder: &str, path: &'a str) -> Option<&'a str> {
    if folder.is_empty() {
        return Some(path);
    }
    let rest = path.strip_prefix(folder)?;
    if rest.is_empty() { Some(rest) } else { rest.strip_prefix('/') }
}

/// The folder right below `folder` that a part is in, or its own path.
fn next_below(folder: &str, part: &Part) -> String {
    let path = part.scope.path();
    let next = below(folder, path).and_then(|rest| rest.split_once('/'));
    next.map_or_else(|| path.to_owned(), |(next, _)| join(folder, next))
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

#[cfg(test)]
mod tests {
    use code_flows::Source;

    use super::*;

    fn map(files: &[(&str, &str)], manifests: &[(&str, &str)]) -> Map {
        let files: Vec<File> =
            files.iter().map(|(path, text)| code_metrics::read(path, text).unwrap().unwrap()).collect();
        let manifests =
            manifests.iter().map(|(path, text)| Manifest { path: (*path).into(), text: (*text).into() });
        Map::new("shop", &files, &manifests.collect::<Vec<_>>(), &[])
    }

    fn names(parts: &[Part]) -> Vec<&str> {
        parts.iter().map(|part| &*part.name).collect()
    }

    /// Each arrow as `from > to things`.
    fn said(picture: &Picture) -> Vec<String> {
        let name = |at: usize| &picture.parts[at].name;
        let said = |arrow: &Arrow| format!("{} > {} {}", name(arrow.from), name(arrow.to), arrow.things);
        let mut all: Vec<String> = picture.arrows.iter().map(said).collect();
        all.sort();
        all
    }

    const CRATES: [(&str, &str); 2] = [
        ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
        ("core/Cargo.toml", "[package]\nname = \"core\"\n"),
    ];

    #[test]
    fn a_picture_has_the_modules_and_the_file_a_crate_begins_with() {
        let files = [
            ("app/src/main.rs", "//! Runs it. Well.\nmod a;\nuse core::Shop;\nfn main() { a::run() }\n"),
            ("app/src/a.rs", "use core::b::{B, c};\nfn run() {}\nfn stop() {}\n"),
            ("core/src/lib.rs", "//! Sells.\npub mod b;\npub mod d;\npub struct Shop;\n"),
            ("core/src/b.rs", "use crate::Shop;\npub struct B;\n"),
            ("core/src/d.rs", "use crate::b::B;\n"),
            ("App.swift", "func f() {}\n"),
            ("a.css", "a {}\n"),
        ];
        let map = map(&files, &CRATES);
        let picture = map.picture(&Scope::All);
        assert_eq!(names(&picture.parts), ["app/a", "app/main.rs", "core/b", "core/d"]);
        assert_eq!((&*picture.parts[0].about, &*picture.parts[1].about), ("", "Runs it."));
        // What `lib.rs` has is used in its own crate. With it, all there would be in a loop.
        assert_eq!(said(&picture), ["app/a > core/b 2", "app/main.rs > app/a 1", "core/d > core/b 1"]);
        assert_eq!(map.unknown, [("Swift", 1)]);

        let core = map.picture(&Scope::Package("core".into()));
        assert_eq!(names(&core.parts), ["b", "d"], "inside of its package, a module needs only its name");
        assert_eq!(
            core.used_by.iter().map(|(part, n)| (&*part.name, *n)).collect::<Vec<_>>(),
            [("app/a", 2)]
        );
    }

    #[test]
    fn a_module_is_shown_with_what_is_around_it() {
        let files = [
            ("a.ts", "import './b';\nimport './c';\n"),
            ("b.ts", "import './c';\nimport './d';\n"),
            ("c.ts", "f();\n"),
            ("d.ts", "import './b';\n"),
            ("e.ts", "f();\n"),
        ];
        let map = map(&files, &[]);
        let scope = Scope::Module("b.ts".into());
        let picture = map.picture(&scope);
        assert_eq!(said(&picture), ["a.ts > b.ts 1", "b.ts > c.ts 1", "b.ts > d.ts 1", "d.ts > b.ts 1"]);
        let groups: Vec<Vec<&str>> = picture
            .groups
            .iter()
            .map(|group| group.iter().map(|at| &*picture.parts[*at].name).collect())
            .collect();
        assert_eq!(groups, [vec!["a.ts"], vec!["b.ts", "d.ts"], vec!["c.ts"]]);
        assert_eq!(picture.trail, [(Scope::All, "shop".into()), (scope, "b.ts".into())]);
        assert!(
            !map.has(&Scope::Module("gone.ts".into()))
                && map.picture(&Scope::Module("x".into())).parts.is_empty()
        );
    }

    #[test]
    fn files_have_only_the_folders_that_tell_them_apart() {
        let paths = [
            "core/src/lib.rs",
            "cli/src/lib.rs",
            "core/src/git.rs",
            "lib.rs",
            "core/src/a/mod.rs",
            "core/src/b/mod.rs",
        ];
        let sources = paths.map(|path| Source { path: path.into(), text: "fn f() {}\n".into() });
        let map = Map { calls: Calls::new("x", sources.into()), ..Map::default() };
        let at = |path: &&str| map.calls.code.files.iter().position(|file| file.path == *path).unwrap();
        let names = |paths: &[&str]| map.file_names(&paths.iter().map(at).collect::<Vec<_>>());
        let short = ["core/src/lib.rs", "cli/src/lib.rs", "git.rs", "lib.rs", "a/mod.rs", "b/mod.rs"];
        assert_eq!(names(&paths), short);
        assert_eq!(names(&["core/src/lib.rs", "core/src/git.rs"]), ["lib.rs", "git.rs"]);
    }

    #[test]
    fn neighbors_share_a_box_when_there_are_too_many() {
        let texts: Vec<(String, String)> = (0..26)
            .map(|i| (format!("src/pages/p{i}.ts"), "import '../lib/l0';\n".to_owned()))
            .chain((0..5).map(|i| (format!("src/lib/l{i}.ts"), "f();\n".repeat(i + 2))))
            .chain([("src/main.ts".to_owned(), "import './pages/p1';\n".repeat(9))])
            .collect();
        let files: Vec<(&str, &str)> = texts.iter().map(|(path, text)| (&**path, &**text)).collect();
        let map = map(&files, &[]);
        let picture = map.picture(&Scope::All);
        // The largest folder is opened as long as there is room.
        assert_eq!(picture.parts.len(), 28);
        let lib = picture.parts.iter().find(|part| part.name == "src/lib/").unwrap();
        assert_eq!((lib.modules.len(), lib.lines), (5, 20));
        let inside = map.picture(&lib.scope);
        assert_eq!(names(&inside.parts), ["l4.ts", "l3.ts", "l2.ts", "l1.ts", "l0.ts"]);
        let used_by: usize = inside.used_by.iter().map(|(_, things)| things).sum();
        assert_eq!((used_by, inside.uses.len()), (26, 0));
        let deep = map.picture(&Scope::Module("src/lib/l0.ts".into()));
        let trail: Vec<&str> = deep.trail.iter().map(|(_, name)| &**name).collect();
        assert_eq!(trail, ["shop", "src/lib/", "l0.ts"]);
    }

    #[test]
    fn packages_come_first_when_there_is_too_much_for_one_picture() {
        let mut texts: Vec<(String, String)> =
            (0..30).map(|i| (format!("core/src/m{i}.rs"), "use crate::m0::x;\n".to_owned())).collect();
        texts.push(("core/src/lib.rs".into(), "//! Sells.\nmod m0;\n".into()));
        let read = |app: &str| {
            // One with nothing but the file it begins with is there, too.
            let texts = [&texts[..], &[("app/src/main.rs".into(), app.into())]].concat();
            let files: Vec<(&str, &str)> = texts.iter().map(|(path, text)| (&**path, &**text)).collect();
            map(&files, &CRATES)
        };
        // Then there is no use in a box with nearly everything.
        let small = read("use core::m1::x;\n").picture(&Scope::All);
        assert_eq!(names(&small.parts), ["core/src/", "app/main.rs"]);

        let map = read(&format!("use core::m1::x;\nfn main() {{\n{}}}\n", "    x();\n".repeat(15)));
        let picture = map.picture(&Scope::All);
        assert_eq!(
            (names(&picture.parts), said(&picture)),
            (vec!["core", "app"], vec!["app > core 1".into()])
        );
        assert_eq!((&*picture.parts[0].about, &*picture.parts[1].about), ("Sells.", ""));
        // All of them are in one folder, so there is nothing to put together.
        assert_eq!(map.picture(&picture.parts[0].scope).parts.len(), 31);
    }

    #[test]
    fn the_hottest_modules_have_the_strongest_color() {
        let hot = |depth: usize| {
            format!("function f() {{ {} x(); {} }}\n", "if (a) { ".repeat(depth), "} ".repeat(depth))
        };
        let files = [("a.ts", hot(8)), ("b.ts", hot(5)), ("c.ts", hot(3)), ("d.ts", hot(4))];
        let files = files.map(|(path, text)| code_metrics::read(path, &text).unwrap().unwrap());
        // Their heat is 108, 30 and 12, of 150 in all. The last one was changed too rarely.
        let changes = [vec![3], vec![2], vec![2], vec![1]];
        let map = Map::new("shop", &files, &[], &changes);
        let picture = map.picture(&Scope::All);
        let shades: BTreeMap<&str, usize> =
            picture.parts.iter().map(|part| (&*part.name, map.shade(part))).collect();
        assert_eq!(shades, BTreeMap::from([("a.ts", 3), ("b.ts", 2), ("c.ts", 1), ("d.ts", 0)]));
        assert_eq!(map.modules[0].hotspots().len(), 1);
    }
}
