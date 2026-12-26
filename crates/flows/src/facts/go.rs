use super::{Binding, Expr, Facts, Place, TypeRef};
use crate::symbols::SymbolKind;
use crate::syntax::Node;
use crate::text::regex;

fn type_of(n: Option<Node<'_>>) -> Option<TypeRef> {
    let n = n?;
    match n.kind() {
        "type_identifier" => Some(TypeRef::new(n.text())),
        "qualified_type" => Some(TypeRef::within(Some(n.field("package")?.text()), n.field("name")?.text())),
        "slice_type" | "array_type" | "implicit_length_array_type" => type_of(n.field("element")),
        "map_type" | "channel_type" => type_of(n.field("value")),
        "generic_type" => type_of(n.field("type")),
        "pointer_type" | "parenthesized_type" => type_of(n.kid(0)),
        _ => None,
    }
}

fn expr(n: Option<Node<'_>>) -> Option<Expr> {
    let n = n?;
    match n.kind() {
        "identifier" => Some(Expr::name(n.text())),
        "selector_expression" => Expr::member(expr(n.field("operand")), n.field("field").map(Node::text)),
        "call_expression" => {
            let function = n.field("function");
            if function.is_some_and(|f| f.kind() == "identifier" && matches!(f.text(), "make" | "new")) {
                return type_of(n.field("arguments")?.kid(0)).map(Expr::New);
            }
            Some(Expr::call(expr(function)))
        }
        "composite_literal" | "type_assertion_expression" | "type_conversion_expression" => {
            type_of(n.field("type")).map(Expr::New)
        }
        "unary_expression" | "index_expression" | "slice_expression" => expr(n.field("operand")),
        "parenthesized_expression" => expr(n.kid(0)),
        _ => None,
    }
}

fn bind_parameters(list: Option<Node<'_>>, place: &Place, facts: &mut Facts) {
    for parameter in list.into_iter().flat_map(Node::kids) {
        let ty = type_of(parameter.field("type"));
        // Unknown types are bound too: the name then hides a function of the package.
        for name in parameter.fields("name") {
            facts.bind(place, name.text(), Binding::typed(ty.clone()));
        }
    }
}

fn results(n: Option<Node<'_>>) -> Vec<Option<TypeRef>> {
    let Some(n) = n else { return Vec::new() };
    if n.kind() != "parameter_list" {
        return vec![type_of(Some(n))];
    }
    n.kids().flat_map(|p| vec![type_of(p.field("type")); p.fields("name").len().max(1)]).collect()
}

fn bind_all(names: &[Node<'_>], values: &[Node<'_>], ty: Option<&TypeRef>, place: &Place, facts: &mut Facts) {
    for (i, name) in names.iter().enumerate() {
        let binding = if let Some(ty) = ty {
            Binding::typed(Some(ty.clone()))
        } else if values.len() == names.len() {
            Binding::value(expr(Some(values[i])))
        } else {
            Binding { result: i, ..Binding::value(expr(values.first().copied())) }
        };
        facts.bind(place, name.text(), binding);
    }
}

fn define_function(
    at: Node<'_>,
    name: &str,
    function: Node<'_>,
    owner: Option<&str>,
    place: &Place,
    facts: &mut Facts,
) {
    let symbol = facts.define(place, SymbolKind::Function, name, at.rows(), owner);
    let inner = place.within(symbol);
    let result = function.field("result");
    bind_parameters(function.field("receiver"), &inner, facts);
    bind_parameters(function.field("parameters"), &inner, facts);
    bind_parameters(result.filter(|r| r.kind() == "parameter_list"), &inner, facts);
    facts.symbols[symbol].returns = results(result);
    for part in [function.field("parameters"), result, function.field("body")].into_iter().flatten() {
        visit(part, &inner, facts);
    }
}

/// Fields of a struct. An embedded type is a field and a base at once.
fn learn_fields(structure: Node<'_>, symbol: usize, facts: &mut Facts) {
    let fields = structure.kid(0).into_iter().flat_map(Node::kids);
    for field in fields.filter(|f| f.kind() == "field_declaration") {
        let Some(t) = type_of(field.field("type")) else { continue };
        let names = field.fields("name");
        let raw = &mut facts.symbols[symbol];
        if names.is_empty() {
            raw.fields.insert(t.name.clone(), t.clone());
            raw.bases.push(t);
        } else {
            raw.fields.extend(names.iter().map(|name| (name.text().to_owned(), t.clone())));
        }
    }
}

/// A method that an interface asks for.
fn define_bodiless(method: Node<'_>, interface: &str, place: &Place, facts: &mut Facts) {
    let Some(name) = method.field("name") else { return };
    let symbol = facts.define(place, SymbolKind::Function, name.text(), method.rows(), Some(interface));
    facts.symbols[symbol].returns = results(method.field("result"));
    facts.symbols[symbol].bodiless = true;
}

