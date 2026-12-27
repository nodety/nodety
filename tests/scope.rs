use crate::common::{expr, expr_u};
use nodety::{
    demo_type::DemoType,
    scope::{LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    type_expr::{ScopedTypeExpr, TypeExpr},
};

mod common;

#[test]
fn test_scope_count_defined_nested() {
    let mut root = Scope::<DemoType>::new_root();
    root.define(LocalParamID(0), TypeParameter::default());
    let root_ptr = ScopePointer::new(root);

    let mut child = Scope::new_child(&root_ptr);
    child.define(LocalParamID(1), TypeParameter::default());
    let child_ptr = ScopePointer::new(child);

    assert_eq!(child_ptr.count_defined(), 2);
    assert_eq!(root_ptr.count_defined(), 1);
}

#[test]
fn test_scope_is_empty() {
    let root = Scope::<DemoType>::new_root();
    assert!(root.is_empty());

    let ptr = ScopePointer::new(root);
    let child = Scope::new_child(&ptr);
    assert!(child.is_empty());

    let mut non_empty = Scope::<DemoType>::new_root();
    non_empty.define(LocalParamID(0), TypeParameter::default());
    assert!(!non_empty.is_empty());
}

#[test]
fn test_scope_is_empty_nested_non_empty_parent() {
    let mut root = Scope::<DemoType>::new_root();
    root.define(LocalParamID(0), TypeParameter::default());
    let root_ptr = ScopePointer::new(root);

    let empty_child = Scope::new_child(&root_ptr);
    assert!(!empty_child.is_empty());
}

#[test]
fn test_scope_all_defined() {
    let mut root = Scope::<DemoType>::new_root();
    root.define(LocalParamID(0), TypeParameter::default());
    let root_ptr = ScopePointer::new(root);

    let mut child = Scope::new_child(&root_ptr);
    child.define(LocalParamID(1), TypeParameter::default());

    let all: Vec<_> = child.all_defined().collect();
    assert_eq!(all.len(), 2);
}

#[test]
fn test_scope_infer_already_inferred_error() {
    let mut scope = Scope::<DemoType>::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());

    scope.infer(&LocalParamID(0), expr("Integer"), ScopePointer::new_root()).unwrap();
    let result = scope.infer(&LocalParamID(0), expr("String"), ScopePointer::new_root());
    assert!(result.is_err());
}

#[test]
fn test_scope_infer_parameter_not_found_error() {
    let scope = Scope::<DemoType>::new_root();
    let result = scope.infer(&LocalParamID(99), expr("Integer"), ScopePointer::new_root());
    assert!(result.is_err());
}

#[test]
fn test_scope_infer_defaults_with_default() {
    let mut scope = Scope::<DemoType>::new_root();
    scope.define(LocalParamID(0), TypeParameter { bound: None, default: Some(expr("Integer")), rigid: false });
    let scope_ptr = ScopePointer::new(scope);
    scope_ptr.infer_bounds();

    let (inferred, _) = scope_ptr.lookup_inferred(&LocalParamID(0)).unwrap();
    assert_eq!(inferred, expr("Integer"));
}

#[test]
fn test_scope_infer_defaults_with_bound_no_default() {
    let mut scope = Scope::<DemoType>::new_root();
    scope.define(LocalParamID(0), TypeParameter { bound: Some(expr("Comparable")), default: None, rigid: false });
    let scope_ptr = ScopePointer::new(scope);
    scope_ptr.infer_bounds();

    let (inferred, _) = scope_ptr.lookup_inferred(&LocalParamID(0)).unwrap();
    assert_eq!(inferred, expr("Comparable"));
}

#[test]
fn test_scope_infer_defaults_no_bound_no_default() {
    let mut scope = Scope::<DemoType>::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    let scope_ptr = ScopePointer::new(scope);
    scope_ptr.infer_bounds();

    let (inferred, _) = scope_ptr.lookup_inferred(&LocalParamID(0)).unwrap();
    assert_eq!(inferred, TypeExpr::Any);
}

