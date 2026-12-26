use super::{Binding, Expr, Facts, Impl, Place, TypeRef};
use crate::symbols::SymbolKind;
use crate::syntax::Node;

/// Has methods of its own, and what it holds has to be taken out.
fn is_wrapper(name: &str) -> bool {
    matches!(name, "Option" | "Result" | "Vec" | "VecDeque")
}

/// Passes method calls through to what it holds, at least once it is locked.
fn is_pointer(name: &str) -> bool {
    matches!(name, "Box" | "Rc" | "Arc" | "Mutex" | "RwLock" | "RefCell" | "Cell" | "Ref" | "RefMut")
}

fn type_of(n: Option<Node<'_>>) -> Option<TypeRef> {
    let n = n?;
    match n.kind() {
        "type_identifier" => Some(TypeRef::new(n.text())),
        "scoped_type_identifier" => {
            Some(TypeRef::within(n.field("path").map(Node::text), n.field("name")?.text()))
        }
        "generic_type" => {
            let base = type_of(n.field("type"))?;
            let inner = || type_of(n.field("type_arguments")?.kid(0));
            match &*base.name {
                name if is_wrapper(name) => inner().map(wrapped),
                name if is_pointer(name) => inner(),
                _ => Some(base),
            }
        }
        "reference_type" => type_of(n.field("type")),
        "array_type" => type_of(n.field("element")).map(wrapped),
        "dynamic_type" | "abstract_type" => type_of(n.field("trait")),
        _ => None,
    }
}

fn wrapped(ty: TypeRef) -> TypeRef {
    TypeRef { wrapped: ty.wrapped + 1, ..ty }
}

/// `of::name`
fn in_path(of: Option<Expr>, name: Option<&str>) -> Option<Expr> {
    let of = of.map(|of| match of {
        Expr::Name { name, .. } => Expr::Name { name, path: true },
        other => other,
    });
    Expr::member(of, name)
}

fn expr(n: Option<Node<'_>>) -> Option<Expr> {
    let n = n?;
    match n.kind() {
        "identifier" | "type_identifier" | "self" | "super" | "crate" => Some(Expr::name(n.text())),
        "field_expression" => Expr::member(expr(n.field("value")), n.field("field").map(Node::text)),
        "scoped_identifier" | "scoped_type_identifier" => {
            in_path(expr(n.field("path")), n.field("name").map(Node::text))
        }
        "generic_type" | "generic_function" => expr(n.field("type").or_else(|| n.field("function"))),
        "call_expression" => Some(Expr::call(expr(n.field("function")))),
        "struct_expression" => type_of(n.field("name")).map(Expr::New),
        "reference_expression" => expr(n.field("value")),
        "try_expression" | "index_expression" => expr(n.kid(0)).map(Expr::taken_out),
        "await_expression" | "parenthesized_expression" | "unary_expression" => expr(n.kid(0)),
        _ => None,
    }
}

/// `x`, `mut x`, `&x`, `Some(x)`, `Ok(x)`: the one name the pattern binds, and how often it takes something out. `None`
/// for that when it is something else that the value holds, as in `Err(x)`.
fn pattern_name(n: Option<Node<'_>>) -> Option<(&str, Option<usize>)> {
    let n = n?;
    match n.kind() {
        "identifier" => Some((n.text(), Some(0))),
        "mut_pattern" | "reference_pattern" => pattern_name(n.last_kid()),
        "tuple_struct_pattern" if n.kid(2).is_none() => {
            let is_inside = matches!(n.field("type")?.text(), "Some" | "Ok");
            let (name, taken_out) = pattern_name(n.kid(1))?;
            Some((name, taken_out.filter(|_| is_inside).map(|times| times + 1)))
        }
        _ => None,
    }
}

fn bind_pattern(
    pattern: Option<Node<'_>>,
    ty: Option<Node<'_>>,
    value: Option<Node<'_>>,
    place: &Place,
    facts: &mut Facts,
) {
    // let (a, Some(b)) = (x, y)
    if let (Some(names), Some(values)) = (pattern, value)
        && names.kind() == "tuple_pattern"
        && values.kind() == "tuple_expression"
    {
        let mut values = values.kids();
        for name in names.kids() {
            bind_pattern(Some(name), None, values.next(), place, facts);
        }
        return;
    }
    if let Some((name, taken_out)) = pattern_name(pattern) {
        let Some(taken_out) = taken_out else { return facts.bind(place, name, Binding::default()) };
        let value = (0..taken_out).fold(expr(value), |value, _| value.map(Expr::taken_out));
        if let Some(times) = value.as_ref().and_then(|value| value.taken_from(name)) {
            return facts.take_out(place, name, times);
        }
        facts.bind(
            place,
            name,
            if ty.is_some() { Binding::typed(type_of(ty)) } else { Binding::value(value) },
        );
    }
}

