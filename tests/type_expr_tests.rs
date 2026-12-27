use crate::common::{expr, expr_u, sig};
use nodety::{
    NodeSignature, Type,
    demo_type::{DemoType, SIUnit},
    scope::{LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    type_expr::{
        NoRef, ParamRef, ScopedTypeExpr, ScopedTypeRef, TypeExpr, subtyping::SupertypeResult, traversal::Variance,
    },
};
use std::{str::FromStr, time::Instant};

mod common;

#[test]
pub fn test_never_of_signatures() {
    let never_of_signatures = sig("Any -> Never");
    assert!(sig("(Integer) -> (String)").supertype_of(never_of_signatures.clone()).is_supertype());

    assert!(sig("<T>(T, String) -> (Integer, T)").supertype_of(never_of_signatures.clone()).is_supertype());
    assert!(!never_of_signatures.clone().supertype_of(sig("<T>(T, String) -> (Integer, T)")).is_supertype());

    assert!(never_of_signatures.clone().supertype_of(never_of_signatures.clone()).is_supertype());
}

#[test]
pub fn test_mother_of_signatures() {
    let mother_of_signatures = sig("Never -> Any effects <Any>");

    let child = sig("<T>(T, String) -> (Integer, T) effects <Nondeterministic>");

    assert!(mother_of_signatures.clone().supertype_of(child).is_supertype());

    assert!(mother_of_signatures.clone().supertype_of(mother_of_signatures).is_supertype());
}

#[test]
pub fn test_conditional_type() {
    let non_unit = expr("(String | Unit) extends Unit ? Never : String");

    let scope = ScopePointer::<DemoType>::new(Scope::new_root());

    assert_eq!(expr("String"), non_unit.normalize(&scope));
}

#[test]
pub fn test_conditional_type_2() {
    let non_unit = expr("'abc' extends String ? Integer : Unit");
    assert_eq!(expr("Integer"), non_unit.normalize_naive());
}

#[test]
pub fn test_conditional_type_generic() {
    let non_unit = expr("#0 extends Unit ? Never : #0");

    let mut scope = Scope::new_root();

    scope.define(LocalParamID(0), TypeParameter::default());

    let scope = ScopePointer::new(scope);

    scope.infer(&LocalParamID(0), expr("String|Unit"), ScopePointer::new_root()).unwrap();

    assert_eq!(expr("String"), non_unit.normalize(&scope));

    assert!(non_unit.supertype_of(&expr("String"), &scope, &scope).is_supertype());
    assert!(expr("String").supertype_of(&non_unit, &scope, &scope).is_supertype());
}

#[test]
fn test_generic_index_supertype() {
    let index_expr = expr("#0[Integer]");
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    scope.infer(&LocalParamID(0), expr("Array<Integer>"), ScopePointer::new_root()).unwrap();
    let scope = ScopePointer::new(scope);

    assert_eq!(index_expr.supertype_of(&index_expr, &scope, &scope), SupertypeResult::Supertype);
}

#[test]
fn test_generic_keyof_supertype() {
    let keyof_expr = expr("keyof #0");
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    scope.infer(&LocalParamID(0), expr("{a: Integer, b: String}"), ScopePointer::new_root()).unwrap();
    let scope = ScopePointer::new(scope);

    let normalized = keyof_expr.normalize(&scope);

    // Order of a and b is not deterministic because of hashmap.
    assert!(expr("'a'|'b'") == normalized || expr("'b'|'a'") == normalized);
}

#[test]
fn test_keyof_any() {
    let scope = ScopePointer::new_root();
    // Used to fail
    assert!(expr("keyof Any").supertype_of(&expr("keyof Any"), &scope, &scope).is_supertype());
}

#[test]
fn test_never_intersection_supertype() {
    let scope = ScopePointer::new_root();
    // Used to fail
    assert!(expr("Integer & Sortable").supertype_of(&expr("Integer & Sortable"), &scope, &scope).is_supertype());
}

#[test]
fn test_keyof_never_intersection() {
    let scope = ScopePointer::new_root();
    // The intersection of a record with Never is Never, so keyof should be Never too
    let normalized = expr("keyof ({a: Integer} & Never)").normalize(&scope);
    assert_eq!(expr("Never"), normalized);
}

#[test]
fn test_keyof_any_intersection() {
    let scope = ScopePointer::new_root();
    // Any & T = T, so keyof(Any & {a: Integer}) = keyof({a: Integer}) = 'a'
    let normalized = expr("keyof (Any & {a: Integer})").normalize(&scope);
    assert_eq!(normalized, expr("'a'"));
}

#[test]
fn test_keyof_union_with_never() {
    let scope = ScopePointer::new_root();
    // Never | T = T, so keyof(Never | {a: Integer}) = keyof({a: Integer}) = 'a'
    let normalized = expr("keyof (Never | {a: Integer})").normalize(&scope);
    assert_eq!(normalized, expr("'a'"));

    // Same when Never is on the right: keyof({a: Integer} | Never) = 'a'
    let normalized = expr("keyof ({a: Integer} | Never)").normalize(&scope);
    assert_eq!(normalized, expr("'a'"));
}

#[test]
fn test_union_supertypes() {
    assert!(expr("keyof {time: Duration | Unit, DNS: Boolean, DNF: Boolean, DQT: Boolean, false-starts: Integer, DQS: Boolean}").supertype_of_naive(&expr("'false-starts' | 'DQT'")).is_supertype());
}

#[test]
fn test_something() {
    let mut scope = Scope::new_root();

    scope.define(LocalParamID(0), TypeParameter::default());
    scope.define(LocalParamID(1), TypeParameter::default());

    scope.infer(&LocalParamID(0), expr("{a: Integer}"), ScopePointer::new_root()).unwrap();
    scope.infer(&LocalParamID(1), expr("{b: Float}"), ScopePointer::new_root()).unwrap();

    let scope = ScopePointer::new(scope);

    assert!(expr("{a: Integer, b: Float}").supertype_of(&expr("#0 & #1"), &scope, &scope).is_supertype());
    assert!(!expr("{a: Integer, c: Float}").supertype_of(&expr("#0 & #1"), &scope, &scope).is_supertype());
}

#[test]
fn test_infer_from() {
    let scope = ScopePointer::new_root();

    let source = expr("<#0>(#0) -> (#0)");
    let target = expr("<#1>(#1) -> (#1)");

    let (_, inferred_scope) = target.build_inferred_child_scope(&source, &scope, &scope, Variance::Covariant);

    let (inferred, _inferred_scope) = inferred_scope.lookup_inferred(&LocalParamID(1)).unwrap();

    assert_eq!(TypeExpr::param_with_infer(LocalParamID(0), true), inferred);
}

#[test]
fn test_operation_supertypes() {
    assert!(expr("Any * Any").supertype_of_naive(&expr("Any * Any")).is_supertype());
}

#[test]
fn test_never_bounded_param_supertype_of_self() {
    let a = expr("<#0 extends Never>(#0) -> ()");
    assert!(a.supertype_of_naive(&a).is_supertype());
}

/// See tsReference.ts IntersectionOfUnions
#[test]
fn test_intersection_of_unions() {
    let a = expr("({ a: Integer } | { b: Integer }) & ({ c: String } | { d: Boolean })");
    let normalized = a.normalize_naive().try_into_unscoped().unwrap();
    let expected = expr_u(
        "({ a: Integer, c: String } | { a: Integer, d: Boolean }) | ({ b: Integer, c: String } | { b: Integer, d: Boolean })",
    );
    assert_eq!(expected, normalized);
}

// ── Intersection tests ──────────────────────────────────────────────────────

#[test]
fn test_intersection_same_type() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Integer"), &expr("Integer"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Integer"));
}

