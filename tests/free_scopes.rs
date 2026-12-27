//! `free_scopes` leaves nothing of an inference behind, dropping the scopes can.

use crate::common::{expr, graph, sig_u};
use nodety::{
    Nodety,
    demo_type::DemoType,
    inference::{InferenceConfig, free_scopes},
    scope::ScopePointer,
};
use proptest::{
    collection::vec,
    prop_oneof,
    strategy::{Just, Strategy, ValueTree},
    test_runner::TestRunner,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

mod common;

thread_local! {
    static ALLOCATED: Cell<isize> = const { Cell::new(0) };
}

/// Counts the bytes each thread holds: tests run in parallel.
struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.set(ALLOCATED.get() + layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        ALLOCATED.set(ALLOCATED.get() - layout.size() as isize);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// The bytes left after `run`.
fn left_by(run: impl FnOnce()) -> isize {
    let before = ALLOCATED.get();
    run();
    ALLOCATED.get() - before
}

fn infer_and_free(nodety: &Nodety<DemoType>) {
    let scopes = nodety.infer(&InferenceConfig::default());
    nodety.validate(&scopes);
    free_scopes(scopes);
}

/// Nodes whose types refer to each other in cycles when they are wired, by outputs and inputs.
const NODES: [&str; 10] = [
    "() -> (Array<Integer>)",
    "() -> (Array<{a: Integer}>)",
    "() -> (<T>(T) -> (T))",
    "() -> (<T, U>(T, U) -> (U))",
    "() -> (<T extends {a: Any}>(T) -> (Array<T>))",
    "<T>(T) -> (T)",
    "<T>(T) -> (Array<T>)",
    "<T>(Array<T>, T) -> (T)",
    "<I, O>(Array<I>, (I) -> (O)) -> (Array<O>)",
    "<A, B>((A) -> (B), (B) -> (A)) -> ((A) -> (A))",
];

/// `edges`: source node, target node, target input.
fn wire(nodes: &[usize], edges: &[(usize, usize, usize)]) -> Nodety<DemoType> {
    let signatures = nodes.iter().map(|node| sig_u(NODES[*node])).collect();
    graph(signatures, edges.iter().map(|(source, target, input)| (*source, *target, 0, *input)).collect())
}

/// The bytes left when the scopes are only dropped, and when they are freed.
fn dropped_and_freed(nodety: &Nodety<DemoType>) -> (isize, isize) {
    // Once before measuring: some things are allocated once and kept.
    infer_and_free(nodety);
    let dropped = left_by(|| drop(nodety.infer(&InferenceConfig::default())));
    (dropped, left_by(|| infer_and_free(nodety)))
}

/// | list | -> | map |
/// | `<T>(T) -> (T)` | -> | |
#[test]
fn a_generic_closure_into_a_map_is_freed() {
    let (dropped, freed) = dropped_and_freed(&wire(&[0, 2, 8], &[(0, 2, 0), (1, 2, 1)]));
    assert!(dropped > 0, "no cycle of scopes, so this tests nothing");
    assert_eq!(freed, 0);
}

#[test]
fn nothing_is_left_of_random_graphs() {
    let mut runner = TestRunner::deterministic();
    // Two lists, two closures and two maps over them, the second also over the first, and two nodes of any kind.
    let nodes = (0..2usize, 0..2usize, 2..5usize, 2..5usize, Just(8), Just(8), 0..NODES.len(), 0..NODES.len());
    let maps = (0..2usize, 2..4usize, prop_oneof![0..2usize, Just(4)], 2..4usize);
    let others = vec((0..8usize, 0..8usize, 0..2usize), 0..5);
    let graphs =
        (nodes, maps, others).prop_map(|((a, b, c, d, e, f, g, h), (list, closure, other_list, other), others)| {
            let maps = [(list, 4, 0), (closure, 4, 1), (other_list, 5, 0), (other, 5, 1)];
            ([a, b, c, d, e, f, g, h], maps.into_iter().chain(others).collect::<Vec<_>>())
        });
    let mut leaking = 0;
    for _ in 0..500 {
        let (nodes, edges) = graphs.new_tree(&mut runner).unwrap().current();
        let (dropped, freed) = dropped_and_freed(&wire(&nodes, &edges));
        assert_eq!(freed, 0, "{nodes:?} {edges:?}");
        leaking += usize::from(dropped > 0);
    }
    assert!(leaking > 100, "only {leaking} graphs have a cycle of scopes, so this tests too little");
}

/// An inferred type taken out of a scope before stays what it is, and the scope itself only says it knows none.
#[test]
fn a_kept_scope_has_no_inferred_types() {
    let nodety = wire(&[0, 6], &[(0, 1, 0)]);
    let scopes = nodety.infer(&InferenceConfig::default());
    let scope = scopes.values().last().unwrap().clone();
    let inferred = |scope: &ScopePointer<DemoType>| scope.all_defined().filter(|(_, var)| var.is_inferred()).count();
    let output = expr("Array<T>");
    assert_eq!(inferred(&scope), 1);
    let before = output.normalize(&scope);
    free_scopes(scopes);
    assert_eq!(inferred(&scope), 0);
    assert_eq!(before, expr("Array<Array<Integer>>"));
    assert_eq!(output.normalize(&scope), output);
}
