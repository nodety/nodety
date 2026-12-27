use crate::common::{expr, expr_u, graph, sig, sig_u};
use DemoType::*;
use TypeExpr::*;
use assert_matches::assert_matches;
use maplit::btreemap;
use nodety::{
    demo_type::DemoType,
    inference::{InferenceConfig, InferenceStep},
    nodety::{Edge, Node},
    scope::{LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    type_expr::{ScopedTypeRef, TypeExpr},
};
use petgraph::graph::NodeIndex;

mod common;

///                  <T>
///  |    int| ----- |T    |
#[test]
fn test_infer_forwards() {
    let engine = graph(vec![sig_u("() -> (Integer)"), sig_u("<T>(T) -> ()")], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();
    assert_eq!(inferred_t.0, Type(Integer));
}

///       <T>
///  |     T| ----- |int    |
#[test]
fn test_infer_backwards() {
    let engine = graph(vec![sig_u("<T>() -> (T)"), sig_u("(Integer) -> ()")], vec![(0, 1, 0, 0)]);

    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();
    assert_eq!(inferred_t.0, Type(Integer));
}

///       <T>        <T>
///  |     T| ----- |T    T| ----- | String     |
#[test]
fn test_infer_multiple_backwards() {
    let engine = graph(
        vec![sig_u("<T>() -> (T)"), sig_u("<T>(T) -> (T)"), sig_u("(String) -> ()")],
        vec![(0, 1, 0, 0), (1, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred_t = scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();
    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(String(None)));
}

///                   <T>            <T>
///  |  String| ----- |T    T| ----- | T   |
#[test]
fn test_infer_multiple_forwards() {
    let engine = graph(
        vec![sig_u("() -> (String)"), sig_u("<T>(T) -> (T)"), sig_u("<T>(T) -> ()")],
        vec![(0, 1, 0, 0), (1, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred_t = scopes.get(&NodeIndex::from(2)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(String(None)));
}

///   <#0>       <#1>
///  | #0| ----- |#1 |
///
/// Expected result:
/// U gets inferred to T and T does not get inferred at all because inferring it from U would create a cycle.
#[test]
fn test_infer_identity() {
    let engine = graph(vec![sig_u("<#0>() -> (#0)"), sig_u("<#1>(#1) -> ()")], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_0 = scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&LocalParamID(0));
    // dbg!(&inferred_0);
    let (inferred_1, ..) = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID(1)).unwrap();

    assert!(inferred_0.is_none());
    assert_eq!(inferred_1, TypeExpr::param_with_infer(LocalParamID(0), true));
}

///                              <T, U>
///  |        Array<int>| ----- | Array<T>    |
///  | (int) -> (String)| ----- | (T) -> (U) |
///
/// Expected result:
/// T should infer to int
/// U should infer to String
#[test]
fn test_infer_map() {
    let engine = graph(
        vec![sig_u("() -> (Array<Integer>, (Integer) -> (String))"), sig_u("<T, U>(Array<T>, (T) -> (U)) -> ()")],
        vec![(0, 1, 0, 0), (0, 1, 1, 1)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();
    let inferred_u = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("U")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(Integer));
    assert_eq!(inferred_u.0.normalize(&inferred_u.1), TypeExpr::Type(String(None)));
}

///                                  <T>
///  |   {a: int, b: string}| ----- | {a: T}    |
///
/// Expected result:
/// T should infer to int
#[test]
fn test_infer_record() {
    let engine = graph(vec![sig_u("() -> ({a: Integer, b: String})"), sig_u("<T>({a: T}) -> ()")], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(Integer));
}

///  <T>                     <U>
///  | {a: int, b: T}| ----- |{a: U}    |
///
/// Expected result:
/// T doesn't get inferred
/// U gets inferred to int
#[test]
fn test_infer_record_both_sides_generic() {
    let engine = graph(vec![sig_u("<T>() -> ({a: Integer, b: T})"), sig_u("<U>({a: U}) -> ()")], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred_t = scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&LocalParamID::from("T"));
    let inferred_u = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("U")).unwrap();

    assert!(inferred_t.is_none());

    assert_eq!(inferred_u.0.normalize(&inferred_u.1), TypeExpr::Type(Integer));
}

///                    <T, U, M>
///  |  string| ----- | T (default type: Int)  |
///  |        |       | U (default type: Int)  |
///  |        |       | M (default type: U)    |
///
/// Expected result:
/// T should infer to String
/// U should infer to Int
/// M should infer to Int
#[test]
fn test_infer_default_types() {
    let mut sig_2 = sig_u("<T, U, M>(T , U, M) -> ()");
    sig_2.default_input_types = btreemap! {
        0 => TypeExpr::Type(DemoType::Integer),
        1 => TypeExpr::Type(DemoType::Integer),
        2 => TypeExpr::param_with_infer(LocalParamID::from("U"), true)
    };

    let engine = graph(vec![sig_u("() -> (String)"), sig_2], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();
    let inferred_u = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("U")).unwrap();
    let inferred_m = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("M")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(String(None)));
    assert_eq!(inferred_u.0.normalize(&inferred_u.1), TypeExpr::Type(Integer));
    assert_eq!(inferred_m.0.normalize(&inferred_m.1), TypeExpr::Type(Integer));
}

///               <T>
///  |  {}| ----- | {a: T} |
///  | Int| ----- | T      |
///
/// Expected result:
/// T gets inferred for Int
#[test]
fn test_infer_invalid_record() {
    let engine =
        graph(vec![sig_u("() -> ({}, Integer)"), sig_u("<T>({a: T}, T) -> ()")], vec![(0, 1, 0, 0), (0, 1, 1, 1)]);

    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(Integer));
}

///                      <T>
///  |        Int| ----- |T  |
///  | Comparable| ----- |T  |
///
/// Expected result:
/// T gets inferred to Comparable because that is the only common supertype.
#[test]
fn test_infer_best_common_supertype() {
    let engine =
        graph(vec![sig_u("() -> (Integer, Comparable)"), sig_u("<T>(T, T) -> ()")], vec![(0, 1, 0, 0), (0, 1, 1, 1)]);
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(Comparable));

    // Verify that the other way around works as well.
    let engine =
        graph(vec![sig_u("() -> (Comparable, Integer)"), sig_u("<T>(T, T) -> ()")], vec![(0, 1, 0, 0), (0, 1, 1, 1)]);
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = scopes.get(&NodeIndex::from(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();

    assert_eq!(inferred_t.0.normalize(&inferred_t.1), TypeExpr::Type(Comparable));
}

///  |  ((Integer, Integer) -> ())  | ----- | <T>((Integer, ...T) -> ()) -> ()  |
/// T should infer to Integer when matching the variadic against the second Integer
#[test]
fn test_infer_variadic_from_function() {
    let engine = graph(
        vec![sig_u("() -> ((Integer, Integer) -> ())"), sig_u("<T>((Integer, ...T) -> ()) -> ()")],
        vec![(0, 1, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("T"), true)
        .normalize(scopes.get(&NodeIndex::from(1)).unwrap());

    assert_eq!(inferred_t, Type(Integer));
}

#[test]
fn test_infer_closure() {
    let engine = graph(
        vec![sig_u("<T extends Never -> Any>() -> (T)"), sig_u("((Integer, Integer) -> (Integer)) -> ()")],
        vec![(0, 1, 0, 0)],
    );
    // dbg!(sig("((Integer, Integer) -> (Integer) | Integer) -> ()"));
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("T"), true)
        .normalize(scopes.get(&NodeIndex::from(0)).unwrap());

    assert_eq!(TypeExpr::NodeSignature(Box::new(sig("(Integer, Integer) -> (Integer)"))), inferred_t);
}
///                                           <T, U>
///            Array<{prev: String}> | ----- | Array<T>    Array<U> |
///                                          |                      |
/// <T>(T) -> (T & {added: Integer}) | ----- | (T) -> (U)           |
#[test]
fn test_infer_generic_map() {
    let engine = graph(
        vec![
            sig_u("() -> (Array<{prev: String}>)"),
            sig_u("() -> (<T>(T) -> (T & {added: Integer}))"),
            sig_u("<T, U>(Array<T>, (T) -> (U)) -> (Array<U>)"),
        ],
        vec![(0, 2, 0, 0), (1, 2, 0, 1)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let scope2 = scopes.get(&NodeIndex::from(2)).unwrap();

    assert_eq!(expr("Array<{prev: String, added: Integer}>"), expr("Array<U>").normalize(scope2))
}

///  |  string| ----- | int |
#[test]
fn test_infer_invalid_types() {
    let engine = graph(vec![sig_u("() -> (String)"), sig_u("(Integer) -> ()")], vec![(0, 1, 0, 0)]);
    engine.infer(&InferenceConfig::default());
}

///                           <T>                   <U>
/// |   {a: Integer}| ------ |T     T['a']| ------- |U          |
#[test]
fn test_infer_from_keyof() {
    let engine = graph(
        vec![sig_u("() -> ({a: Integer})"), sig_u("<T>(T) -> (T['a'])"), sig_u("<U>(U) -> ()")],
        vec![(0, 1, 0, 0), (1, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_u = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("U"), true)
        .normalize(scopes.get(&NodeIndex::from(2)).unwrap());

    assert_eq!(expr("Integer"), inferred_u);
}

///                                  <T>                   <U>
/// |   {a: Array<Integer>}| ------ |T     T['a']| ------- |Array<U>          |
#[test]
fn test_infer_from_nested_keyof() {
    let engine = graph(
        vec![sig_u("() -> ({a: Array<Integer>})"), sig_u("<#0>(#0) -> (#0['a'])"), sig_u("<#1>(Array<#1>) -> ()")],
        vec![(0, 1, 0, 0), (1, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_1 = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID(1), true)
        .normalize(scopes.get(&NodeIndex::from(2)).unwrap());

    assert_eq!(expr("Integer"), inferred_1);
}

/// This test used to fail because here:      
///  <T>                 <C>
/// |   T['abc] | ----- | C  |
///
/// C Used to get inferred from (bound of T)['abc'] before T was inferred.
#[test]
fn test_infer_from_index() {
    let engine = graph(
        // Reversed order because otherwise the test might falsely pass because #1 gets inferred first anyway
        vec![
            sig_u("<#1, #2 extends keyof #1>(Array<#1>) -> ()"),
            sig_u("<#0 extends {a: Array<Any>}>(#0 = {a: Array<Integer>}) -> (#0['a'])"),
        ],
        vec![(1, 0, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_1 = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID(1), true)
        .normalize(scopes.get(&NodeIndex::from(0)).unwrap());

    assert_eq!(expr("Integer"), inferred_1);
}

/// Outdated
///  <T>                 <#0, #1>
///                      | Boolean       |       <T>
/// | T = 'a'  T | ----- | #0    #0 | #1 | ----- | T |
///                      |               |
/// | T = 'b'  T | ----- | #1            |
///
/// T should infer to 'a' | 'b'
#[test]
fn test_infer_from_ternary() {
    let engine = graph(
        // Reversed order because otherwise the test might falsely pass because #1 gets inferred first anyway
        vec![
            /* 0 */ sig_u("<T>(T = 'false-starts') -> (T)"),
            /* 1 */ sig_u("<T>(T = 'DQT') -> (T)"),
            /* 2 */ sig_u("<#1, #2>(Boolean, #1, #2) -> (#1 | #2)"),
            /* 3 */
            sig_u(
                "() -> ({ result_table: Array<{ time: Integer | Unit, DNS: Boolean, DNF: Boolean, DQT: Boolean, false-starts: Integer, DQS: Boolean }> })",
            ),
            /* 4 */ sig_u("<T>(T) -> (T['result_table'])"),
            /* 5 */ sig_u("<C, K extends keyof C>(Array<C>, K) -> ()"),
        ],
        vec![(0, 2, 0, 1), (1, 2, 0, 2), (3, 4, 0, 0), (4, 5, 0, 0), (2, 5, 0, 1)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("K"), true)
        .normalize(scopes.get(&NodeIndex::from(5)).unwrap());

    assert_eq!(expr("'false-starts' | 'DQT'"), inferred_t);
}

#[test]
fn test_si_division() {
    let engine = graph(
        vec![
            // m / s
            sig_u("<A extends AnySI, B extends AnySI>(a: A = SI(1,0,1), b: B = SI(1,1)) -> (A / B)"),
            sig_u("<T>(T) -> ()"),
        ],
        vec![(0, 1, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_t = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("T"), true)
        .normalize(scopes.get(&NodeIndex::from(1)).unwrap());

    assert_eq!(expr("SI(1,-1,1)"), inferred_t);
}

/// # Example:                   <U>
/// |    <T>(T) -> (T) | ------- | (U) -> (Integer)    |
///
/// Expect T to get inferred from Integer on the fly during
/// candidate collection so that later U gets inferred to Integer.
#[test]
fn test_infer_during_candidate_collection() {
    let engine = graph(vec![sig_u("() -> (<T>(T) -> (T))"), sig_u("<U>((U) -> (Integer)) -> ()")], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());

    let inferred_u = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("U"), true)
        .normalize(scopes.get(&NodeIndex::from(1)).unwrap());

    assert_eq!(expr("Integer"), inferred_u);

    // Test the same scenario again but this time with
    // infer_candidates = false

    let scopes = engine.infer(&InferenceConfig {
        steps: InferenceStep::default_steps()
            .into_iter()
            .map(|mut step| {
                step.infer_candidates = false;
                step
            })
            .collect(),
        ..Default::default()
    });

    let inferred_u = TypeExpr::<DemoType, ScopedTypeRef<DemoType>>::param_with_infer(LocalParamID::from("U"), true)
        .normalize(scopes.get(&NodeIndex::from(1)).unwrap());

    // The closure's `T`, behind a portal to its scope.
    assert_matches!(inferred_u, TypeExpr::Ref(ScopedTypeRef::ScopedExpr { .. }));
    assert_eq!(expr_u("T"), inferred_u.force_remove_scope_portals());
}

///                                         <T>
///  |  ((Integer, Integer) -> ())  | ----- | ((Integer, ...T) -> ()) -> ()  |
#[test]
fn test_infer_from_generic_varg() {
    let engine = graph(
        vec![sig_u("() -> ((Integer, Integer) -> ())"), sig_u("<T>((Integer, ...T) -> ()) -> ()")],
        vec![(0, 1, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred_t = scopes.get(&NodeIndex::new(1)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap().0;
    assert_eq!(expr("Integer"), inferred_t);
}

/// Don't delete this test! It tests, that type params can only get inferred when their bounds are inferred.
/// More info in `Candidates::pick_best`.
///
///                  <T, U extends T>
///  |Integer| ----- |T            |
///  | String| ----- |U            |
#[test]
fn test_validate_invalid_bounds_dont_infer_generic() {
    let engine = graph(
        vec![sig_u("() -> (Integer, String)"), sig_u("<T, U extends T>(T, U) -> ()")],
        vec![(0, 1, 0, 0), (0, 1, 1, 1)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let scope = scopes.get(&NodeIndex::from(1)).unwrap();

    let (inferred_t, _) = scope.lookup_inferred(&LocalParamID::from("T")).unwrap();
    assert_eq!(expr("Integer"), inferred_t);

    let inferred_u = scope.lookup_inferred(&LocalParamID::from("U"));
    assert!(inferred_u.is_none());
}

///                         Element at index (optional)         
///                          <T>                                  <U>
///  |Array<Integer>| ----- |Array<T>             T | Unit| ---- | U      |
#[test]
fn test_infer_most_generic_type_from_element_at_index() {
    let engine = graph(
        vec![sig_u("() -> (Array<Integer>)"), sig_u("<T>(Array<T>) -> (T | Unit)"), sig_u("<U>(U) -> ()")],
        vec![(0, 1, 0, 0), (1, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let scope2 = scopes.get(&NodeIndex::from(2)).unwrap();

    let (inferred_u, inferred_u_scope) = scope2.lookup_inferred(&"U".into()).unwrap();
    assert_eq!(expr("Integer | Unit"), inferred_u.normalize(&inferred_u_scope));
}

///
///                                       <T>
///  |Array<Integer>|Array<Float>| ----- |Array<T>     |
#[test]
fn test_infer_from_param_inside_union() {
    let engine =
        graph(vec![sig_u("() -> (Array<Integer> | Array<Float>)"), sig_u("<T>(Array<T>) -> ()")], vec![(0, 1, 0, 0)]);
    let scopes = engine.infer(&InferenceConfig::default());

    let scopes1 = scopes.get(&NodeIndex::from(1)).unwrap();

    let (inferred_t, inferred_t_scope) = scopes1.lookup_inferred(&"T".into()).unwrap();
    assert_eq!(expr("Integer | Float"), inferred_t.normalize(&inferred_t_scope));
}

///   <T>
///  |  T| ------------------------------------------------+---- |C   C| ----- |{a: Integer}|
///      +---- |{a: Integer}   {a: Integer, b: String}| ---+---- |C    |
///
/// Expected result:
/// C must not get inferred from the second input alone, while the first input is still waiting for T.
/// T gets inferred to {a: Integer} and C to the common supertype {a: Integer}.
#[test]
fn test_infer_param_waits_for_pending_candidates() {
    let engine = graph(
        vec![
            sig_u("<T>() -> (T)"),
            sig_u("({a: Integer}) -> ({a: Integer, b: String})"),
            sig_u("<C>(C, C) -> (C)"),
            sig_u("({a: Integer}) -> ()"),
        ],
        vec![(0, 1, 0, 0), (0, 2, 0, 0), (1, 2, 0, 1), (2, 3, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let (inferred_t, inferred_t_scope) = scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&"T".into()).unwrap();
    let (inferred_c, inferred_c_scope) = scopes.get(&NodeIndex::from(2)).unwrap().lookup_inferred(&"C".into()).unwrap();

    assert_eq!(expr("{a: Integer}"), inferred_t.normalize(&inferred_t_scope));
    assert_eq!(expr("{a: Integer}"), inferred_c.normalize(&inferred_c_scope));
    assert_eq!(engine.validate(&scopes), []);
}

///   <T>                                                         <C extends {}>
///  |  T| ------------------------------------------------+---- |C   |
///      +---- |{a: Integer}   {a: Integer, b: String}| ---+---- |C   |
///
/// Expected result:
/// T and C wait for each other, so C gets inferred from the second input first.
/// T flows into {a: Integer} and C = {a: Integer, b: String}, so it must be a subtype of both.
#[test]
fn test_infer_backwards_picks_common_subtype() {
    let engine = graph(
        vec![
            sig_u("<T>() -> (T)"),
            sig_u("({a: Integer}) -> ({a: Integer, b: String})"),
            sig_u("<C extends {}>(C, C) -> ()"),
        ],
        vec![(0, 1, 0, 0), (0, 2, 0, 0), (1, 2, 0, 1)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    let (inferred_t, inferred_t_scope) = scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&"T".into()).unwrap();

    assert_eq!(expr("{a: Integer, b: String}"), inferred_t.normalize(&inferred_t_scope));
    assert_eq!(engine.validate(&scopes), []);
}

///   <T>
///  |  T| ----- |{a: Integer}|
///      +------ |{b: String} |
///
/// Expected result:
/// T gets inferred to the intersection of both upper bounds.
#[test]
fn test_infer_backwards_intersects_upper_bounds() {
    let engine = graph(
        vec![sig_u("<T>() -> (T)"), sig_u("({a: Integer}) -> ()"), sig_u("({b: String}) -> ()")],
        vec![(0, 1, 0, 0), (0, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    assert_eq!(engine.validate(&scopes), []);
}

///   <T>
///  |  T| ----- |Integer|
///      +------ |String |
///
/// Expected result:
/// The upper bounds have nothing in common, so T doesn't get inferred.
#[test]
fn test_infer_backwards_disjoint_upper_bounds() {
    let engine = graph(
        vec![sig_u("<T>() -> (T)"), sig_u("(Integer) -> ()"), sig_u("(String) -> ()")],
        vec![(0, 1, 0, 0), (0, 2, 0, 0)],
    );
    let scopes = engine.infer(&InferenceConfig::default());

    assert!(scopes.get(&NodeIndex::from(0)).unwrap().lookup_inferred(&"T".into()).is_none());
}

// #[test]
// fn test_infer_outer_signature_identity() {
//     let mut nodety = Nodety::<DemoType>::new();
//     let root_id = nodety.add_node(sig_u("<I, O>() -> ()")).unwrap();

//     let input_node = nodety.add_node(Node::new_child(sig_u("() -> (I)"), root_id)).unwrap();
//     let output_node = nodety.add_node(Node::new_child(sig_u("(O) -> ()"), root_id)).unwrap();

//     nodety.add_edge(input_node, output_node, Edge { source_port: 0, target_port: 0 }).unwrap();

//     let scopes = nodety.infer(&InferenceConfig::default());

//     // let outer_sig = NodeSigna
// }

// pub fn build_outer_signature

///   <T>                <T>
///  | T | Integer| ----- |T    T extends Unit ? Integer : String| ----- |Any     |
///
/// Distributing the conditional over the inferred `T | Integer` used to resolve the source's `T` in the
/// conditional's own scope, where `T` is inferred to `T | Integer` again and distributes forever.
#[test]
fn test_infer_conditional_over_union_with_same_named_param() {
    let validate = |source: &str| {
        let engine = graph(
            vec![sig_u(source), sig_u("<T>(T) -> (T extends Unit ? Integer : String)"), sig_u("(Any) -> ()")],
            vec![(0, 1, 0, 0), (1, 2, 0, 0)],
        );
        engine.validate(&engine.infer(&InferenceConfig::default()))
    };
    // Must behave exactly as if the params had different names.
    assert_eq!(validate("<T>() -> (T | Integer)"), validate("<U>() -> (U | Integer)"));
}

fn inferred_t(engine: &nodety::Nodety<DemoType>, node: usize) -> TypeExpr<DemoType, ScopedTypeRef<DemoType>> {
    let scopes = engine.infer(&InferenceConfig::default());
    let inferred =
        scopes.get(&NodeIndex::from(node as u32)).unwrap().lookup_inferred(&LocalParamID::from("T")).unwrap();
    inferred.0.normalize(&inferred.1)
}

fn root() -> nodety::scope::ScopePointer<DemoType> {
    nodety::scope::ScopePointer::new_root()
}

///  | 'a' | 'b'| ----- |T        |
///                     |!T  'c'  |
#[test]
fn a_union_of_literals_infers_a_supertype_of_the_union() {
    let engine = graph(
        vec![sig_u("() -> ('a' | 'b')"), sig_u("() -> ('c')"), sig_u("<T>(T, !T) -> ()")],
        vec![(0, 2, 0, 0), (1, 2, 0, 1)],
    );
    let t = inferred_t(&engine, 2);
    assert!(t.supertype_of(&expr("'a' | 'b'"), &root(), &root()).is_supertype(), "{t:?}");
}

///  | 'a'| ----- |T  |
///  | 'b'| ----- |T  |
#[test]
fn two_literals_infer_their_common_supertype() {
    let engine = graph(
        vec![sig_u("() -> ('a')"), sig_u("() -> ('b')"), sig_u("<T>(T, T) -> ()")],
        vec![(0, 2, 0, 0), (1, 2, 0, 1)],
    );
    assert_eq!(inferred_t(&engine, 2), Type(String(None)));
}

///  | Integer| ----- |T  |
///  | 'b'    | ----- |T  |
#[test]
fn candidates_without_a_common_supertype_infer_their_union() {
    let engine = graph(
        vec![sig_u("() -> (Integer)"), sig_u("() -> ('b')"), sig_u("<T>(T, T) -> ()")],
        vec![(0, 2, 0, 0), (1, 2, 0, 1)],
    );
    let t = inferred_t(&engine, 2);
    assert!(t.supertype_of(&expr("Integer | 'b'"), &root(), &root()).is_supertype(), "{t:?}");
    assert!(!t.supertype_of(&expr("Float"), &root(), &root()).is_supertype(), "{t:?}");
}

/// A closure whose output depends on its input: `T` waits for `M` (closure output) and `M` for `T` (closure input).
/// The cycle is entered from the data outside it.
///
///                 <T>
///  | Integer| --- |T  T|
///                 |  | () -> (T) | --- |<M>(M) -> (M extends Integer ? Integer : Float)| --- |(T) -> ()|  |
#[test]
fn a_cycle_through_a_closure_infers_from_outside_the_cycle() {
    let mut engine = graph(vec![sig_u("() -> (Integer)"), sig_u("<T>(T) -> (T)")], vec![(0, 1, 0, 0)]);
    let parent = Some(NodeIndex::from(1));
    let closure = ["() -> (T)", "<M extends Integer | Float>(M) -> (M extends Integer ? Integer : Float)", "(T) -> ()"]
        .map(|signature| engine.add_node(Node { signature: sig_u(signature), parent, ..Default::default() }).unwrap());
    engine.add_edge(closure[0], closure[1], Edge { source_port: 0, target_port: 0 }).unwrap();
    engine.add_edge(closure[1], closure[2], Edge { source_port: 0, target_port: 0 }).unwrap();

    assert_eq!(inferred_t(&engine, 1), Type(Integer));
    assert!(engine.validate(&engine.infer(&InferenceConfig::default())).is_empty());
}

/// A closure that takes more than it is called with fits, and still infers the other parameters of its input: here
/// `T` from the `row` of a closure taking any `kind`, called with the kind `1`.
#[test]
fn a_closure_with_a_wider_input_infers_the_parameters_next_to_it() {
    let nodety = graph(
        vec![sig_u("() -> (({kind: Integer, row: String}) -> ())"), sig_u("<T>(({kind: 1, row: T}) -> ()) -> (T)")],
        vec![(0, 1, 0, 0)],
    );
    let scopes = nodety.infer(&InferenceConfig::default());
    assert_eq!(nodety.validate(&scopes), vec![]);
    let inferred_t = scopes[&NodeIndex::from(1)].lookup_inferred(&LocalParamID::from("T")).unwrap();
    assert_eq!(inferred_t.0, Type(String(None)));
}

/// The parameters of a generic closure are inferred from the input it flows into, whose inputs are narrower than the
/// closure's: here `C` of a comparison taking any `index`, flowing into an input called with the index `1`.
#[test]
fn a_generic_closure_with_a_wider_input_infers_its_parameters() {
    let nodety = graph(
        vec![
            sig_u("() -> (<C extends {time: Comparable | Unit}>({index: Integer, row: Array<C>}) -> (Integer))"),
            sig_u("(({index: 1, row: Array<{time: Integer | Unit, club: String}>}) -> (Integer)) -> ()"),
        ],
        vec![(0, 1, 0, 0)],
    );
    let scopes = nodety.infer(&InferenceConfig::default());
    assert_eq!(nodety.validate(&scopes), vec![]);
}

/// The second node feeds its own first input: `A` has the candidates `A | B`, from that edge, and what the closure takes.
/// The first one references `A`, so it can't be picked and nothing waits for the `B` in it.
#[test]
fn a_candidate_that_references_its_own_parameter_is_not_waited_for() {
    let nodety = graph(
        vec![sig_u("() -> ((Integer) -> (String))"), sig_u("<A, B>(A, (B) -> (A | B)) -> (B, A | B)")],
        vec![(1, 1, 1, 0), (0, 1, 0, 1)],
    );
    let scopes = nodety.infer(&InferenceConfig::default());
    assert_eq!(expr("A").normalize(&scopes[&NodeIndex::new(1)]), expr("String"));
}

/// The parameter gets inferred to the type of the generic closure, which then has to be a supertype of the closure.
#[test]
fn test_generic_closure_flows_through_a_parameter() {
    for (source, target) in [
        ("() -> (<P>(P) -> (P))", "<T>(T) -> (T)"),
        ("() -> ({f: <P>(P) -> (P)})", "<T>({f: T}) -> (T)"),
        ("() -> (<P>(P) -> (P))", "<T extends (Integer) -> (Integer)>(T) -> (T)"),
        ("() -> (<P>(P) -> (P))", "<T>(T | Unit) -> (T)"),
        ("() -> (<P>(P) -> (P))", "((<P>(P) -> (P)) | Unit) -> ()"),
    ] {
        let graph = graph(vec![sig_u(source), sig_u(target)], vec![(0, 1, 0, 0)]);
        let scopes = graph.infer(&InferenceConfig::default());
        assert_eq!(graph.validate(&scopes), [], "{source} into {target}");
    }
}

/// The parameters of a signature in a bound belong to the bound, inference doesn't wait for them.
#[test]
fn test_parameter_bound_by_a_generic_signature_is_inferred() {
    for (source, bound) in [
        ("<P>(P) -> (P)", "<P>(P) -> (P)"),
        ("(Any) -> (Integer)", "<P>(P) -> (Any)"),
        ("{f: <P>(P) -> (P)}", "{f: <P>(P) -> (P)}"),
        ("(Any) -> ({a: Never})", "<P>(P) -> ({[K in keyof {a: Unit}]: P})"),
        ("(Any) -> (Never)", "<P>(P) -> ({[K in keyof P]: K})"),
    ] {
        let source_node = sig_u(&format!("() -> ({source})"));
        let graph = graph(vec![source_node, sig_u(&format!("<T extends {bound}>(T) -> (T)"))], vec![(0, 1, 0, 0)]);
        let scopes = graph.infer(&InferenceConfig::default());
        let (inferred, scope) = scopes[&NodeIndex::from(1)].lookup_inferred(&"T".into()).expect(bound);
        assert_eq!(inferred.normalize(&scope), expr(source));
    }
}

/// Each arm and each union nested in it as a further candidate would be compared with all the others, which took cubic
/// time in the number of arms.
#[test]
fn a_union_is_a_single_candidate_of_a_parameter() {
    let mut scope = Scope::new_root();
    scope.define("T".into(), TypeParameter::default());
    let scope = ScopePointer::new(scope);
    let union = expr("1 | 2 | 3 | 4 | 5");
    let candidates = expr("T").collect_candidates(&union, &scope, &ScopePointer::new_root(), true, false);
    let candidates: Vec<_> = candidates.into_values().flatten().map(|candidate| candidate.t).collect();
    assert_eq!(candidates, [union]);
}

/// A parameter that flows into a union wider than its bound is the part of the union within the bound, however the union
/// is nested.
#[test]
fn a_bounded_parameter_flows_into_a_wider_union() {
    for (union, inferred) in [
        ("(Integer | String) | Unit", "Integer | String"),
        ("Integer | (String | Unit)", "Integer | String"),
        ("Unit | (Integer | String)", "Integer | String"),
        ("(Boolean | Integer) | (Unit | String)", "Integer | String"),
        ("Integer | Unit", "Integer"),
    ] {
        let output = (sig_u("<T extends Integer | String>() -> (T, Array<T>)"), sig_u(&format!("({union}) -> ()")));
        let closure = (
            sig_u("<T extends Integer | String>((T) -> (Integer)) -> (T, Array<T>)"),
            sig_u(&format!("() -> (({union}) -> (Integer))")),
        );
        for ((bounded, other), edge) in [(output, (0, 1, 0, 0)), (closure, (1, 0, 0, 0))] {
            let nodety = graph(vec![bounded, other, sig_u("<S>(Array<S>) -> (S)")], vec![edge, (0, 2, 1, 0)]);
            let scopes = nodety.infer(&InferenceConfig::default());
            assert_eq!(nodety.validate(&scopes), [], "{union}");
            assert_eq!(expr("S").normalize(&scopes[&NodeIndex::new(2)]), expr(inferred), "{union}");
        }
    }
}