#[test]
fn test_intersection_different_types_is_never() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Integer"), &expr("String"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Never"));
}

#[test]
fn test_intersection_of_a_type_and_its_subtype_is_the_subtype() {
    let scope = ScopePointer::<DemoType>::new_root();
    for (a, b, expected) in
        [("Comparable", "Integer", "Integer"), ("Integer", "Comparable", "Integer"), ("String", "\"a\"", "\"a\"")]
    {
        let (result, _) = TypeExpr::intersection(&expr(a), &expr(b), &scope, &scope).unwrap();
        assert_eq!(result.normalize(&scope), expr(expected), "{a} & {b}");
    }
}

#[test]
fn test_intersection_parent_accepts_values_of_both_parts() {
    for (parent_str, child_str) in [("Comparable & Integer", "Integer"), ("String & \"a\"", "\"a\"")] {
        let parent = expr(parent_str);
        let child = expr(child_str);
        assert!(parent.supertype_of_naive(&child).is_supertype(), "{parent_str} doesn't take {child_str}");
        assert!(parent.normalize_naive().supertype_of_naive(&child).is_supertype());
    }
}

#[test]
fn test_intersection_of_unrelated_types_uses_common_subtype() {
    #[derive(Debug, Clone, PartialEq)]
    struct Range(i64, i64);

    impl Type for Range {
        type Operator = nodety::NoOperator;

        fn supertype_of(&self, child: &Self) -> bool {
            self.0 <= child.0 && child.1 <= self.1
        }

        fn common_subtype(&self, other: &Self) -> Option<Self> {
            let overlap = Range(self.0.max(other.0), self.1.min(other.1));
            (overlap.0 <= overlap.1).then_some(overlap)
        }
    }

    let scope = ScopePointer::<Range>::new_root();
    let intersect = |a: Range, b: Range| {
        let (result, _) =
            TypeExpr::<Range>::intersection(&TypeExpr::Type(a), &TypeExpr::<Range>::Type(b), &scope, &scope).unwrap();
        result.normalize(&scope)
    };
    assert_eq!(intersect(Range(0, 10), Range(5, 20)), TypeExpr::Type(Range(5, 10)));
    assert_eq!(intersect(Range(0, 10), Range(2, 3)), TypeExpr::Type(Range(2, 3)));
    assert_eq!(intersect(Range(0, 10), Range(11, 20)), TypeExpr::Never);

    let parent =
        TypeExpr::<Range>::Intersection(Box::new(TypeExpr::Type(Range(0, 10))), Box::new(TypeExpr::Type(Range(5, 20))));
    assert!(parent.supertype_of_naive(&TypeExpr::<Range>::Type(Range(7, 7))).is_supertype());
    assert!(!parent.supertype_of_naive(&TypeExpr::<Range>::Type(Range(3, 3))).is_supertype());
}

