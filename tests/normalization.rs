use crate::common::expr;
use nodety::{
    demo_type::DemoType,
    scope::{Scope, ScopePointer},
};
mod common;

#[test]
fn test_normalization_of_index_and_type_param() {
    let scope: Scope<DemoType> = "<T>".parse().unwrap();
    scope.infer(&"T".into(), expr("{a: Integer}"), ScopePointer::new_root()).unwrap();

    let normalized = expr("T['a']").normalize(&ScopePointer::new(scope));

    assert_eq!(normalized, expr("Integer"));
}

#[test]
fn test_normalize_conditional() {
    let scope: Scope<DemoType> = "<T>".parse().unwrap();
    scope.infer(&"T".into(), expr("Integer | Unit"), ScopePointer::new_root()).unwrap();

    let normalized = expr("T extends Unit ? Never : T").normalize(&ScopePointer::new(scope));

    assert_eq!(normalized, expr("Integer"));
}

/// The arms of a distributed test type can come from the scope a parameter was inferred in, the branches never do.
#[test]
fn test_distributed_conditional_reads_each_part_in_its_own_scope() {
    let inferred_scope: Scope<DemoType> = "<X>".parse().unwrap();
    inferred_scope.infer(&"X".into(), expr("Integer"), ScopePointer::new_root()).unwrap();
    let scope: Scope<DemoType> = "<T, U>".parse().unwrap();
    scope.infer(&"T".into(), expr("{a: X} | String"), ScopePointer::new(inferred_scope)).unwrap();
    scope.infer(&"U".into(), expr("Boolean"), ScopePointer::new_root()).unwrap();

    let normalized = expr("(T | Unit) extends {a: Integer} ? U : Never").normalize(&ScopePointer::new(scope));

    assert_eq!(normalized, expr("Boolean"));
}

#[test]
fn test_normalize_index_and_keyof_of_conditional() {
    let index = expr("(T extends Unit ? {a: Integer} : {b: String})['a']");
    let keyof = expr("keyof (T extends Unit ? {a: Integer} : {b: String})");

    let scope: Scope<DemoType> = "<T>".parse().unwrap();
    scope.infer(&"T".into(), expr("Unit"), ScopePointer::new_root()).unwrap();
    let scope = ScopePointer::new(scope);
    assert_eq!(index.normalize(&scope), expr("Integer"));
    assert_eq!(keyof.normalize(&scope), expr("'a'"));

    // Unknown as long as the branch is.
    let uninferred = ScopePointer::new("<T>".parse().unwrap());
    assert_eq!(index.normalize(&uninferred), index);
    assert_eq!(keyof.normalize(&uninferred), keyof);
}
