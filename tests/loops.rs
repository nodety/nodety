//! A parameter that its own children flow back into, like the state of a loop.
use crate::common::{expr, sig_u};
use nodety::{Node, Nodety, demo_type::DemoType, inference::InferenceConfig, nodety::Edge};

mod common;

/// The type of the state `T` of a loop that starts with `start` and returns `T | merged`. The graph must be valid.
#[track_caller]
fn state_of_loop(start: &str, merged: &str) -> String {
    let mut nodety = Nodety::<DemoType>::new();
    let start = nodety.add_node(sig_u(&format!("() -> ({start})"))).unwrap();
    let merged = nodety.add_node(sig_u(&format!("() -> ({merged})"))).unwrap();
    let repeat = nodety.add_node(sig_u("<T>(T) -> (T)")).unwrap();
    let input = nodety.add_node(Node::new_child(sig_u("() -> (T)"), repeat)).unwrap();
    let merge = nodety.add_node(Node::new_child(sig_u("<A, B>(A, B) -> (A | B)"), repeat)).unwrap();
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
    assert_eq!(state_of_loop("Boolean", "Boolean"), "Boolean");
}

/// `T | String` can't be a candidate for `T`, but its `String` is one.
#[test]
fn the_loop_adds_an_arm() {
    assert_eq!(state_of_loop("Integer", "String"), "Integer | String");
}
