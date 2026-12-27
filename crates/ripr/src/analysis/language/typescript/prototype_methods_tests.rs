#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Prototype-assigned instance methods (#17565).

use super::owners::{extract_owners, phase_two_facts_from_program};
use super::*;

const NEGOTIATOR: &str = "'use strict'\nmodule.exports = Negotiator\n\nfunction Negotiator (list) {\n  if (!(this instanceof Negotiator)) {\n    return new Negotiator(list)\n  }\n  this.list = list\n}\n\nNegotiator.prototype.first = function first () {\n  var set = this.list\n  return set && set[0]\n}\n\nNegotiator.prototype.last = function () {\n  return this.list[this.list.length - 1]\n}\n\nNegotiator.prototype.preferredFirst = Negotiator.prototype.first\n";

fn method_names(source: &str) -> Vec<String> {
    extract_owners(Path::new("index.js"), source)
        .into_iter()
        .filter(|owner| owner.owner_kind == OwnerKind::Method)
        .map(|owner| owner.name)
        .collect()
}

fn member_function_gap_lines(source: &str) -> Vec<(usize, usize)> {
    let allocator = oxc_allocator::Allocator::default();
    let ret = Parser::new(&allocator, source, source_type_for(Path::new("index.js"))).parse();
    assert!(ret.errors.is_empty(), "fixture source must parse");
    phase_two_facts_from_program(&ret.program, source)
        .gap_shapes
        .iter()
        .filter(|shape| shape.shape == "member-assigned function")
        .map(|shape| shape.lines)
        .collect()
}

#[test]
fn prototype_method_is_an_instance_method_of_the_whole_export_constructor() -> Result<(), String> {
    let owners = extract_owners(Path::new("index.js"), NEGOTIATOR);
    let first = owners
        .iter()
        .find(|owner| owner.name == "first")
        .ok_or("prototype method `first` is owned")?;
    assert_eq!(first.owner_kind, OwnerKind::Method);
    assert_eq!(first.method_kind, TypeScriptMethodKind::Ordinary);
    assert_eq!(first.class_name.as_deref(), Some("Negotiator"));
    assert_eq!((first.start_line, first.end_line), (11, 14));
    assert!(first.class_default_export && first.commonjs_default_export);
    assert!(
        first
            .source_text
            .as_deref()
            .is_some_and(|text| text.starts_with("function first ()"))
    );
    // An anonymous function value is owned under its key; the alias
    // statement is a read, not a function value.
    assert_eq!(method_names(NEGOTIATOR), vec!["first", "last"]);
    assert!(member_function_gap_lines(NEGOTIATOR).is_empty());
    Ok(())
}

#[test]
fn named_commonjs_export_of_the_constructor_keeps_its_prototype_methods() {
    let source = NEGOTIATOR.replace(
        "module.exports = Negotiator\n",
        "module.exports = Negotiator\nmodule.exports.Negotiator = Negotiator\n",
    );
    assert_eq!(method_names(&source), vec!["first", "last"]);
}

#[test]
fn prototype_method_that_may_not_reach_the_instance_stays_a_disclosed_gap() {
    for (label, source) in [
        (
            "arrow value",
            NEGOTIATOR.replace(
                "Negotiator.prototype.first = function first () {",
                "Negotiator.prototype.first = () => {",
            ),
        ),
        (
            "instance write shadows the method",
            NEGOTIATOR.replace(
                "  this.list = list\n",
                "  this.list = list\n  this.first = null\n",
            ),
        ),
        (
            "second prototype write",
            format!(
                "{NEGOTIATOR}if (process.env.X) Negotiator.prototype.first = function () {{ return 1 }}\n"
            ),
        ),
        (
            "whole prototype replaced",
            format!("{NEGOTIATOR}Negotiator.prototype = {{}}\n"),
        ),
        (
            "prototype passed out",
            format!("{NEGOTIATOR}Object.assign(Negotiator.prototype, mixin)\n"),
        ),
        (
            "constructor passed to a helper",
            format!("{NEGOTIATOR}inherits(Negotiator, Base)\n"),
        ),
        (
            "computed prototype write",
            format!("{NEGOTIATOR}Negotiator.prototype['fir' + 'st'] = null\n"),
        ),
        (
            "constructor returns another object",
            NEGOTIATOR.replace(
                "  this.list = list\n",
                "  this.list = list\n  return { list: list }\n",
            ),
        ),
        (
            "property defined on the instance",
            NEGOTIATOR.replace(
                "  this.list = list\n",
                "  this.list = list\n  Object.defineProperty(this, 'first', { value: null })\n",
            ),
        ),
        (
            "computed write on the instance",
            NEGOTIATOR.replace(
                "  this.list = list\n",
                "  this.list = list\n  for (var key in opts) this[key] = opts[key]\n",
            ),
        ),
        (
            "options copied onto the instance",
            NEGOTIATOR.replace(
                "  this.list = list\n",
                "  this.list = list\n  Object.assign(this, opts)\n",
            ),
        ),
        (
            "constructor rebound",
            format!("{NEGOTIATOR}Negotiator = function Other () {{}}\n"),
        ),
        (
            "constructor is not a function declaration",
            NEGOTIATOR.replace(
                "function Negotiator (list) {",
                "var Negotiator = function (list) {",
            ),
        ),
    ] {
        assert!(
            !method_names(&source).contains(&"first".to_string()),
            "{label}: `first` must stay unowned"
        );
        assert!(
            !member_function_gap_lines(&source).is_empty(),
            "{label}: the unowned method must stay disclosed"
        );
    }
}

