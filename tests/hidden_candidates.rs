//! `Array<T>` against a source that isn't inferred yet says nothing about `T`, but it will: `T` waits for it.
use crate::common::{expr, graph, sig_u};
use nodety::{Node, Nodety, demo_type::DemoType, inference::InferenceConfig};
use petgraph::graph::NodeIndex;

mod common;

const CONCAT: &str = "<T>(Array<T>, Array<T>) -> (Array<T>)";

/// The type of `output` of the last node. The graph must be valid.
#[track_caller]
fn output_of_last(nodes: &[&str], edges: &[(usize, usize, usize, usize)], output: &str) -> String {
    let engine = graph(nodes.iter().map(|node| sig_u(node)).collect(), edges.to_vec());
    let scopes = engine.infer(&InferenceConfig::default());
    assert_eq!(engine.validate(&scopes), vec![], "{nodes:?}");
    expr(output).normalize(&scopes[&NodeIndex::new(nodes.len() - 1)]).force_remove_scope_portals().to_string()
}

/// `T` was picked from the list that was known first, and the other one didn't fit then.
#[test]
fn lists_of_different_types_through_a_generic_node() {
    let nodes = ["() -> (Array<Integer>)", "() -> (Array<String>)", "<X>(X) -> (X)", CONCAT];
    for (generic_input, other_input) in [(0, 1), (1, 0)] {
        let edges = [(1, 2, 0, 0), (2, 3, 0, generic_input), (0, 3, 0, other_input)];
        let inferred = output_of_last(&nodes, &edges, "T");
        assert!(["Integer | String", "String | Integer"].contains(&inferred.as_str()), "{inferred}");
    }
}

#[test]
fn a_chain_of_hidden_types() {
    let nodes = [
        "() -> ({x: Array<Integer>})",
        "() -> (Array<String>)",
        "<X>(X) -> (X)",
        "<Y>({x: Y}) -> (Y)",
        "<Z>(Z) -> (Z)",
        CONCAT,
    ];
    let edges = [(0, 2, 0, 0), (2, 3, 0, 0), (3, 4, 0, 0), (4, 5, 0, 0), (1, 5, 0, 1)];
    assert_eq!(output_of_last(&nodes, &edges, "T"), "Integer | String");
}

/// What hides the other candidate never gets a type of its own: `T` doesn't wait for it forever.
#[test]
fn a_hidden_type_without_a_source() {
    let nodes = ["() -> (Array<Integer>)", "<X>() -> (X)", CONCAT];
    assert_eq!(output_of_last(&nodes, &[(1, 2, 0, 0), (0, 2, 0, 1)], "T"), "Integer");
}

/// What the second child raises is only known once its own `E` is. `R` was inferred from the first child alone.
#[test]
fn a_handled_effect_from_a_generic_child() {
    let mut nodety = Nodety::<DemoType>::new();
    let catcher = nodety.add_node(sig_u("<E, R>() -> (R) effects <E> handles <{kind: 'a', row: R}>")).unwrap();
    let raise = |row: &str| sig_u(&format!("() -> () effects <{{kind: 'a', row: {row}}}>"));
    nodety.add_node(Node::new_child(raise("Integer"), catcher)).unwrap();
    let group = nodety.add_node(Node::new_child(sig_u("<E>() -> () effects <E>"), catcher)).unwrap();
    nodety.add_node(Node::new_child(raise("Boolean"), group)).unwrap();

    let scopes = nodety.infer(&InferenceConfig::default());
    assert_eq!(nodety.validate(&scopes), vec![]);
    let caught = expr("R").normalize(&scopes[&catcher]).force_remove_scope_portals();
    assert_eq!(caught.to_string(), "Integer | Boolean");
}
