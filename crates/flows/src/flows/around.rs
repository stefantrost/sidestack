//! What runs before a request without being a function next to its path: decorators, what FastAPI is told that a function
//! depends on, and middleware for many requests at once.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::finder::Finder;
use super::marks::Hand;
use super::requests::Request;
use crate::syntax::Node;
use crate::text::{last_name, regex};

/// What the syntax tree of a file says about this.
#[derive(Debug, Default)]
pub(super) struct Around {
    /// What a function needs, by the line of its name.
    needs: Vec<(usize, Need)>,
    /// `User = Annotated[str, Depends(signed_in)]`: the type, and the function.
    types: Vec<(String, String)>,
    /// `app.use(signed_in)`: what it is handed to, and the name.
    shared: Vec<(String, String)>,
}

#[derive(Debug)]
enum Need {
    Function(String),
    /// Can be one of those that need a function.
    Type(String),
}

/// What routers are often called. In Express, the one with the middleware is rarely the one with the routes.
const ROUTERS: [&str; 6] = ["app", "api", "router", "server", "r", "mux"];

impl Around {
    pub(super) fn read(root: Node<'_>) -> Self {
        let mut around = Self::default();
        if !regex!(r"(?i)\b(depends|security|use|with|middleware|layer|before_\w+)\b|_middleware\b|_layer\b")
            .is_match(root.text())
        {
            return around;
        }
        for n in root.find_all(&["decorated_definition", "assignment", "call", "call_expression"]) {
            match n.kind() {
                "decorated_definition" => around.add_decorated(n),
                "assignment" => around.add_type(n),
                _ => around.add_call(n),
            }
        }
        around
    }

    fn add_decorated(&mut self, n: Node<'_>) {
        let Some(definition) = n.field("definition") else { return };
        let Some(name) = definition.field("name") else { return };
        let decorators: Vec<Node<'_>> = n.kids().filter(|kid| kid.kind() == "decorator").collect();
        let parameters = definition.field("parameters");
        let line = name.row();
        for part in decorators.iter().copied().chain(parameters) {
            self.needs.extend(functions_in(part).map(|function| (line, Need::Function(function))));
        }
        let types = parameters.into_iter().flat_map(|all| all.find_all(&["type"]));
        self.needs.extend(types.map(|one| (line, Need::Type(one.text().to_owned()))));
        for to in decorators.iter().filter_map(|decorator| decorator.kid(0)) {
            let to = to.field("function").unwrap_or(to).text();
            if matches!(last_name(to), "before_request" | "before_app_request" | "middleware") {
                self.shared.push((String::new(), name.text().to_owned()));
            }
        }
    }

    fn add_type(&mut self, n: Node<'_>) {
        let (Some(name), Some(value)) = (n.field("left"), n.field("right")) else { return };
        if value.text().starts_with("Annotated[") {
            self.types.extend(functions_in(value).map(|function| (name.text().to_owned(), function)));
        }
    }

    fn add_call(&mut self, n: Node<'_>) {
        let (Some(to), Some(given)) = (n.field("function"), n.field("arguments")) else { return };
        let (router, called) = to.text().rsplit_once('.').unwrap_or_default();
        let mut add = |router: &str, name: String| self.shared.push((router.to_owned(), name));
        match called {
            "use" | "Use" | "With" => given.kids().filter_map(named).for_each(|name| add(router, name)),
            "add_middleware" => given.kids().take(1).filter_map(named).for_each(|name| add("", name)),
            "layer" | "route_layer" => given.kids().filter_map(named).for_each(|name| add("", name)),
            // The same for one request belongs to its function.
            _ if n.parent().is_some_and(|parent| parent.kind() == "decorator") => {}
            _ => {
                let is_wanted = |given: &Node<'_>| {
                    given.kind() == "keyword_argument"
                        && given.field("name").is_some_and(|name| name.text() == "dependencies")
                };
                given.kids().filter(is_wanted).flat_map(functions_in).for_each(|name| add("", name));
            }
        }
    }
}

