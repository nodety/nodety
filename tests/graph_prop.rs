use crate::common::{graph, sig_u};
use nodety::{NodeSignature, Nodety, demo_type::DemoType, inference::InferenceConfig};
use proptest::prelude::*;

mod common;

fn is_valid_sig(sig: &NodeSignature<DemoType>) -> bool {
    Nodety::new().add_node(sig.clone()).is_ok()
}

fn arb_graph_data() -> impl Strategy<Value = (Vec<NodeSignature<DemoType>>, Vec<(usize, usize, usize, usize)>)> {
    proptest::collection::vec(any::<NodeSignature<DemoType>>(), 2..12)
        .prop_map(|sigs| sigs.into_iter().filter(is_valid_sig).collect::<Vec<_>>())
        .prop_flat_map(|sigs| {
            let n = sigs.len().max(1);
            let edges_strategy = proptest::collection::vec((0..n, 0..n, 0..4usize, 0..4usize), 0..n * 2);
            (Just(sigs), edges_strategy)
        })
}

/// Generic signatures that often fit each other, so that most edges of a random graph take part in inference.
const FITTING_SIGNATURES: [&str; 10] = [
    "() -> (Integer, String)",
    "<T>() -> (T, Array<T>)",
    "<T>(T) -> (T)",
    "<T, U>(T, U) -> (T | U, T & U)",
    "<T, U extends T>(T, U) -> (U, T)",
    "<T extends {}, K extends keyof T>(Array<T>, K) -> (T[K], K)",
    "<A, B>(Array<A>, (A) -> (B) = <P>(P) -> (P)) -> (Array<B>, B)",
    "<A, B>((A) -> (B), A) -> (B, (B) -> (A))",
    "<T>(...T) -> (T, Array<T>)",
    "() -> (<P>(P) -> (P), (Integer) -> (String))",
];

fn arb_fitting_graph_data() -> impl Strategy<Value = (Vec<NodeSignature<DemoType>>, Vec<(usize, usize, usize, usize)>)>
{
    proptest::collection::vec(proptest::sample::select(&FITTING_SIGNATURES[..]).prop_map(sig_u), 2..8).prop_flat_map(
        |sigs| {
            let n = sigs.len();
            (Just(sigs), proptest::collection::vec((0..n, 0..n, 0..2usize, 0..2usize), 1..n * 2))
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]
    #[test]
    fn test_infer_and_validate_no_panic(
        (sigs, edges) in arb_graph_data()
    ) {
        prop_assume!(sigs.len() >= 2);
        let nodety = graph(sigs, edges);
        let scopes = nodety.infer(&InferenceConfig::default());
        let _errors = nodety.validate(&scopes);
    }

    #[test]
    fn test_infer_and_validate_fitting_signatures_no_panic((sigs, edges) in arb_fitting_graph_data()) {
        let nodety = graph(sigs, edges);
        let scopes = nodety.infer(&InferenceConfig::default());
        let _errors = nodety.validate(&scopes);
    }
}