#[test]
fn test_intersection_any_left() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Any"), &expr("Integer"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Integer"));
}

#[test]
fn test_intersection_any_right() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Integer"), &expr("Any"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Integer"));
}

#[test]
fn test_intersection_never_left() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Never"), &expr("Integer"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Never"));
}

#[test]
fn test_intersection_never_right() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Integer"), &expr("Never"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Never"));
}

#[test]
fn test_intersection_constructor_and_type_same_inner() {
    let scope = ScopePointer::<DemoType>::new_root();
    let constructor = expr("{a: Integer}");
    let plain_type: TypeExpr<DemoType, ScopedTypeRef<DemoType>> = TypeExpr::Type(DemoType::Record);
    let (result, _) = TypeExpr::intersection(&constructor, &plain_type, &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("{a: Integer}"));
}

#[test]
fn test_intersection_type_and_constructor_same_inner() {
    let scope = ScopePointer::<DemoType>::new_root();
    let constructor = expr("{a: Integer}");
    let plain_type: TypeExpr<DemoType, ScopedTypeRef<DemoType>> = TypeExpr::Type(DemoType::Record);
    let (result, _) = TypeExpr::intersection(&plain_type, &constructor, &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("{a: Integer}"));
}

#[test]
fn test_intersection_two_constructors_disjoint_params() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("{a: Integer}"), &expr("{b: String}"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("{a: Integer, b: String}"));
}

#[test]
fn test_intersection_two_constructors_overlapping_params() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) =
        TypeExpr::intersection(&expr("{a: Integer, b: String}"), &expr("{a: Integer, c: Float}"), &scope, &scope)
            .unwrap();
    let normalized = result.normalize(&scope);
    assert!(normalized.supertype_of(&expr("{a: Integer, b: String, c: Float}"), &scope, &scope).is_supertype());
}

#[test]
fn test_intersection_constructors_different_inner_is_never() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Array<Integer>"), &expr("{a: String}"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Never"));
}

#[test]
fn test_intersection_union_distributes_left() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Integer | String"), &expr("Integer"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Integer"));
}

#[test]
fn test_intersection_union_distributes_right() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) = TypeExpr::intersection(&expr("Integer"), &expr("Integer | String"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("Integer"));
}

#[test]
fn test_intersection_node_signatures_is_never() {
    let scope = ScopePointer::<DemoType>::new_root();
    let (result, _) =
        TypeExpr::intersection(&expr("(Integer) -> (String)"), &expr("(String) -> (Integer)"), &scope, &scope).unwrap();
    assert_eq!(result, TypeExpr::Never);
}

#[test]
fn test_intersection_with_generic_params() {
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    scope.define(LocalParamID(1), TypeParameter::default());
    let scope = ScopePointer::new(scope);

    scope.infer(&LocalParamID(0), expr("{a: Integer}"), ScopePointer::new_root()).unwrap();
    scope.infer(&LocalParamID(1), expr("{b: String}"), ScopePointer::new_root()).unwrap();

    let (result, _) = TypeExpr::intersection(&expr("#0"), &expr("#1"), &scope, &scope).unwrap();
    assert_eq!(result.normalize(&scope), expr("{a: Integer, b: String}"));
}

// ── Normalization tests ─────────────────────────────────────────────────────

#[test]
fn test_normalize_union_with_any() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Integer | Any").normalize(&scope), TypeExpr::Any);
}

#[test]
fn test_normalize_union_with_never() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Integer | Never").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_union_both_never() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Never | Never").normalize(&scope), expr("Never"));
}

#[test]
fn test_normalize_union_equal_sides() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Integer | Integer").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_union_supertype_subsumes() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Comparable | Integer").normalize(&scope), expr("Comparable"));
}

#[test]
fn test_normalize_intersection_equal_sides() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Integer & Integer").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_intersection_with_any() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Integer & Any").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_intersection_with_never() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Integer & Never").normalize(&scope), expr("Never"));
}

#[test]
fn test_normalize_intersection_supertype_narrowing() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Comparable & Integer").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_constructor_empty_params_to_type() {
    let scope = ScopePointer::<DemoType>::new_root();
    let constructor: TypeExpr<DemoType, ScopedTypeRef<DemoType>> =
        TypeExpr::Constructor { inner: DemoType::Array, parameters: Default::default() };
    assert_eq!(constructor.normalize(&scope), TypeExpr::Type(DemoType::Array));
}

#[test]
fn test_normalize_type_parameter_uninferred_stays() {
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    let scope = ScopePointer::new(scope);
    assert_eq!(expr("#0").normalize(&scope), expr("#0"));
}

#[test]
fn test_normalize_type_parameter_inferred_resolves() {
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    scope.infer(&LocalParamID(0), expr("Integer"), ScopePointer::new_root()).unwrap();
    let scope = ScopePointer::new(scope);
    assert_eq!(expr("#0").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_operation() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("SI(1,0,1) / SI(1,1)").normalize(&scope), expr("SI(1,-1,1)"));
}

