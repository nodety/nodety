//! Candidates from the type an operation computes to.
use nodety::{
    NodeSignature, Nodety, Type, TypeExpr,
    inference::InferenceConfig,
    nodety::Edge,
    scope::type_parameter::TypeParameter,
    type_expr::{OperandRef, ParamRef, TypeRef, node_signature::port_types::PortTypes},
};

#[derive(Debug, Clone, PartialEq)]
enum MyType {
    Pair,
    Integer,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MakePair;

impl Type for MyType {
    type Operator = MakePair;

    fn operation<R: OperandRef<Self>>(a: &TypeExpr<Self, R>, _: &MakePair, b: &TypeExpr<Self, R>) -> TypeExpr<Self, R> {
        pair(a.clone(), b.clone())
    }
}

fn pair<R: TypeRef>(a: TypeExpr<MyType, R>, b: TypeExpr<MyType, R>) -> TypeExpr<MyType, R> {
    TypeExpr::Constructor { inner: MyType::Pair, parameters: [("a".into(), a), ("b".into(), b)].into() }
}

/// `() -> (Integer MakePair Integer)` into `<T>(Pair<T, T>) -> (T)`: `T` is looked up in the scope of its own node.
#[test]
fn test_parameter_is_inferred_from_the_result_of_an_operation() {
    let integer = || Box::new(TypeExpr::Type(MyType::Integer));
    let operation = TypeExpr::Operation { a: integer(), operator: MakePair, b: integer() };
    let ports = |port| TypeExpr::from(PortTypes::from_ports(vec![port]));

    let mut graph = Nodety::<MyType>::new();
    let source = graph.add_node(NodeSignature { outputs: ports(operation), ..Default::default() }).unwrap();
    let target = graph
        .add_node(NodeSignature {
            parameters: [("T".into(), TypeParameter::default())].into_iter().collect(),
            inputs: ports(pair(TypeExpr::param("T"), TypeExpr::param("T"))),
            ..Default::default()
        })
        .unwrap();

    graph.add_edge(source, target, Edge { source_port: 0, target_port: 0 }).unwrap();

    let scopes = graph.infer(&InferenceConfig::default());

    assert_eq!(graph.validate(&scopes), []);
    let scope = &scopes[&target];
    assert_eq!(TypeExpr::<_, ParamRef>::param("T").normalize(scope), TypeExpr::Type(MyType::Integer));
}