/// `let` and the like bind a name for what comes after them, a loop and an arm for what is in them.
fn visit_binding(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if matches!(n.kind(), "for_expression" | "match_arm") {
        bind(n, place, facts);
        visit_kids(n, place, facts);
    } else {
        visit_kids(n, place, facts);
        bind(n, place, facts);
    }
}

fn bind(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let (pattern, value) = (n.field("pattern"), n.field("value"));
    match n.kind() {
        // Each of a list
        "for_expression" => {
            if let Some((name, _)) = pattern_name(pattern) {
                facts.bind(place, name, Binding::value(expr(value).map(Expr::taken_out)));
            }
        }
        "match_arm" => {
            let matched = n.parent().and_then(Node::parent).and_then(|n| n.field("value"));
            bind_pattern(pattern.and_then(|pattern| pattern.kid(0)), None, matched, place, facts);
        }
        _ => bind_pattern(pattern, n.field("type"), value, place, facts),
    }
}

/// In `room.map(|room| ..)`, the name holds what was inside.
fn take_into_closure(called: Node<'_>, arguments: Option<Node<'_>>, place: &Place, facts: &mut Facts) {
    let closure =
        arguments.and_then(|arguments| arguments.kid(0)).filter(|n| n.kind() == "closure_expression");
    let given = closure.and_then(|closure| closure.field("parameters")).and_then(|list| list.kid(0));
    let (Some((name, _)), Some(on)) = (pattern_name(given), expr(called.field("value"))) else { return };
    if let Some(times) = on.taken_from(name) {
        facts.take_out(place, name, times + 1);
    }
}

fn import(n: Node<'_>, prefix: &[String], facts: &mut Facts) {
    let with = |path: Option<Node<'_>>| {
        let own = path.map(|p| {
            p.text().split("::").map(|s| s.split_whitespace().collect::<String>()).collect::<Vec<_>>()
        });
        prefix.iter().cloned().chain(own.into_iter().flatten()).collect::<Vec<_>>()
    };
    match n.kind() {
        "use_as_clause" => add_import(with(n.field("path")), n.field("alias").map(Node::text), facts),
        "scoped_use_list" => {
            let inner = with(n.field("path"));
            for item in n.field("list").into_iter().flat_map(Node::kids) {
                import(item, &inner, facts);
            }
        }
        "use_list" => {
            for item in n.kids() {
                import(item, prefix, facts);
            }
        }
        "use_wildcard" | "line_comment" | "block_comment" => {}
        _ => add_import(with(Some(n)), None, facts),
    }
}

fn add_import(mut path: Vec<String>, alias: Option<&str>, facts: &mut Facts) {
    // `use a::b::{self, c}`
    if path.last().is_some_and(|last| last == "self") {
        path.pop();
    }
    if let Some(name) = alias.map(str::to_owned).or_else(|| path.last().cloned()) {
        facts.import(&name, path.join("::"), None);
    }
}

/// Macro arguments are bare tokens, so calls inside `format!(...)` have to be spotted by shape.
fn tokens(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let mut so_far: Option<Expr> = None;
    let mut before: Option<Node<'_>> = None;
    for token in n.all_kids() {
        match token.kind() {
            "identifier" | "self" | "type_identifier" | "crate" => {
                so_far = match before.map(Node::kind) {
                    Some("::") => in_path(so_far, Some(token.text())),
                    Some(".") => Expr::member(so_far, Some(token.text())),
                    _ => Some(Expr::name(token.text())),
                };
            }
            "token_tree" => {
                let name = before.filter(|b| b.kind() == "identifier" && token.text().starts_with('('));
                so_far = name.zip(so_far).map(|(name, function)| {
                    facts.call(place, name, Some(function.clone()));
                    Expr::call(Some(function))
                });
                tokens(token, place, facts);
            }
            "." | "::" => {}
            "?" => so_far = so_far.map(Expr::taken_out),
            _ => so_far = None,
        }
        before = Some(token);
    }
}

fn define_type(n: Node<'_>, name: &str, place: &Place, facts: &mut Facts) {
    let symbol = facts.define(place, SymbolKind::Type, name, n.rows(), None);
    let Some(body) = n.field("body") else { return };
    if n.kind() == "trait_item" {
        return visit_kids(body, &place.owned(symbol, name), facts);
    }
    for field in body.kids().filter(|f| f.kind() == "field_declaration") {
        if let (Some(name), Some(ty)) = (field.field("name"), type_of(field.field("type"))) {
            facts.symbols[symbol].fields.insert(name.text().to_owned(), ty);
        }
    }
    visit(body, &place.within(symbol), facts);
}

