//! A parameter that its own children flow back into, like the state of a loop.
use crate::common::{expr, graph, sig_u};
use nodety::{Node, Nodety, demo_type::DemoType, inference::InferenceConfig, nodety::Edge};

mod common;

const UNION: &str = "<A, B>(A, B) -> (A | B)";

/// The type of the state `T` of a loop that starts with `start` and returns what `merge` makes of `T` and `merged`. The
/// graph must be valid.
#[track_caller]
fn state_of_loop(start: &str, merge: &str, merged: &str) -> String {
    let mut nodety = Nodety::<DemoType>::new();
    let start = nodety.add_node(sig_u(&format!("() -> ({start})"))).unwrap();
    let merged = nodety.add_node(sig_u(&format!("() -> ({merged})"))).unwrap();
    let repeat = nodety.add_node(sig_u("<T>(T) -> (T)")).unwrap();
    let input = nodety.add_node(Node::new_child(sig_u("() -> (T)"), repeat)).unwrap();
    let merge = nodety.add_node(Node::new_child(sig_u(merge), repeat)).unwrap();
    let output = nodety.add_node(Node::new_child(sig_u("(T) -> ()"), repeat)).unwrap();
    for (source, target, target_port) in [(start, repeat, 0), (input, merge, 0), (merged, merge, 1), (merge, output, 0)]
    {
        nodety.add_edge(source, target, Edge { source_port: 0, target_port }).unwrap();
    }
    let scopes = nodety.infer(&InferenceConfig::default());
    assert_eq!(nodety.validate(&scopes), vec![]);
    expr("T").normalize(&scopes[&repeat]).force_remove_scope_portals().to_string()
}

/// `T | Boolean` can't be a candidate for `T`, but it took the `Boolean` the loop starts with with it.
#[test]
fn the_start_equals_an_arm_of_what_the_loop_returns() {
    assert_eq!(state_of_loop("Boolean", UNION, "Boolean"), "Boolean");
}

/// `T | String` can't be a candidate for `T`, but its `String` is one.
#[test]
fn the_loop_adds_an_arm() {
    assert_eq!(state_of_loop("Integer", UNION, "String"), "Integer | String");
}

/// `T` waits for `X` and `X` for `T`. The one inferred first has to get what flows into the other.
#[test]
fn the_loop_merges_with_a_generic_node() {
    assert_eq!(state_of_loop("Integer", "<X>(X, X) -> (X)", "String"), "Integer | String");
}

/// `Unit` alone is no type for the first `T`: it also flows into a record.
#[test]
fn a_parameter_that_flows_into_a_union_is_not_one_of_its_arms() {
    let nodety = graph(
        vec![sig_u("<T>(T | Unit) -> (T)"), sig_u("<T>(T | Unit) -> (T)"), sig_u("({a: Integer | Unit}) -> ()")],
        vec![(0, 1, 0, 0), (0, 2, 0, 0)],
    );
    assert_eq!(nodety.validate(&nodety.infer(&InferenceConfig::default())), []);
}