/// What FastAPI is told to call: `Depends(signed_in)`
fn functions_in(n: Node<'_>) -> impl Iterator<Item = String> {
    n.find_all(&["call"]).into_iter().filter_map(|call| {
        let is_wanted = matches!(last_name(call.field("function")?.text()), "Depends" | "Security");
        let given = call.field("arguments")?.kid(0).filter(|_| is_wanted)?;
        named(given)
    })
}

/// The name of a function that is handed over, or of what makes it: `auth`, `auth({})`, `Auth::new()`, `from_fn(auth)`
fn named(n: Node<'_>) -> Option<String> {
    let name = |n: Node<'_>| {
        let is_name = regex!(r"^[A-Za-z_$][\w$]*((\.|::)[A-Za-z_$][\w$]*)*$").is_match(n.text());
        is_name.then(|| last_name(n.text()).to_owned())
    };
    let Some(maker) = n.field("function") else { return name(n) };
    let made = maker.text().rsplit_once("::").map(|(of, _)| last_name(of).to_owned());
    let maker = name(maker)?;
    match maker.as_str() {
        // Such as the routes of another file.
        "require" => None,
        "from_fn" | "from_fn_with_state" => name(n.field("arguments")?.last_kid()?),
        _ => Some(made.unwrap_or(maker)),
    }
}

impl Finder<'_> {
    /// Types that stand for something that a function needs, from all files.
    pub(super) fn needed_by_type(&self) -> HashMap<&str, &str> {
        let types = self.live_files().flat_map(|(_, (marks, _))| &marks.around.types);
        types.map(|(name, function)| (name.as_str(), function.as_str())).collect()
    }

    /// Names of what the function of a route needs, and of its decorators, in the order they run.
    pub(super) fn around(&self, file: usize, hand: &Hand, types: &HashMap<&str, &str>) -> Vec<String> {
        let Some((marks, _)) = self.found[file].as_ref().filter(|_| hand.to.starts_with('@')) else {
            return Vec::new();
        };
        let needs = marks.around.needs.iter().filter(|(line, _)| *line == hand.line);
        let needs = needs.filter_map(|(_, need)| match need {
            Need::Function(name) => Some(name.as_str()),
            Need::Type(name) => types.get(name.as_str()).copied(),
        });
        // One that stands above the route isn't in what the route gets.
        let below = marks.hands.iter().skip_while(|other| !std::ptr::eq(*other, hand)).skip(1);
        let below = below.take_while(|other| other.line == hand.line && other.to.starts_with('@'));
        let below = below.filter(|other| self.route_name(file, other).is_none());
        let names = needs.chain(below.map(|other| last_name(other.to.trim_start_matches('@'))));
        names.map(str::to_owned).collect()
    }

    /// Names of what runs before many requests at once, in files of the same languages as those.
    pub(super) fn shared(&self, requests: &[Request<'_>]) -> Vec<String> {
        let lang = |file: usize| self.code.files[file].lang;
        let langs: HashSet<&str> = requests.iter().map(|r| lang(self.code.symbols[r.table].file)).collect();
        let routers = requests.iter().filter_map(|r| r.hand.to.trim_start_matches('@').rsplit_once('.'));
        let routers: HashSet<&str> = routers.map(|(router, _)| router).chain(ROUTERS).collect();
        let files = self.live_files().filter(|(file, _)| langs.contains(lang(*file)));
        let shared = files.flat_map(|(_, (marks, _))| &marks.around.shared);
        let shared = shared.filter(|(to, _)| to.is_empty() || routers.contains(to.as_str()));
        let names: BTreeSet<&String> = shared.map(|(_, name)| name).collect();
        names.into_iter().filter(|name| !routers.contains(name.as_str())).cloned().collect()
    }
}
