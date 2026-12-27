use crate::common::graph;
use nodety::{NodeSignature, Nodety, demo_type::DemoType, inference::InferenceConfig};
use proptest::prelude::*;

mod common;

fn arb_graph_data() -> impl Strategy<Value = (Vec<NodeSignature<DemoType>>, Vec<(usize, usize, usize, usize)>)> {
    proptest::collection::vec(any::<NodeSignature<DemoType>>(), 2..12).prop_flat_map(|sigs| {
        let n = sigs.len();
        let edges_strategy = proptest::collection::vec((0..n, 0..n, 0..4usize, 0..4usize), 0..n * 2);
        (Just(sigs), edges_strategy)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]
    #[test]
    fn test_arbitrary_signatures_are_valid(sig in any::<NodeSignature<DemoType>>()) {
        prop_assert_eq!(Nodety::new().add_node(sig).map(|_| ()), Ok(()));
    }

    #[test]
    fn test_infer_and_validate_no_panic(
        (sigs, edges) in arb_graph_data()
    ) {
        let nodety = graph(sigs, edges);
        let scopes = nodety.infer(&InferenceConfig::default());
        let _errors = nodety.validate(&scopes);
    }
}
