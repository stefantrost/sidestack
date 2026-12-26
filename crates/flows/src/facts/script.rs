use super::{Binding, Expr, Facts, Place, TypeRef};
use crate::symbols::SymbolKind;
use crate::syntax::Node;
use crate::text::regex;

/// Stands for what it holds.
fn is_wrapper(name: &str) -> bool {
    matches!(name, "Promise" | "Array" | "ReadonlyArray" | "Set" | "Readonly" | "Partial" | "Required")
}

fn is_function(n: Node<'_>) -> bool {
    matches!(n.kind(), "arrow_function" | "function_expression" | "generator_function")
}

fn type_of(n: Option<Node<'_>>) -> Option<TypeRef> {
    let n = n?;
    match n.kind() {
        "type_identifier" | "identifier" => Some(TypeRef::new(n.text())),
        "nested_type_identifier" => {
            Some(TypeRef::within(Some(n.field("module")?.text()), n.field("name")?.text()))
        }
        "generic_type" => {
            let base = type_of(n.field("name"))?;
            if is_wrapper(&base.name) { type_of(n.field("type_arguments")?.kid(0)) } else { Some(base) }
        }
        "type_annotation" | "array_type" | "readonly_type" | "parenthesized_type" => type_of(n.kid(0)),
        // `X | undefined`
        "union_type" => {
            let mut parts = n.kids().filter_map(|k| type_of(Some(k)));
            parts.next().filter(|_| parts.next().is_none())
        }
        _ => None,
    }
}

fn expr(n: Option<Node<'_>>) -> Option<Expr> {
    let n = n?;
    match n.kind() {
        "identifier" | "this" | "super" => Some(Expr::name(n.text())),
        "member_expression" => Expr::member(expr(n.field("object")), n.field("property").map(Node::text)),
        "subscript_expression" => expr(n.field("object")),
        "call_expression" => Some(Expr::call(expr(n.field("function")))),
        "new_expression" => type_of(n.field("constructor")).map(Expr::New),
        "as_expression" | "satisfies_expression" => type_of(n.kid(1)).map(Expr::New),
        "await_expression" | "non_null_expression" | "parenthesized_expression" => expr(n.kid(0)),
        _ => None,
    }
}

fn import(n: Node<'_>, facts: &mut Facts) -> Option<()> {
    let path = n.field("source")?.text().trim_matches(['"', '\'']);
    for item in n.kids().find(|k| k.kind() == "import_clause")?.kids() {
        match item.kind() {
            "identifier" => facts.import(item.text(), path, Some("default")),
            "namespace_import" => facts.import(item.kid(0)?.text(), path, None),
            "named_imports" => {
                for one in item.kids().filter(|s| s.kind() == "import_specifier") {
                    let name = one.field("name")?.text();
                    facts.import(one.field("alias").map_or(name, Node::text), path, Some(name));
                }
            }
            _ => {}
        }
    }
    Some(())
}

/// The older way to import: `const { a, b: c } = require("./x")`
fn import_required(names: Node<'_>, path: &str, facts: &mut Facts) {
    if names.kind() == "identifier" {
        return facts.import(names.text(), path, None);
    }
    for one in names.kids() {
        if one.kind() == "shorthand_property_identifier_pattern" {
            facts.import(one.text(), path, Some(one.text()));
        } else if let (Some(name), Some(alias)) = (one.field("key"), one.field("value"))
            && one.kind() == "pair_pattern"
        {
            facts.import(alias.text(), path, Some(name.text()));
        }
    }
}

fn define_function(at: Node<'_>, name: &str, function: Node<'_>, place: &Place, facts: &mut Facts) {
    let symbol = facts.define(place, SymbolKind::Function, name, at.rows(), place.owner.as_deref());
    let inner = place.within(symbol);
    if let Some(owner) = place.owner.as_deref() {
        facts.bind(&inner, "this", Binding::typed(Some(TypeRef::new(owner))));
    }
    facts.symbols[symbol].returns = vec![type_of(function.field("return_type"))];
    for part in ["parameters", "parameter", "return_type", "body"] {
        visit_field(function, part, &inner, facts);
    }
}

