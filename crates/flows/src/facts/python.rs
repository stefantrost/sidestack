use super::{Binding, Expr, Facts, Place, TypeRef};
use crate::symbols::SymbolKind;
use crate::syntax::Node;
use crate::text::regex;

/// Stands for what it holds.
fn is_wrapper(name: &str) -> bool {
    matches!(
        name,
        "Optional" | "list" | "List" | "Sequence" | "Iterable" | "Iterator" | "set" | "Set" | "Type" | "type"
    )
}

fn type_of(n: Option<Node<'_>>) -> Option<TypeRef> {
    let n = n?;
    match n.kind() {
        "type" => type_of(n.kid(0)),
        "identifier" => (n.text() != "None").then(|| TypeRef::new(n.text())),
        "attribute" => Some(TypeRef::within(Some(n.field("object")?.text()), n.field("attribute")?.text())),
        // "Name" of a class that comes later
        "string" => regex!(r#"^["'](\w+)["']$"#).captures(n.text()).map(|m| TypeRef::new(&m[1])),
        "generic_type" => {
            let base = n.kid(0)?.text();
            if is_wrapper(base) { type_of(n.kid(1)?.kid(0)) } else { Some(TypeRef::new(base)) }
        }
        // `X | None`
        "binary_operator" => type_of(n.field("left")),
        _ => None,
    }
}

fn expr(n: Option<Node<'_>>) -> Option<Expr> {
    let n = n?;
    match n.kind() {
        "identifier" => Some(Expr::name(n.text())),
        "attribute" => Expr::member(expr(n.field("object")), n.field("attribute").map(Node::text)),
        "call" => Some(Expr::call(expr(n.field("function")))),
        "await" | "parenthesized_expression" => expr(n.kid(0)),
        "subscript" => expr(n.field("value")),
        _ => None,
    }
}

fn import(items: impl Iterator<Item = Option<(String, String)>>, module: Option<&str>, facts: &mut Facts) {
    for (alias, name) in items.flatten() {
        match module {
            Some(module) => facts.import(&alias, module, Some(&name)),
            None => facts.import(&alias, name, None),
        }
    }
}

/// `a` or `a as b`: the name it gets here, and its own.
fn imported(n: Node<'_>) -> Option<(String, String)> {
    let (alias, name) =
        if n.kind() == "aliased_import" { (n.field("alias")?, n.field("name")?) } else { (n, n) };
    Some((alias.text().to_owned(), name.text().to_owned()))
}

fn define_class(n: Node<'_>, name: &str, body: Node<'_>, place: &Place, facts: &mut Facts) {
    let symbol = facts.define(place, SymbolKind::Type, name, n.rows(), None);
    let inner = place.owned(symbol, name);
    for base in n.field("superclasses").into_iter().flat_map(Node::kids) {
        if let Some(ty) = type_of(Some(base)) {
            facts.symbols[symbol].bases.push(ty.clone());
            facts.ty(&inner, base, Some(ty));
        }
    }
    for assignment in body
        .kids()
        .filter(|s| s.kind() == "expression_statement")
        .filter_map(|s| s.kid(0))
        .filter(|a| a.kind() == "assignment")
    {
        if let (Some(name), Some(ty)) = (assignment.field("left"), type_of(assignment.field("type"))) {
            facts.symbols[symbol].fields.insert(name.text().to_owned(), ty);
        }
    }
    visit(body, &inner, facts);
}

fn define_function(n: Node<'_>, name: &str, body: Node<'_>, place: &Place, facts: &mut Facts) {
    let owner = place.owner.as_deref();
    let symbol = facts.define(place, SymbolKind::Function, name, n.rows(), owner);
    let inner = place.within(symbol);
    let parameters = n.field("parameters");
    if let (Some(owner), Some(first)) =
        (owner, parameters.and_then(|p| p.kid(0)).filter(|p| p.kind() == "identifier"))
    {
        facts.bind(&inner, first.text(), Binding::typed(Some(TypeRef::new(owner))));
    }
    facts.symbols[symbol].returns = vec![type_of(n.field("return_type"))];
    if let Some(parameters) = parameters {
        visit(parameters, &inner, facts);
    }
    visit(body, &inner, facts);
}

/// `self.x = Thing()` says what the field holds.
fn learn_field(left: Node<'_>, value: Option<&Expr>, place: &Place, facts: &mut Facts) -> Option<()> {
    let Some(Expr::Call(Some(function))) = value else { return None };
    let Expr::Name { name: class, .. } = function.as_ref() else { return None };
    if left.kind() != "attribute" || left.field("object")?.text() != "self" {
        return None;
    }
    let field = left.field("attribute")?.text().to_owned();
    let owner = facts.type_named(Some(place.owner.as_deref()?))?;
    owner.fields.entry(field).or_insert_with(|| TypeRef::new(class));
    Some(())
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

/// A class or a function. Inside of a function it has no symbol of its own.
fn visit_definition(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match (n.field("name"), n.field("body")) {
        (Some(name), Some(body)) if !facts.in_function(place) => {
            let define = if n.kind() == "class_definition" { define_class } else { define_function };
            define(n, name.text(), body, place, facts);
        }
        _ => visit_field(n, "body", place, facts),
    }
}

fn visit_typed_parameter(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let ty = type_of(n.field("type"));
    if let Some(name) = n.field("name").or_else(|| n.kid(0)) {
        facts.bind(place, name.text(), Binding::typed(ty.clone()));
    }
    facts.ty(place, n, ty);
}

fn visit_assignment(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(left) = n.field("left") else { return visit_kids(n, place, facts) };
    let (ty, right) = (type_of(n.field("type")), n.field("right"));
    let value = expr(right);
    learn_field(left, value.as_ref(), place, facts);
    if left.kind() == "identifier" && (ty.is_some() || right.is_some()) {
        facts.bind(place, left.text(), if ty.is_some() { Binding::typed(ty) } else { Binding::value(value) });
    }
    if let Some(right) = right {
        visit(right, place, facts);
    }
}

fn visit_call(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(function) = n.field("function") else { return visit_kids(n, place, facts) };
    facts.call(place, function, expr(Some(function)));
    match function.kind() {
        "attribute" => visit_field(function, "object", place, facts),
        "identifier" => {}
        _ => visit(function, place, facts),
    }
    visit_field(n, "arguments", place, facts);
}

/// `x` or `x.y` outside of a call, which can hand a function over.
fn visit_value(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.kind() == "attribute" {
        facts.value(place, n, expr(Some(n)));
        visit_field(n, "object", place, facts);
    } else if matches!(n.above(), "argument_list" | "keyword_argument" | "pair") {
        facts.value(place, n, expr(Some(n)));
    }
}

pub(super) fn visit(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.kind() {
        "import_statement" => import(n.kids().map(imported), None, facts),
        "import_from_statement" => {
            if let Some(module) = n.field("module_name") {
                import(n.fields("name").into_iter().map(imported), Some(module.text()), facts);
            }
        }
        "class_definition" | "function_definition" => visit_definition(n, place, facts),
        "typed_parameter" | "typed_default_parameter" => visit_typed_parameter(n, place, facts),
        "assignment" => visit_assignment(n, place, facts),
        "call" => visit_call(n, place, facts),
        "attribute" | "identifier" => visit_value(n, place, facts),
        _ => visit_kids(n, place, facts),
    }
}