fn define_type(n: Node<'_>, name: &str, ty: Node<'_>, place: &Place, facts: &mut Facts) {
    let symbol = facts.define(place, SymbolKind::Type, name, n.rows(), None);
    match ty.kind() {
        "struct_type" => learn_fields(ty, symbol, facts),
        "interface_type" => {
            facts.symbols[symbol].structural = true;
            for member in ty.kids() {
                match member.kind() {
                    "method_elem" => define_bodiless(member, name, place, facts),
                    "type_elem" => facts.symbols[symbol].bases.extend(type_of(member.kid(0))),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    visit(ty, &place.within(symbol), facts);
}

fn visit_kids(n: Node<'_>, place: &Place, facts: &mut Facts) {
    for kid in n.kids() {
        visit(kid, place, facts);
    }
}

fn import(n: Node<'_>, facts: &mut Facts) {
    let Some(path) = n.field("path").map(|p| p.text().trim_matches(['"', '`'])) else { return };
    let last = path.split('/').rfind(|s| !regex!(r"^v\d+$").is_match(s)).unwrap_or(path);
    let alias = n.field("name").map_or_else(
        || regex!(r"^go-|\.v\d+$").replace_all(last, "").into_owned(),
        |name| name.text().to_owned(),
    );
    facts.import(&alias, path, None);
}

fn visit_function(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(name) = n.field("name") else { return visit_kids(n, place, facts) };
    let receiver = n.field("receiver").and_then(|r| type_of(r.kid(0)?.field("type")));
    define_function(n, name.text(), n, receiver.as_ref().map(|t| t.name.as_str()), place, facts);
}

fn visit_type_spec(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(ty) = n.field("type") else { return };
    match n.field("name") {
        Some(name) if !facts.in_function(place) => define_type(n, name.text(), ty, place, facts),
        _ => visit(ty, place, facts),
    }
}

/// `for key, value := range right`
fn bind_range(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let names: Vec<_> = n.field("left").into_iter().flat_map(Node::kids).collect();
    if let Some(key) = names.first().filter(|k| k.kind() == "identifier") {
        facts.bind(place, key.text(), Binding::default());
    }
    if let Some(value) = names.get(1).filter(|v| v.kind() == "identifier") {
        facts.bind(place, value.text(), Binding::value(expr(n.field("right"))));
    }
}

/// One line of `var` or `const`.
fn visit_var_spec(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let names = n.fields("name");
    let values: Vec<_> = n.field("value").into_iter().flat_map(Node::kids).collect();
    // `var run = func() {...}`, mostly so that tests can replace it.
    if let ([name], Some(function)) =
        (names.as_slice(), values.first().filter(|v| v.kind() == "func_literal"))
        && facts.at_top(place)
    {
        return define_function(n, name.text(), *function, None, place, facts);
    }
    bind_all(&names, &values, type_of(n.field("type")).as_ref(), place, facts);
    for part in [n.field("type"), n.field("value")].into_iter().flatten() {
        visit(part, place, facts);
    }
}

/// Whatever gives names to values: `:=`, `range`, `var` and `const`.
fn visit_binding(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.kind() {
        "short_var_declaration" => {
            let names: Vec<_> = n.field("left").into_iter().flat_map(Node::kids).collect();
            let values: Vec<_> = n.field("right").into_iter().flat_map(Node::kids).collect();
            bind_all(&names, &values, None, place, facts);
            visit_kids(n, place, facts);
        }
        "range_clause" => {
            bind_range(n, place, facts);
            visit_kids(n, place, facts);
        }
        _ => visit_var_spec(n, place, facts),
    }
}

fn visit_call(n: Node<'_>, place: &Place, facts: &mut Facts) {
    let Some(function) = n.field("function") else { return visit_kids(n, place, facts) };
    facts.call(place, function, expr(Some(function)));
    match function.kind() {
        "selector_expression" => visit_operand(function, place, facts),
        "identifier" => {}
        _ => visit(function, place, facts),
    }
    for part in [n.field("type_arguments"), n.field("arguments")].into_iter().flatten() {
        visit(part, place, facts);
    }
}

/// `key: value` in a literal.
fn visit_keyed_element(n: Node<'_>, place: &Place, facts: &mut Facts) {
    // A bare name as key is a field or a constant, never a function.
    let bare = n.kid(0).and_then(|key| key.kid(0)).is_some_and(|key| key.kind() == "identifier");
    for part in n.kids().skip(usize::from(bare)) {
        visit(part, place, facts);
    }
}

/// `x` or `x.y` outside of a call, which can hand a function over.
fn visit_value(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if n.kind() == "selector_expression" {
        facts.value(place, n, expr(Some(n)));
        visit_operand(n, place, facts);
    } else if matches!(
        n.above(),
        "argument_list" | "literal_element" | "expression_list" | "return_statement" | "var_spec"
    ) {
        facts.value(place, n, expr(Some(n)));
    }
}

pub(super) fn visit(n: Node<'_>, place: &Place, facts: &mut Facts) {
    match n.kind() {
        "import_spec" => import(n, facts),
        "function_declaration" | "method_declaration" => visit_function(n, place, facts),
        "func_literal" => {
            bind_parameters(n.field("parameters"), place, facts);
            visit_kids(n, place, facts);
        }
        "type_spec" | "type_alias" => visit_type_spec(n, place, facts),
        "type_identifier" | "qualified_type" => facts.ty(place, n, type_of(Some(n))),
        "short_var_declaration" | "range_clause" | "var_spec" | "const_spec" => {
            visit_binding(n, place, facts)
        }
        "call_expression" => visit_call(n, place, facts),
        "keyed_element" => visit_keyed_element(n, place, facts),
        "selector_expression" | "identifier" => visit_value(n, place, facts),
        _ => visit_kids(n, place, facts),
    }
}

fn visit_operand(n: Node<'_>, place: &Place, facts: &mut Facts) {
    if let Some(operand) = n.field("operand") {
        visit(operand, place, facts);
    }
}