#[test]
fn test_normalize_index() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("{a: Integer}['a']").normalize(&scope), expr("Integer"));
}

#[test]
fn test_normalize_nested_index() {
    let scope = ScopePointer::<DemoType>::new_root();
    let inner = expr("{a: {b: Integer}}['a']");

    // Sanity: one level of indexing resolves, and `keyof` over that same expression resolves too.
    assert_eq!(inner.normalize(&scope), expr("{b: Integer}"));
    assert_eq!(TypeExpr::KeyOf(Box::new(inner.clone())).normalize(&scope), expr("'b'"));

    // And indexing into it resolves too.
    let nested = TypeExpr::Index { expr: Box::new(inner), index: Box::new(expr("'b'")) };
    assert_eq!(nested.normalize(&scope), expr("Integer"));

    // Three levels deep, to pin that the inner access is resolved recursively rather than unwrapped once.
    let deep = TypeExpr::Index {
        expr: Box::new(TypeExpr::Index {
            expr: Box::new(expr("{a: {b: {c: String}}}['a']")),
            index: Box::new(expr("'b'")),
        }),
        index: Box::new(expr("'c'")),
    };
    assert_eq!(deep.normalize(&scope), expr("String"));
}

/// An intersection is indexed as the intersected type, not per side: a side without the key mustn't contribute its
/// missing-key type (with `Unit` as missing-key type, `({a: Integer} & {b: String})['b']` would become `Never`).
#[test]
fn test_normalize_index_of_intersection() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("({a: Integer} & {b: String})['b']").normalize(&scope), expr("String"));
    assert_eq!(expr("({a: Integer} & {b: String})['a']").normalize(&scope), expr("Integer"));
    assert_eq!(expr("({a: Integer | String} & {a: Integer})['a']").normalize(&scope), expr("Integer"));
}

/// A chained index whose inner access can not be resolved yet is left unevaluated, the same way a
/// single `T['a']` on an uninferred `T` already was. It used to collapse to `Any` unconditionally.
#[test]
fn test_normalize_nested_index_uninferred() {
    let scope = ScopePointer::new("<T>".parse::<Scope<DemoType>>().unwrap());

    let single = expr("T['a']");
    assert_eq!(single.normalize(&scope), single);

    let nested = TypeExpr::Index { expr: Box::new(single.clone()), index: Box::new(expr("'b'")) };
    assert_eq!(nested.normalize(&scope), nested);
}

#[test]
fn test_normalize_keyof() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("keyof {a: Integer}").normalize(&scope), expr("'a'"));
}

// ── Subtyping edge case tests ───────────────────────────────────────────────

#[test]
fn test_supertype_any_is_supertype_of_everything() {
    assert!(expr("Any").supertype_of_naive(&expr("Integer")).is_supertype());
    assert!(expr("Any").supertype_of_naive(&expr("String")).is_supertype());
    assert!(expr("Any").supertype_of_naive(&expr("Never")).is_supertype());
    assert!(expr("Any").supertype_of_naive(&expr("{a: Integer}")).is_supertype());
}

#[test]
fn test_supertype_never_is_subtype_of_everything() {
    assert!(expr("Integer").supertype_of_naive(&expr("Never")).is_supertype());
    assert!(expr("String").supertype_of_naive(&expr("Never")).is_supertype());
    assert!(expr("Any").supertype_of_naive(&expr("Never")).is_supertype());
}

#[test]
fn test_supertype_nothing_is_supertype_of_any() {
    assert!(!expr("Integer").supertype_of_naive(&expr("Any")).is_supertype());
    assert!(!expr("String").supertype_of_naive(&expr("Any")).is_supertype());
}

#[test]
fn test_supertype_constructor_with_params() {
    assert!(expr("Array<Integer>").supertype_of_naive(&expr("Array<Integer>")).is_supertype());
    assert!(!expr("Array<Integer>").supertype_of_naive(&expr("Array<String>")).is_supertype());
}

#[test]
fn test_supertype_record_subtyping() {
    assert!(expr("{a: Integer}").supertype_of_naive(&expr("{a: Integer, b: String}")).is_supertype());
    assert!(!expr("{a: Integer, b: String}").supertype_of_naive(&expr("{a: Integer}")).is_supertype());
}

#[test]
fn test_supertype_union_both_sides() {
    assert!(expr("Integer | String").supertype_of_naive(&expr("Integer")).is_supertype());
    assert!(expr("Integer | String").supertype_of_naive(&expr("String")).is_supertype());
    assert!(!expr("Integer | String").supertype_of_naive(&expr("Float")).is_supertype());
}

#[test]
fn test_supertype_child_union() {
    assert!(expr("Comparable").supertype_of_naive(&expr("Integer | Float")).is_supertype());
    assert!(!expr("Integer").supertype_of_naive(&expr("Integer | String")).is_supertype());
}

#[test]
fn test_supertype_constructor_vs_plain_type() {
    assert!(expr("Array").supertype_of_naive(&expr("Array<Integer>")).is_supertype());
    assert!(!expr("Array<Integer>").supertype_of_naive(&expr("Array")).is_supertype());
}

