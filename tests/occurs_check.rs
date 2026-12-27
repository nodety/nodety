//! A type parameter must never be inferred to a type that reaches the parameter itself, also not through other
//! inferred parameters.
use crate::common::{graph, sig_u};
use nodety::{
    TypeExpr,
    demo_type::DemoType,
    inference::InferenceConfig,
    scope::{GlobalParameterId, LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    type_expr::ScopedTypeExpr,
    validation::ValidationErrorKind,
};
use petgraph::graph::NodeIndex;
use std::collections::HashSet;

mod common;

/// `T := Array<U>` would make `U := Array<T>` infinite.
#[test]
fn indirect_self_reference_is_not_inferred() {
    let engine =
        graph(vec![sig_u("<T>(T) -> (Array<T>)"), sig_u("<U>(U) -> (Array<U>)")], vec![(0, 1, 0, 0), (1, 0, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred = scopes.values().filter(|scope| scope.all_defined().any(|(id, _)| scope.is_inferred(&id))).count();
    assert!(inferred <= 1, "{scopes:?}");
    assert!(
        engine.validate(&scopes).iter().all(|error| error.kind == ValidationErrorKind::InsufficientlyInferredTypes)
    );
}

/// `P1 = {a: P0, b: P0}`, `P2 = {a: P1, b: P1}`, ... reach `P0` 2^n times, but are walked once each.
#[test]
fn nested_inferred_types_are_walked_once() {
    const DEPTH: u32 = 64;
    let mut scope = Scope::new_root();
    for i in 0..=DEPTH {
        scope.define(LocalParamID(i), TypeParameter::default());
    }
    let scope = ScopePointer::new(scope);
    for i in 1..=DEPTH {
        let previous = || ScopedTypeExpr::<DemoType>::param(LocalParamID(i - 1));
        let record = TypeExpr::Constructor {
            inner: DemoType::Record,
            parameters: [("a".into(), previous()), ("b".into(), previous())].into(),
        };
        scope.infer(&LocalParamID(i), record, ScopePointer::clone(&scope)).unwrap();
    }
    let deepest = ScopedTypeExpr::<DemoType>::param(LocalParamID(DEPTH));
    let root = GlobalParameterId { scope: ScopePointer::clone(&scope), local_id: LocalParamID(0) };

    assert!(deepest.references(&HashSet::from([root]), &scope));
    assert!(deepest.contains_uninferred(&scope));
    assert_eq!(deepest.referenced_params(&scope).len(), DEPTH as usize + 1);
}

/// Both parameters of the target take the uninferred type of the source. Inferring that type from `U` would make the
/// bound of `U` reference `U` itself: `U extends T`, `T = S`, `S = U`.
///  <S>           <T, U extends T>
///  |  S| ----- |T                |
///  |  S| ----- |U                |
#[test]
fn a_parameter_is_not_inferred_from_one_whose_bound_references_it() {
    let nodety =
        graph(vec![sig_u("<S>() -> (S)"), sig_u("<T, U extends T>(T, U) -> ()")], vec![(0, 1, 0, 0), (0, 1, 0, 1)]);
    let scopes = nodety.infer(&InferenceConfig::default());
    nodety.validate(&scopes);
    assert!(!scopes[&NodeIndex::new(0)].is_inferred(&"S".into()));
}

/// `X = {a: V, b: U}` doesn't contain itself, but evaluating the mapped type it comes from reads the whole of `T`, also the
/// field `a`, which holds `X`. That overflowed the stack.
#[test]
fn a_mapped_type_over_a_type_that_holds_its_result_is_not_inferred() {
    let engine = graph(
        vec![
            sig_u("<T extends {}, V>(T, V) -> ({[K in keyof T]: K extends 'a' ? V : (T[K])})"),
            sig_u("<X, U>(X, Array<U>) -> ({a: X, b: U})"),
            sig_u("<T>(T) -> (Array<T>)"),
        ],
        vec![(1, 0, 0, 0), (0, 1, 0, 0), (0, 2, 0, 0), (2, 1, 0, 1)],
    );
    let scopes = engine.infer(&InferenceConfig::default());
    assert!(!engine.validate(&scopes).is_empty());
}