/// #18227: the file replaces the method through a prototype it does not
/// spell `Negotiator.prototype.KEY`, so the admitted function may never run.
#[test]
fn prototype_reached_indirectly_keeps_its_methods_a_disclosed_gap() {
    for (label, tail) in [
        (
            "computed key through the export object",
            "var k = 'first'; module.exports.prototype[k] = function () { return 'a' }\n",
        ),
        (
            "prototype replaced through its constructor property",
            "delete Negotiator.prototype.first; Negotiator.prototype.constructor.prototype = { first: function () { return 'a' } }\n",
        ),
        (
            "export object prototype passed out",
            "Object.assign(module.exports.prototype, { first: function () { return 'a' } })\n",
        ),
        (
            "named export prototype",
            "var k = 'first'; exports.Negotiator.prototype[k] = null\n",
        ),
        (
            "instance constructor",
            "Negotiator.prototype.patch = function () { var k = 'first'; this.constructor.prototype[k] = null }\n",
        ),
        (
            "getPrototypeOf",
            "var k = 'first'; Object.getPrototypeOf(new Negotiator([]))[k] = null\n",
        ),
        (
            "required self",
            "Object.assign(require('./index').prototype, { first: null })\n",
        ),
        (
            "computed key on any prototype",
            "var E = module.exports; var k = 'first'; E.prototype[k] = null\n",
        ),
        (
            "prototype member deleted",
            "delete Negotiator.prototype.first\n",
        ),
        (
            "destructured prototype",
            "var { prototype } = module.exports; Object.assign(prototype, { first: null })\n",
        ),
    ] {
        let source = format!("{NEGOTIATOR}{tail}");
        assert!(
            !method_names(&source).contains(&"first".to_string()),
            "{label}: `first` must stay unowned"
        );
        assert!(
            !member_function_gap_lines(&source).is_empty(),
            "{label}: the unowned method must stay disclosed"
        );
    }
}

/// #18227 controls: other prototypes named plainly leave the methods owned.
#[test]
fn plain_prototype_reads_of_other_objects_keep_the_methods_owned() {
    for (label, tail) in [
        (
            "intrinsic prototype read",
            "var slice = Array.prototype.slice\nvar has = Object.prototype.hasOwnProperty\n",
        ),
        (
            "second constructor in the file",
            "function Other () {}\nOther.prototype.go = function go () { return 2 }\n",
        ),
        (
            "namespaced prototype read",
            "var base = http.IncomingMessage.prototype.setTimeout\n",
        ),
        (
            "prototype word inside another identifier",
            "var prototypes = []; var constructorName = 'Negotiator'\n",
        ),
    ] {
        // The fixture ends on a `.first` read without a semicolon; close
        // that statement so the tail's `=` is not read as its assignment.
        let source = format!("{NEGOTIATOR};\n{tail}");
        let names = method_names(&source);
        assert!(
            names.starts_with(&["first".to_string(), "last".to_string()]),
            "{label}: methods stay owned, got {names:?}"
        );
    }
}