#[test]
fn test_supertype_detailed_diagnostics() {
    let scope = ScopePointer::<DemoType>::new_root();
    let result = expr("Integer").supertype_of_detailed(&expr("String"), &scope, &scope);
    assert!(!result.is_supertype());
}

#[test]
fn test_supertype_node_signature_vs_non_signature() {
    assert!(!expr("(Integer) -> (String)").supertype_of_naive(&expr("Integer")).is_supertype());
    assert!(!expr("Integer").supertype_of_naive(&expr("(Integer) -> (String)")).is_supertype());
}

#[test]
fn test_supertype_unscoped_vs_unscoped() {
    assert!(expr_u("Integer | String").supertype_of_naive(&expr_u("Integer")).is_supertype());
    assert!(!expr_u("Integer").supertype_of_naive(&expr_u("String")).is_supertype());
}

#[test]
fn test_supertype_scoped_vs_unscoped() {
    assert!(expr("Integer | String").supertype_of_naive(&expr_u("Integer")).is_supertype());
    assert!(!expr("Integer").supertype_of_naive(&expr_u("String")).is_supertype());
}

#[test]
fn test_supertype_unscoped_vs_scoped() {
    assert!(expr_u("Integer | String").supertype_of_naive(&expr("Integer")).is_supertype());
    assert!(!expr_u("Integer").supertype_of_naive(&expr("String")).is_supertype());
}

// ── Conversion tests ────────────────────────────────────────────────────────

#[test]
fn test_try_into_unscoped_success() {
    let scoped = expr("Integer");
    assert_eq!(scoped.try_into_unscoped().unwrap(), expr_u("Integer"));
}

#[test]
fn test_try_into_unscoped_complex() {
    assert!(expr("Integer | String").try_into_unscoped().is_ok());
}

#[test]
fn test_conversion_unscoped_to_scoped() {
    let unscoped = expr_u("Integer");
    let scoped: ScopedTypeExpr<DemoType> = unscoped.into();
    assert_eq!(scoped, expr("Integer"));
}

#[test]
fn test_conversion_scoped_to_unscoped() {
    let scoped = expr("Array<Integer>");
    let unscoped: TypeExpr<DemoType, ParamRef> = scoped.try_into_unscoped().unwrap();
    assert!(matches!(unscoped, TypeExpr::Constructor { .. }));
}

#[test]
fn test_conversion_unscoped_to_concrete() {
    let unscoped = expr_u("Integer | String");
    let concrete: TypeExpr<DemoType, NoRef> = unscoped.try_into_concrete().unwrap();
    assert!(matches!(concrete, TypeExpr::Union(..)));
}

/// An expression that references a type parameter can not be represented without references.
#[test]
fn test_conversion_to_concrete_fails_with_type_param() {
    let unscoped = expr_u("T | String");
    assert!(unscoped.try_into_concrete().is_err());
}

#[test]
fn test_node_signature_conversion_unscoped_to_scoped() {
    let sig_u: NodeSignature<DemoType, ParamRef> = NodeSignature::from_str("<T>(T) -> (T)").unwrap();
    let sig_scoped: NodeSignature<DemoType, ScopedTypeRef<DemoType>> = sig_u.into();
    assert!(!sig_scoped.parameters.is_empty());
}

#[test]
fn test_node_signature_conversion_unscoped_to_concrete() {
    let sig_u: NodeSignature<DemoType, ParamRef> = NodeSignature::from_str("(Integer) -> (String)").unwrap();
    let sig_concrete = sig_u.try_into_concrete().unwrap();
    assert!(matches!(sig_concrete.inputs, TypeExpr::PortTypes(..)));
}

// ── TypeExpr utility method tests ───────────────────────────────────────────

#[test]
fn test_union_with() {
    assert!(matches!(expr("Integer").union_with(expr("String")), TypeExpr::Union(..)));
}

#[test]
fn test_intersection_with() {
    assert!(matches!(expr("{a: Integer}").intersection_with(expr("{b: String}")), TypeExpr::Intersection(..)));
}

#[test]
fn test_from_unions() {
    let union = TypeExpr::from_unions([expr("Integer"), expr("String"), expr("Float")]);
    let scope = ScopePointer::new_root();
    assert!(union.supertype_of(&expr("Integer"), &scope, &scope).is_supertype());
    assert!(union.supertype_of(&expr("String"), &scope, &scope).is_supertype());
    assert!(union.supertype_of(&expr("Float"), &scope, &scope).is_supertype());
}

#[test]
fn test_contains_type_param() {
    assert!(expr("#0").contains_type_param());
    assert!(expr("Array<#0>").contains_type_param());
    assert!(!expr("Integer").contains_type_param());
    assert!(!expr("Array<Integer>").contains_type_param());
}

#[test]
fn test_references_external_type_param() {
    assert!(expr("#0").references_external_type_param());
    assert!(!expr("Integer").references_external_type_param());
    assert!(!expr("<#0>(#0) -> (#0)").references_external_type_param());
}

#[test]
fn test_contains_specific_type_param() {
    assert!(expr("#0").contains_specific_type_param(&LocalParamID(0)));
    assert!(!expr("#0").contains_specific_type_param(&LocalParamID(1)));
    assert!(expr("#0 | #1").contains_specific_type_param(&LocalParamID(1)));
}