fn define_function(n: Node<'_>, name: &str, place: &Place, facts: &mut Facts) {
    let body = n.field("body");
    let symbol = facts.define(place, SymbolKind::Function, name, n.rows(), place.owner.as_deref());
    let inner = place.within(symbol);
    if let Some(owner) = place.owner.as_deref() {
        facts.bind(&inner, "self", Binding::typed(Some(TypeRef::new(owner))));
    }
    facts.symbols[symbol].returns = vec![type_of(n.field("return_type"))];
    facts.symbols[symbol].bodiless = body.is_none();
    for part in [n.field("parameters"), n.field("return_type"), body].into_iter().flatten() {
        visit(part, &inner, facts);
    }
}

fn visit_kids(n: Node<'_>, place: &Place, facts: &mut Facts) {
    for kid in n.kids() {
        visit(kid, place, facts);
    }
}

fn visit_field(n: Node<'_>, name: &str, place: &Place, facts: &mut Facts) {
    if let Some(part) = n.field(name) {
        visit(part, place, facts);
    }
}

fn visit_use(n: Node<'_>, facts: &mut Facts) {
    if let Some(what) = n.field("argument") {
        import(what, &[], facts);
    }
}

fn visit_mod(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let tests = n.field("name").is_some_and(|name| name.text() == "tests");
    visit_field(n, "body", &Place { test: place.test || tests, ..place.clone() }, facts);
}

fn visit_impl(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let ty = type_of(n.field("type"));
    let owner = ty.as_ref().map(|t| t.name.as_str().into());
    if let (Some(ty), Some(of)) = (ty, type_of(n.field("trait"))) {
        facts.impls.push(Impl { ty, of });
    }
    if let Some(body) = n.field("body") {
        visit_kids(body, &Place { owner, ..place.clone() }, facts);
    }
}

/// A type or a function. Inside of a function it has no symbol of its own.
fn visit_definition(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.field("name") {
        Some(name) if !facts.in_function(place) => {
            let is_function = matches!(n.kind(), "function_item" | "function_signature_item");
            let define = if is_function { define_function } else { define_type };
            define(n, name.text(), place, facts);
        }
        _ => visit_field(n, "body", place, facts),
    }
}

/// The name of a type. `Self` says nothing new.
fn visit_type_name(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.text() != "Self" {
        facts.ty(place, n, type_of(Some(n)));
    }
}

fn visit_macro(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if let Some(arguments) = n.kids().find(|k| k.kind() == "token_tree") {
        tokens(arguments, place, facts);
    }
}

fn visit_call(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(called) = n.field("function") else { return visit_kids(n, place, facts) };
    facts.call(place, called, expr(Some(called)));
    let function =
        if called.kind() == "generic_function" { called.field("function").unwrap_or(called) } else { called };
    match function.kind() {
        "field_expression" => {
            visit_field(function, "value", place, facts);
            let taken = facts.taken.len();
            take_into_closure(function, n.field("arguments"), place, facts);
            visit_field(n, "arguments", place, facts);
            return facts.taken.truncate(taken);
        }
        "identifier" | "scoped_identifier" => {}
        _ => visit(function, place, facts),
    }
    visit_field(n, "arguments", place, facts);
}

/// `x` or `a::x` outside of a call, which can hand a function over.
fn visit_value(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.kind() == "scoped_identifier" || matches!(n.above(), "arguments" | "field_initializer") {
        facts.value(place, n, expr(Some(n)));
    }
}

pub(super) fn visit(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let taken = facts.taken.len();
    visit_any(n, place, facts);
    if matches!(n.kind(), "block" | "if_expression" | "while_expression" | "match_arm") {
        facts.taken.truncate(taken);
    }
}

fn visit_any(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.kind() {
        "use_declaration" => visit_use(n, facts),
        "mod_item" => visit_mod(n, place, facts),
        "impl_item" => visit_impl(n, place, facts),
        "struct_item" | "enum_item" | "trait_item" | "function_item" | "function_signature_item" => {
            visit_definition(n, place, facts)
        }
        "parameter" | "let_declaration" | "let_condition" | "for_expression" | "match_arm" => {
            visit_binding(n, place, facts)
        }
        "type_identifier" | "scoped_type_identifier" => visit_type_name(n, place, facts),
        "macro_invocation" => visit_macro(n, place, facts),
        "call_expression" => visit_call(n, place, facts),
        "scoped_identifier" | "identifier" => visit_value(n, place, facts),
        _ => visit_kids(n, place, facts),
    }
}