fn define_type(n: Node<'_>, name: &str, body: Option<Node<'_>>, place: &Place, facts: &mut Facts) {
    let symbol = facts.define(place, SymbolKind::Type, name, n.rows(), None);
    let inner = place.owned(symbol, name);
    for heritage in n.kids().filter(|h| matches!(h.kind(), "class_heritage" | "extends_type_clause")) {
        let has_clauses = heritage.kind() == "class_heritage"
            && heritage.kid(0).is_some_and(|k| k.kind().ends_with("_clause"));
        let clauses = if has_clauses { heritage.kids().collect() } else { vec![heritage] };
        for base in clauses.into_iter().flat_map(Node::kids) {
            if let Some(ty) = type_of(Some(base)) {
                facts.symbols[symbol].bases.push(ty.clone());
                facts.ty(&inner, base, Some(ty));
            }
        }
    }
    if let Some(body) = body {
        visit(body, &inner, facts);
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

/// A function or method. Inside of a function it has no symbol of its own.
fn visit_function(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let homeless = n.kind() == "method_definition" && place.owner.is_none();
    match n.field("name") {
        Some(name) if !homeless && !facts.in_function(place) => {
            define_function(n, name.text(), n, place, facts)
        }
        _ => visit_kids(n, place, facts),
    }
}

/// A class, interface, type alias or enum. Inside of a function it has no symbol of its own.
fn visit_type_declaration(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let body = n.field("body").or_else(|| n.field("value"));
    match (n.field("name"), body) {
        (Some(name), _) if !facts.in_function(place) => define_type(n, name.text(), body, place, facts),
        (_, Some(body)) => visit(body, place, facts),
        _ => {}
    }
}

/// `x: T`, `x = new T()` or `x = () => {...}` in a class.
fn visit_class_field(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(name) = n.field("name").or_else(|| n.field("property")).map(Node::text) else {
        return visit_kids(n, place, facts);
    };
    let value = n.field("value");
    let is_method = !facts.in_function(place) && place.owner.is_some();
    if let Some(function) = value.filter(|v| is_method && is_function(*v)) {
        return define_function(n, name, function, place, facts);
    }
    let made = || match expr(value) {
        Some(Expr::New(ty)) => Some(ty),
        _ => None,
    };
    if let Some(ty) = type_of(n.field("type")).or_else(made) {
        facts.symbols[place.symbol].fields.insert(name.to_owned(), ty);
    }
    visit_kids(n, place, facts);
}

/// A property or method that a type only describes.
fn visit_signature(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.kind() == "property_signature" {
        if let (Some(name), Some(ty)) = (n.field("name"), type_of(n.field("type"))) {
            facts.symbols[place.symbol].fields.insert(name.text().to_owned(), ty);
        }
    } else if let (Some(owner), Some(name)) = (place.owner.as_deref(), n.field("name")) {
        let symbol = facts.define(place, SymbolKind::Function, name.text(), n.rows(), Some(owner));
        facts.symbols[symbol].returns = vec![type_of(n.field("return_type"))];
        facts.symbols[symbol].bodiless = true;
    }
    visit_kids(n, place, facts);
}

/// The path in `require("path")`.
fn required_path(value: Node<'_>) -> Option<&str> {
    let text = value.text();
    if !text.starts_with("require(") {
        return None;
    }
    let found = regex!(r#"^require\(\s*["'`]([^"'`]+)["'`]\s*\)$"#).captures(text)?;
    found.get(1).map(|path| path.as_str())
}

fn visit_variable(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(name) = n.field("name") else { return visit_kids(n, place, facts) };
    let value = n.field("value");
    if let Some(path) = value.and_then(required_path) {
        return import_required(name, path, facts);
    }
    if name.kind() != "identifier" {
        return visit_kids(n, place, facts);
    }
    if let Some(function) = value.filter(|v| facts.at_top(place) && is_function(*v)) {
        return define_function(n, name.text(), function, place, facts);
    }
    let ty = type_of(n.field("type"));
    facts.bind(
        place,
        name.text(),
        if ty.is_some() { Binding::typed(ty) } else { Binding::value(expr(value)) },
    );
    visit_field(n, "type", place, facts);
    visit_field(n, "value", place, facts);
}

fn bind_parameter(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(name) = n.field("pattern").filter(|p| p.kind() == "identifier") else { return };
    let ty = type_of(n.field("type"));
    facts.bind(place, name.text(), Binding::typed(ty.clone()));
    // `constructor(private x: T)` declares a field.
    if let Some(ty) = ty.filter(|_| n.kid(0).is_some_and(|k| k.kind() == "accessibility_modifier"))
        && let Some(class) = facts.type_named(place.owner.as_deref())
    {
        class.fields.insert(name.text().to_owned(), ty);
    }
}

/// Whatever gives a name to a value: variables and parameters.
fn visit_binding(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.kind() == "variable_declarator" {
        return visit_variable(n, place, facts);
    }
    bind_parameter(n, place, facts);
    visit_kids(n, place, facts);
}

/// `<Component attribute={...}>` calls the component. Lowercase names are plain HTML.
fn visit_element(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if let Some(name) =
        n.field("name").filter(|name| name.text().starts_with(|c: char| c.is_ascii_uppercase()))
    {
        facts.call(place, name, expr(Some(name)));
    }
    for attribute in n.fields("attribute") {
        visit(attribute, place, facts);
    }
}

/// Whatever runs other code: `f()`, `new T()` and `<Component>`.
fn visit_call(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.kind() {
        "new_expression" => facts.call(place, n, expr(n.field("constructor"))),
        "call_expression" => {
            let Some(function) = n.field("function") else { return visit_kids(n, place, facts) };
            facts.call(place, function, expr(Some(function)));
            match function.kind() {
                "member_expression" => visit_field(function, "object", place, facts),
                "identifier" => {}
                _ => visit(function, place, facts),
            }
            visit_field(n, "type_arguments", place, facts);
        }
        _ => return visit_element(n, place, facts),
    }
    visit_field(n, "arguments", place, facts);
}

/// `x` or `x.y` outside of a call, which can hand a function over.
fn visit_value(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.kind() == "member_expression" {
        facts.value(place, n, expr(Some(n)));
        visit_field(n, "object", place, facts);
    } else if matches!(
        n.above(),
        "arguments" | "pair" | "array" | "return_statement" | "jsx_expression" | "variable_declarator"
    ) {
        facts.value(place, n, expr(Some(n)));
    }
}

pub(super) fn visit(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.kind() {
        "import_statement" => {
            import(n, facts);
        }
        "function_declaration" | "generator_function_declaration" | "method_definition" => {
            visit_function(n, place, facts)
        }
        "class_declaration"
        | "abstract_class_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "enum_declaration" => visit_type_declaration(n, place, facts),
        "public_field_definition" | "field_definition" => visit_class_field(n, place, facts),
        "property_signature" | "method_signature" => visit_signature(n, place, facts),
        "variable_declarator" | "required_parameter" | "optional_parameter" => visit_binding(n, place, facts),
        "type_identifier" | "nested_type_identifier" => facts.ty(place, n, type_of(Some(n))),
        "call_expression" | "new_expression" | "jsx_opening_element" | "jsx_self_closing_element" => {
            visit_call(n, place, facts)
        }
        "member_expression" | "identifier" => visit_value(n, place, facts),
        _ => visit_kids(n, place, facts),
    }
}