#[test]
fn test_collect_references_type_params() {
    let refs = expr("#0 | #1").collect_references_type_params();
    assert!(refs.contains(&LocalParamID(0)));
    assert!(refs.contains(&LocalParamID(1)));
    assert!(!refs.contains(&LocalParamID(2)));
}

// ── DemoType-specific tests ─────────────────────────────────────────────────

#[test]
fn test_demo_type_supertype_relations() {
    assert!(DemoType::Comparable.supertype_of(&DemoType::Integer));
    assert!(DemoType::Comparable.supertype_of(&DemoType::Float));
    assert!(!DemoType::Comparable.supertype_of(&DemoType::String(None)));
    assert!(DemoType::Countable.supertype_of(&DemoType::Array));
    assert!(DemoType::Countable.supertype_of(&DemoType::Record));
    assert!(!DemoType::Countable.supertype_of(&DemoType::Integer));
    assert!(DemoType::String(None).supertype_of(&DemoType::String(Some("hello".into()))));
    assert!(!DemoType::String(Some("a".into())).supertype_of(&DemoType::String(Some("b".into()))));
}

#[test]
fn test_demo_type_key_type_record() {
    let scope = ScopePointer::<DemoType>::new_root();
    let result = expr("keyof {a: Integer, b: String}").normalize(&scope);
    assert!(result == expr("'a' | 'b'") || result == expr("'b' | 'a'"));
}

#[test]
fn test_demo_type_key_type_array() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("keyof Array<String>").normalize(&scope), expr("Integer"));
}

#[test]
fn test_demo_type_key_type_empty_record() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("keyof {}").normalize(&scope), expr("Never"));
}

#[test]
fn test_demo_type_index_record() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("{a: Integer, b: String}['a']").normalize(&scope), expr("Integer"));
}

#[test]
fn test_demo_type_index_array() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("Array<String>[Integer]").normalize(&scope), expr("String"));
}

#[test]
fn test_demo_type_si_multiplication() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("SI(1,1) * SI(1,0,1)").normalize(&scope), expr("SI(1,1,1)"));
}

#[test]
fn test_demo_type_si_division() {
    let scope = ScopePointer::<DemoType>::new_root();
    assert_eq!(expr("SI(1,0,1) / SI(1,1)").normalize(&scope), expr("SI(1,-1,1)"));
}

#[test]
fn test_demo_type_si_supertype() {
    let si_a = DemoType::SI(SIUnit { s: 1, m: 0, kg: 0, a: 0, k: 0, mol: 0, cd: 0 }, 1.0);
    let si_b = DemoType::SI(SIUnit { s: 1, m: 0, kg: 0, a: 0, k: 0, mol: 0, cd: 0 }, 1.0);
    let si_c = DemoType::SI(SIUnit { s: 2, m: 0, kg: 0, a: 0, k: 0, mol: 0, cd: 0 }, 1.0);
    assert!(si_a.supertype_of(&si_b));
    assert!(!si_a.supertype_of(&si_c));
    assert!(DemoType::AnySI.supertype_of(&si_a));
    assert!(DemoType::AnySI.supertype_of(&DemoType::AnySI));
    assert!(!si_a.supertype_of(&DemoType::AnySI));
}

#[test]
fn test_optional_record_fields() {
    assert!(expr("{a: Integer | Unit}").supertype_of_naive(&expr("{}")).is_supertype());
    assert!(expr("{a: Unit}").supertype_of_naive(&expr("{}")).is_supertype());
    assert!(!expr("{a: Integer}").supertype_of_naive(&expr("{a: Unit}")).is_supertype());
}

#[test]
fn keyof_accepts_keys_guaranteed_by_generic_bound() {
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter { bound: Some(expr("{time: Integer}")), ..Default::default() });
    let scope = ScopePointer::new(scope);
    assert!(expr("keyof #0").supertype_of(&expr("'time'"), &scope, &scope).is_supertype());
}

#[test]
fn keyof_bound_is_not_the_complete_set_of_keys() {
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter { bound: Some(expr("{time: Integer}")), ..Default::default() });
    let scope = ScopePointer::new(scope);
    let keys = expr("keyof #0");
    assert_eq!(keys.supertype_of(&expr("'extra'"), &scope, &scope), SupertypeResult::Unknown);
    assert_eq!(expr("'time'").supertype_of(&keys, &scope, &scope), SupertypeResult::Unknown);
    assert_eq!(keys.normalize(&scope), keys);
    assert!(expr("#0").keyof(&scope).is_none());
}

#[test]
fn keyof_bound_follows_inferred_aliases_in_their_defining_scope() {
    let mut outer = Scope::new_root();
    outer.define(LocalParamID(0), TypeParameter { bound: Some(expr("{time: Integer}")), ..Default::default() });
    let outer = ScopePointer::new(outer);
    let mut inner = Scope::new_child(&outer);
    inner.define(LocalParamID(0), TypeParameter::default());
    inner.infer(&LocalParamID(0), expr("#0"), outer).unwrap();
    let inner = ScopePointer::new(inner);
    assert!(expr("keyof #0").supertype_of(&expr("'time'"), &inner, &inner).is_supertype());
}