#[test]
fn test_scope_lookup_child_sees_parent() {
    let mut root = Scope::<DemoType>::new_root();
    root.define(LocalParamID(0), TypeParameter::default());
    let root_ptr = ScopePointer::new(root);

    let child = Scope::new_child(&root_ptr);
    let child_ptr = ScopePointer::new(child);

    assert!(child_ptr.lookup(&LocalParamID(0)).is_some());
    assert!(child_ptr.lookup(&LocalParamID(99)).is_none());
}

#[test]
fn test_scope_is_inferred() {
    let mut scope = Scope::<DemoType>::new_root();
    scope.define(LocalParamID(0), TypeParameter::default());
    assert!(!scope.is_inferred(&LocalParamID(0)));
    assert!(!scope.is_inferred(&LocalParamID(99)));

    scope.infer(&LocalParamID(0), expr("Integer"), ScopePointer::new_root()).unwrap();
    assert!(scope.is_inferred(&LocalParamID(0)));
}

#[test]
fn test_scope_lookup_scope() {
    let mut root = Scope::<DemoType>::new_root();
    root.define(LocalParamID(0), TypeParameter::default());
    let root_ptr = ScopePointer::new(root);

    assert!(root_ptr.lookup_scope(&LocalParamID(0)).is_some());
    assert!(root_ptr.lookup_scope(&LocalParamID(99)).is_none());
}

#[test]
fn test_local_param_id_from_char() {
    let id = LocalParamID::from('T');
    assert_eq!(id, LocalParamID('T' as u32));
}

#[test]
fn test_local_param_id_from_multichar_str() {
    let id1 = LocalParamID::from("hello");
    let id2 = LocalParamID::from("hello");
    assert_eq!(id1, id2);

    let id3 = LocalParamID::from("world");
    assert_ne!(id1, id3);
}

/// A parameter inferred to a type of a child scope makes the scopes reach each other in a cycle.
#[test]
fn test_debug_of_scopes_in_a_cycle_ends() {
    let mut parent = Scope::<DemoType>::new_root();
    parent.define(LocalParamID::from("A"), TypeParameter::default());
    let parent = ScopePointer::new(parent);
    let mut child = Scope::new_child(&parent);
    child.define(LocalParamID::from("B"), TypeParameter::default());
    let child = ScopePointer::new(child);
    parent.infer(&"A".into(), expr("B"), ScopePointer::clone(&child)).unwrap();

    assert!(format!("{:?}", *child).contains("ScopePointer(0x"));
    assert!(format!("{parent:?}").starts_with("ScopePointer(0x"));
}

/// `A` is inferred to `B` in another scope, which is inferred to the uninferred `C` in a third one: normalizing `A`
/// gives a portal to a portal.
#[test]
fn test_remove_nested_scope_portals() {
    let c_scope = ScopePointer::new("<C>".parse().unwrap());
    let b_scope: Scope<DemoType> = "<B>".parse().unwrap();
    b_scope.infer(&"B".into(), expr("C"), c_scope).unwrap();
    let a_scope: Scope<DemoType> = "<A>".parse().unwrap();
    a_scope.infer(&"A".into(), expr("B"), ScopePointer::new(b_scope)).unwrap();

    let normalized = expr("A").normalize(&ScopePointer::new(a_scope));
    assert_eq!(normalized.clone().force_remove_scope_portals(), expr_u("C"));
    assert!(normalized.try_remove_scope_portals().is_err());

    let nested = ScopedTypeExpr::scope_portal(
        ScopedTypeExpr::scope_portal(expr("Integer"), ScopePointer::new_root()),
        ScopePointer::new_root(),
    );
    assert_eq!(nested.try_remove_scope_portals().ok(), Some(expr_u("Integer")));
}