#[test]
fn keyof_uses_exact_keys_once_parameter_is_inferred() {
    let mut scope = Scope::new_root();
    scope.define(LocalParamID(0), TypeParameter { bound: Some(expr("{time: Integer}")), ..Default::default() });
    scope.infer(&LocalParamID(0), expr("{time: Integer, extra: String}"), ScopePointer::new_root()).unwrap();
    let scope = ScopePointer::new(scope);
    let keys = expr("keyof #0");
    assert!(keys.supertype_of(&expr("'extra'"), &scope, &scope).is_supertype());
    assert!(matches!(keys.supertype_of(&expr("'missing'"), &scope, &scope), SupertypeResult::Unrelated(_)));
}

/// The parameters of a generic child are inferred from the parent it flows into, also where the child's inputs are
/// wider than the parent's.
#[test]
fn a_generic_closure_with_a_wider_input_is_a_subtype() {
    let parent = expr("({index: 1, row: Array<{time: Integer | Unit}>}) -> (Integer)");
    let child = expr("<C extends {time: Comparable | Unit}>({index: Integer, row: Array<C>}) -> (Integer)");
    let scope = ScopePointer::new_root();
    assert!(parent.supertype_of(&child, &scope, &scope).is_supertype());
}

/// Intersections and mapped types put their fields behind scope portals, and a field can be computed.
#[test]
fn test_computed_optional_record_fields() {
    let computed_parents = [
        "{a: Integer | Unit} & {b: Integer}",
        "{[K in keyof {a: Integer, b: Integer}]: K extends 'a' ? (Integer | Unit) : Integer}",
        "{a: {x: Integer | Unit}['x'], b: Integer}",
    ];
    for parent in computed_parents {
        let parent = expr(parent);
        assert_eq!(parent.supertype_of_naive(&expr("{b: 1}")), SupertypeResult::Supertype, "{parent:?}");
        assert!(!parent.supertype_of_naive(&expr("{a: 1}")).is_supertype(), "{parent:?}");
    }
}

#[test]
fn test_optional_arm_next_to_any_and_an_uninferred_parameter() {
    let parent = expr("{a: Any | Unit}");
    assert_eq!(parent.supertype_of_naive(&expr("{}")), SupertypeResult::Supertype);

    let field_scope = ScopePointer::new("<T>".parse().unwrap());
    let field = TypeExpr::scope_portal(expr("T | Unit"), field_scope);
    let parent = TypeExpr::Constructor { inner: DemoType::Record, parameters: [("a".into(), field)].into() };
    assert_eq!(parent.supertype_of_naive(&expr("{}")), SupertypeResult::Supertype);
}

/// The source of the mapped type can't be evaluated without knowing `T`.
#[test]
fn test_parameters_in_the_source_of_a_mapped_type_are_found() {
    let mapped = expr("{[K in keyof (T extends Unit ? {a: Unit} : {b: Unit})]: K}");
    assert!(mapped.contains_type_param());
    assert!(mapped.references_external_type_param());
    assert!(mapped.contains_specific_type_param(&"T".into()));
    assert!(!mapped.contains_specific_type_param(&"K".into()));
    assert_eq!(mapped.collect_references_type_params(), ["T".into()].into());

    assert!(!expr("{[K in keyof {a: Unit}]: K}").contains_type_param());
    assert!(!expr("<T>(T) -> ({[K in keyof T]: T})").references_external_type_param());
}

/// An intersection accepts what both of its sides accept, also where only one side is a constructor, where a side is a
/// union of signatures and where both sides have the same signature.
#[test]
fn test_intersection_of_related_types_is_the_narrower_one() {
    let cases = [
        ("{a: Integer} & Countable", "{a: 1}"),
        ("Countable & {a: Integer}", "{a: 1}"),
        ("{x: Countable} & {x: {a: Integer}, y: Unit}", "{x: {a: 1}, y: Unit}"),
        ("{f: (Integer) -> ()} & {f: (Integer) -> (), b: Integer}", "{f: (Integer) -> (), b: 1}"),
        ("{f: (1) -> ()} & {f: (Integer) -> (), b: Integer}", "{f: (Integer) -> (), b: 1}"),
        ("(((Integer) -> ()) | String) & (((Integer) -> ()) | Unit)", "(Integer) -> ()"),
    ];
    for (parent, child) in cases {
        let (parent, child) = (expr(parent), expr(child));
        assert_eq!(parent.supertype_of_naive(&child), SupertypeResult::Supertype, "{parent:?}");
    }

    assert_eq!(expr("{f: (1) -> ()} & {f: (Integer) -> ()}").normalize_naive(), expr("{f: (Integer) -> ()}"));
    let unrelated = expr("{f: () -> (Integer)} & {f: () -> (String), b: Unit}").normalize_naive();
    assert_eq!(unrelated, expr("{f: Never, b: Unit}"));
}

/// `P` is no parameter to infer, but isn't known either: the conditional may still take the branch with `T`.
#[test]
fn test_contains_uninferred_next_to_the_parameters_of_a_signature() {
    let scope = ScopePointer::new("<T>".parse().unwrap());
    for (signature, contains_uninferred) in [
        ("<P>(P) -> ({[K in keyof {a: Unit}]: P extends 'a' ? T : Unit})", true),
        ("<P extends T>(P) -> ()", true),
        ("<P>(P) -> ({[K in keyof {a: Unit}]: P})", false),
        ("<P>(P) -> ({[K in keyof P]: K})", false),
        ("<P, Q extends P>(P) -> (<P>(P) -> (Q))", false),
    ] {
        assert_eq!(expr(signature).contains_uninferred(&scope), contains_uninferred, "{signature}");
    }
}

/// The types in supertype diagnostics have erased references. A parameter in them is still one.
#[test]
fn test_parameter_with_erased_scope_is_a_parameter() {
    let erased = expr("Array<T>").into_erased_scope_refs();
    assert_eq!(erased.try_into_unscoped(), Ok(expr_u("Array<T>")));
    assert_eq!(expr("T").into_erased_scope_refs().as_param(), Some(&ParamRef::inferring("T")));
}

/// One level per arm overflowed the stack.
#[test]
fn test_a_union_of_many_arms_is_shallow() {
    fn depth(expr: &ScopedTypeExpr<DemoType>) -> usize {
        match expr {
            TypeExpr::Union(a, b) => 1 + depth(a).max(depth(b)),
            _ => 0,
        }
    }

    let arms = || (0..1000).map(|i| ScopedTypeExpr::Type(DemoType::IntegerLiteral(i)));
    let union = TypeExpr::from_unions(arms());
    assert_eq!(depth(&union), 10);
    let mut in_order = Vec::new();
    union.traverse_union_non_context_sensitive(&mut |arm| in_order.push(arm.clone()));
    assert_eq!(in_order, arms().collect::<Vec<_>>());

    let notation = (0..1000).map(|i| i.to_string()).collect::<Vec<_>>().join(" | ");
    assert_eq!(expr(&notation), union);
    assert!(expr("Integer").supertype_of_naive(&union).is_supertype());
    assert!(!expr("String").supertype_of_naive(&union).is_supertype());

    let fields = (0..1000).map(|i| (format!("f{i}"), ScopedTypeExpr::Any)).collect();
    let record = TypeExpr::Constructor { inner: DemoType::Record, parameters: fields };
    assert!(depth(&TypeExpr::KeyOf(Box::new(record)).normalize_naive()) <= 10);
}

/// The outputs can't be evaluated, because the parameters of a signature are never inferred.
#[test]
fn test_generic_signatures_are_supertypes_of_themselves() {
    for signature in [
        "<P extends {a: Any}>(P) -> (P['a'])",
        "<P extends {}, Q extends keyof P>(P, Q) -> (P[Q])",
        "<P>(P) -> (P | Unit)",
        "<P>(P) -> (P extends Unit ? Integer : P)",
        "<P extends {}>(P) -> (P & {a: Integer})",
        "<P extends {}>(P) -> ({[K in keyof P]: Array<K>})",
        "<P>(P) -> (P + 1)",
    ] {
        let parent = expr(&format!("{{f: {signature}}}"));
        let child = expr(&format!("{{f: {signature}, g: Integer}}"));
        assert_eq!(parent.supertype_of_naive(&child), SupertypeResult::Supertype, "{signature}");
    }

    // Behind an inferred parameter and a scope portal.
    let signature = expr("<P extends {a: Any}>(P) -> (P['a'])");
    let scope: Scope<DemoType> = "<T>".parse().unwrap();
    scope.infer(&"T".into(), signature.clone(), ScopePointer::new_root()).unwrap();
    let scope = ScopePointer::new(scope);
    assert_eq!(signature.supertype_of(&expr("T"), &scope, &scope), SupertypeResult::Supertype);
    let portal = TypeExpr::scope_portal(signature.clone(), ScopePointer::new_root());
    assert_eq!(signature.supertype_of(&portal, &scope, &scope), SupertypeResult::Supertype);

    // `T` can be another parameter in another scope.
    let signature = expr("<P>(P) -> (P | T)");
    let scope = || ScopePointer::new("<T>".parse().unwrap());
    let one_scope = scope();
    assert_eq!(signature.supertype_of(&signature, &one_scope, &one_scope), SupertypeResult::Supertype);
    assert_eq!(signature.supertype_of(&signature, &one_scope, &scope()), SupertypeResult::Unknown);
}

/// A field is only missing from the child if nothing in it matters: looking into it on every level doubled the time.
#[test]
fn test_missing_field_with_a_deeply_nested_type() {
    let record = |field: &str, t: &ScopedTypeExpr<DemoType>| TypeExpr::Constructor {
        inner: DemoType::Record,
        parameters: [(field.to_string(), t.clone())].into(),
    };
    let nested = (0..34).fold(expr("Integer"), |t, _| record("k", &t).union_with(record("l", &expr("Integer"))));
    let start = Instant::now();
    assert!(nested.supertype_of_naive(&nested).is_supertype());
    // Less than a ms in debug, over a minute when every record was normalized.
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn test_bounded_arm_of_an_optional_field() {
    let is_optional = |field: &str| expr(field).is_optional_in_constructor(&ScopePointer::new_root());
    assert!(is_optional("(=Unit) | Integer"));
    assert!(!is_optional("(Integer..Any) | Integer"));
}
