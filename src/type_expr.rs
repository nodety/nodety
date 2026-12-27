use crate::{
    inference::infer,
    nodety::inference::{Flow, InferenceConfig, InferenceDirection, InferenceStep},
    scope::{GlobalParameterId, LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    r#type::Type,
    type_expr::{
        conditional::Conditional,
        mapped::Mapped,
        node_signature::{
            CyclicReferenceError, NodeSignature, port_types::PortTypes, type_parameters::TypeParameters,
            validate_type_parameters,
        },
        subtyping::SupertypeResult,
    },
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    fmt::Debug,
    hash::Hash,
};

mod type_ref;
pub use type_ref::*;

#[cfg(feature = "json-schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "tsify")]
use tsify::Tsify;

mod constructor_params;
pub use constructor_params::ConstructorParams;

pub mod candidate_collection;
pub mod conditional;
pub mod conversions;
pub mod index;
pub mod intersections;
pub mod keyof;
pub mod mapped;
pub mod node_signature;
pub mod normalization;
pub mod rigid;
pub mod subtyping;
pub mod to_type_expr;
pub mod traversal;

pub use conversions::HasScopePortals;
pub use rigid::{OperandRef, RigidRef, RigidTypeExpr};
pub use to_type_expr::ToTypeExpr;

/// Type expression—the core type representation in nodety.
///
/// Can represent unions, intersections, conditional types, type variables, keyof, index access,
/// node signatures (function-like types), port types, and more. Generic over [`Type`].
///
/// [`PartialEq`], [`Eq`] and [`Hash`] are structural: `A | B` is not equal to `B | A`.
/// [`Eq`] and [`Hash`] are available when `T: Eq + Hash`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        rename_all_fields = "camelCase",
        tag = "type",
        content = "data",
        bound(
            serialize = "T: Serialize, T::Operator: Serialize, R: Serialize",
            deserialize = "T: Deserialize<'de>, T::Operator: Deserialize<'de>, R: Deserialize<'de>"
        )
    )
)]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(bound = "T: JsonSchema, T::Operator: JsonSchema, R: JsonSchema"))]
#[cfg_attr(feature = "tsify", derive(Tsify))]
#[derive(Default)]
pub enum TypeExpr<T: Type, R: TypeRef = ParamRef> {
    // An atomic "leaf" type.
    Type(T),

    /// Constructors can represent types like `Map<K, V>` and records. The
    /// intersection of two constructors A and B has all parameters of A and B.
    /// Those present in both A and B will be the intersection of both.
    ///
    /// See also the [Type] trait documentation for more information on constructors.
    Constructor {
        inner: T,
        /// Type arguments / record fields. Iterates in insertion order; equality ignores order.
        parameters: ConstructorParams<T, R>,
    },

    /// Custom defined operator.
    ///
    /// See also the [Type] trait documentation for more details about operators.
    /// And the [SIUnit](crate::demo_type::SIUnit) type for a reference implementation with operators.
    Operation {
        a: Box<TypeExpr<T, R>>,
        #[cfg_attr(feature = "tsify", tsify(type = "OperatorOf<T>"))]
        operator: T::Operator,
        b: Box<TypeExpr<T, R>>,
    },

    NodeSignature(Box<NodeSignature<T, R>>),

    /// A parameter list (a, b, ...c)
    PortTypes(Box<PortTypes<T, R>>),

    /// A type that is either left or right
    Union(Box<TypeExpr<T, R>>, Box<TypeExpr<T, R>>),

    /// Describes the key type of the expression.
    KeyOf(Box<TypeExpr<T, R>>),

    /// Determines the type that `expr` returns when indexed with the type `index`.
    Index {
        expr: Box<TypeExpr<T, R>>,
        index: Box<TypeExpr<T, R>>,
    },

    /// A type that is both A & B.
    Intersection(Box<TypeExpr<T, R>>, Box<TypeExpr<T, R>>),

    /// Represents the following: `t_test` extends `t_test_bound` ? `t_then` : `t_else`
    /// Besides the infer keyword, works almost exactly like conditional types in typescript.
    /// Checkout [this doc](https://www.typescriptlang.org/docs/handbook/2/conditional-types.html) for a good guide on the ts conditionals.
    Conditional(Box<Conditional<T, R>>),

    /// A type `X` with `lower ⊆ X ⊆ upper`, written `lower..upper` or `=X` when both are `X`.
    ///
    /// Meant for record fields in type parameter bounds: a node that writes `lower` into a field
    /// and reads `upper` from it requires `{field: lower..upper}`. As a parent in subtyping it
    /// accepts a child `B` iff `lower ⊆ B ⊆ upper`. Everywhere else it behaves like `upper`.
    Bounded {
        lower: Box<TypeExpr<T, R>>,
        upper: Box<TypeExpr<T, R>>,
    },
    /// `{[K in keyof source]: value}`: the fields of `source`, each mapped to `value`.
    /// See [Mapped].
    Mapped(Box<Mapped<T, R>>),

    /// The universal supertype encompassing all types — and the bane of every linter.
    #[default]
    Any,

    /// The Never type. Also known as the bottom type.
    /// All types are supertypes of never.
    Never,

    /// A reference to something outside of this expression.
    ///
    /// What can be referenced is decided by `R`:
    /// - [NoRef] - nothing. This variant is uninhabited and can never be constructed.
    /// - [ParamRef] - a type parameter.
    /// - [ScopedTypeRef] - a type parameter, or a sub expression living in a foreign scope.
    Ref(R),
}

/// A [TypeExpr] that may reference type parameters and jump between scopes.
/// Not needed for most consumer use cases.
pub type ScopedTypeExpr<T> = TypeExpr<T, ScopedTypeRef<T>>;

/// A [TypeExpr] that may reference type parameters but never jumps between scopes.
pub type ParameterizedTypeExpr<T> = TypeExpr<T, ParamRef>;

/// A [TypeExpr] that provably references nothing outside of itself.
pub type ConcreteTypeExpr<T> = TypeExpr<T, NoRef>;

impl<T: Type, R: TypeRef> From<NodeSignature<T, R>> for TypeExpr<T, R> {
    fn from(node_signature: NodeSignature<T, R>) -> Self {
        TypeExpr::NodeSignature(Box::new(node_signature))
    }
}

impl<T: Type, R: TypeRef> From<PortTypes<T, R>> for TypeExpr<T, R> {
    fn from(port_types: PortTypes<T, R>) -> Self {
        TypeExpr::PortTypes(Box::new(port_types))
    }
}

impl<T: Type, R: TypeRef> From<Conditional<T, R>> for TypeExpr<T, R> {
    fn from(conditional: Conditional<T, R>) -> Self {
        TypeExpr::Conditional(Box::new(conditional))
    }
}

impl<T: Type, R: TypeRef> From<Mapped<T, R>> for TypeExpr<T, R> {
    fn from(mapped: Mapped<T, R>) -> Self {
        TypeExpr::Mapped(Box::new(mapped))
    }
}

impl<T: Type, R: TypeRef> From<T> for TypeExpr<T, R> {
    fn from(t: T) -> Self {
        TypeExpr::Type(t)
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "type", content = "var"))]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(feature = "tsify", derive(Tsify))]
pub enum TypeExprValidationError {
    UnknownVar(LocalParamID),
    CyclicReference,
}

impl<T: Type, R: ParamTypeRef> TypeExpr<T, R> {
    /// Builds a reference to the type parameter `param_id` that participates in inference.
    pub fn param(param_id: impl Into<LocalParamID>) -> Self {
        Self::Ref(R::from_param(ParamRef::inferring(param_id)))
    }

    /// Builds a reference to a type parameter.
    ///
    /// If `infer` is false, this expression will not be used to collect candidates for the
    /// parameter. In the notation this is written as `!T`.
    pub fn param_with_infer(param_id: impl Into<LocalParamID>, infer: bool) -> Self {
        Self::Ref(R::from_param(ParamRef::new(param_id, infer)))
    }
}

impl<T: Type, R: TypeRef> TypeExpr<T, R> {
    /// If `self` is a reference to a type parameter, returns it.
    pub fn as_param(&self) -> Option<&ParamRef> {
        match self {
            Self::Ref(r) => r.as_param_ref(),
            _ => None,
        }
    }

    pub fn is_bounded(&self) -> bool {
        matches!(self, Self::Bounded { .. })
    }

    pub fn union_with(self, other: Self) -> Self {
        TypeExpr::Union(Box::new(self), Box::new(other))
    }

    pub fn intersection_with(self, other: Self) -> Self {
        TypeExpr::Intersection(Box::new(self), Box::new(other))
    }

    /// `lower..upper`: a type that is a supertype of `lower` and a subtype of `upper`.
    pub fn bounded(lower: Self, upper: Self) -> Self {
        TypeExpr::Bounded { lower: Box::new(lower), upper: Box::new(upper) }
    }

    /// `=t`: exactly `t`, neither narrower nor wider.
    pub fn invariant(t: Self) -> Self {
        Self::bounded(t.clone(), t)
    }

    /// Creates a union from a list of types, in their order.
    /// If the list of types is empty, returns [TypeExpr::Never].
    ///
    /// The union is a balanced tree, so that walking the arms of a large one doesn't overflow the stack.
    pub fn from_unions(unions: impl IntoIterator<Item = Self>) -> Self {
        fn balanced<T: Type, R: TypeRef>(
            arms: &mut impl Iterator<Item = TypeExpr<T, R>>,
            len: usize,
        ) -> TypeExpr<T, R> {
            if len == 1 {
                return arms.next().expect("there are `len` arms");
            }
            let a = balanced(arms, len.div_ceil(2));
            a.union_with(balanced(arms, len / 2))
        }
        let arms: Vec<Self> = unions.into_iter().collect();
        if arms.is_empty() {
            return TypeExpr::Never;
        }
        let len = arms.len();
        balanced(&mut arms.into_iter(), len)
    }

    /// Creates an intersection type from at least one type.
    /// If only one type is given, returns that type.
    pub fn from_intersections(first: Self, following: Vec<Self>) -> Self {
        let mut current = first;
        for exp in following {
            current = TypeExpr::Intersection(Box::new(current), Box::new(exp));
        }
        current
    }
}

impl<T: Type + Eq + Hash, R: TypeRef + Eq + Hash> TypeExpr<T, R> {
    /// Like [from_unions](Self::from_unions), but keeps only the first of equal types.
    ///
    /// Equal is meant structurally: a type that is itself a union counts as one, not as its arms.
    pub fn from_unions_deduped(unions: impl IntoIterator<Item = Self>) -> Self {
        let arms: Vec<Self> = unions.into_iter().collect();
        let mut seen = HashSet::new();
        let is_first: Vec<bool> = arms.iter().map(|arm| seen.insert(arm)).collect();
        Self::from_unions(arms.into_iter().zip(is_first).filter_map(|(arm, is_first)| is_first.then_some(arm)))
    }
}

impl<T: Type> ScopedTypeExpr<T> {
    /// Wraps `expr` so that it gets read in `scope` instead of the surrounding scope.
    pub fn scope_portal(expr: ScopedTypeExpr<T>, scope: ScopePointer<T>) -> Self {
        Self::Ref(ScopedTypeRef::scoped_expr(expr, scope))
    }
}

/// Functions that work with any [TypeExpr] whose references can be resolved against a scope.
impl<T: Type, R: AsScopedRef<T>> TypeExpr<T, R> {
    /// Returns the parameters of the TypeExpr if it has any.
    /// Currently only NodeSignatures have type parameters
    #[allow(clippy::type_complexity)]
    pub fn extract_generic_parameters<'a>(
        &'a self,
    ) -> (Cow<'a, Self>, Option<&'a BTreeMap<LocalParamID, TypeParameter<T, R>>>) {
        match self {
            Self::NodeSignature(sig) if !sig.parameters.is_empty() => (
                Cow::Owned(TypeExpr::NodeSignature(Box::new(NodeSignature {
                    parameters: TypeParameters::default(),
                    ..*sig.clone()
                }))),
                Some(&*sig.parameters),
            ),
            _ => (Cow::Borrowed(self), None),
        }
    }

    /// # Returns
    /// `None` if self references an uninferred type parameter that prevents detecting never.
    /// `Some(true)` if self is and wil always be never.
    /// `Some(false)` if self is and will never be never.
    pub fn is_never(&self, scope: &ScopePointer<T>) -> Option<bool> {
        match self {
            Self::Type(_) => Some(false),
            Self::Union(a, b) => Some(a.is_never(scope)? && b.is_never(scope)?),
            Self::Intersection(a, b) => {
                if a.is_never(scope).unwrap_or(false) || b.is_never(scope).unwrap_or(false) {
                    return Some(true);
                }
                let (intersection, scope) = TypeExpr::intersection(a, b, scope, scope)?;
                intersection.is_never(&scope)
            }
            // Unknown as long as the operands aren't fully resolved. A rigid parameter is its bound.
            Self::Operation { a, b, operator } => {
                let a = a.normalize_concrete_widened(scope)?;
                let b = b.normalize_concrete_widened(scope)?;
                T::operation(&a, operator, &b).is_never(scope)
            }
            Self::NodeSignature(_) => Some(false),
            Self::PortTypes(_) => Some(false),
            Self::Constructor { .. } => Some(false),
            Self::KeyOf(expr) => {
                let (key, key_scope) = expr.keyof(scope)?;
                key.is_never(&key_scope)
            }
            Self::Conditional(conditional) => conditional.distribute(scope)?.is_never(scope),
            Self::Bounded { upper, .. } => upper.is_never(scope),
            Self::Mapped(mapped) => mapped.evaluate(scope)?.is_never(scope),
            Self::Ref(r) => match r.view() {
                ScopedRefView::Param(ParamRef { param_id, .. }) => {
                    let (registered, param_scope) = scope.lookup(param_id)?;
                    if let Some((inferred, inferred_scope)) = registered.inferred() {
                        return inferred.is_never(&inferred_scope);
                    }
                    let (boundary, boundary_scope) = registered.get_boundary(param_scope);
                    if boundary.is_never(&boundary_scope).unwrap_or(false) {
                        return Some(true);
                    }
                    // A rigid parameter is never inferred, so whether it is `Never` doesn't change any more.
                    registered.is_rigid().then_some(false)
                }
                ScopedRefView::ScopedExpr { expr, scope } => expr.is_never(scope),
            },
            // is_never(scope) is okay here because the result of index() must be in the same scope as expr.
            Self::Index { expr, index } => {
                let (index_type, index_scope) = expr.index(index, scope, scope)?;
                index_type.is_never(&index_scope)
            }

            Self::Any => Some(false),
            Self::Never => Some(true),
        }
    }

    /// # Returns
    /// `None` if self references an uninferred type parameter that prevents detecting any.
    /// `Some(true)` if self is and will always be any.
    /// `Some(false)` if self is not and will never be any.
    pub fn is_any(&self, scope: &ScopePointer<T>) -> Option<bool> {
        match self {
            Self::Type(_) => Some(false),
            Self::Union(a, b) => Some(a.is_any(scope)? || b.is_any(scope)?),
            Self::Intersection(a, b) => {
                if a.is_any(scope).unwrap_or(false) && b.is_any(scope).unwrap_or(false) {
                    return Some(true);
                }
                let (intersection, scope) = TypeExpr::intersection(a, b, scope, scope)?;
                intersection.is_any(&scope)
            }
            // Unknown as long as the operands aren't fully resolved. An operation over rigid parameters is no `Any`.
            Self::Operation { a, b, operator } => {
                if self.rigid_parent_form(scope).is_some() {
                    return Some(false);
                }
                let a = a.normalize_concrete(scope)?;
                let b = b.normalize_concrete(scope)?;
                T::operation(&a, operator, &b).is_any(scope)
            }
            Self::NodeSignature(_) => Some(false),
            Self::PortTypes(_) => Some(false),
            Self::Constructor { .. } => Some(false),
            Self::KeyOf(expr) => {
                let (key, key_scope) = expr.keyof(scope)?;
                key.is_any(&key_scope)
            }

            Self::Conditional(conditional) => conditional.distribute(scope)?.is_any(scope),
            Self::Bounded { upper, .. } => upper.is_any(scope),
            Self::Mapped(mapped) => mapped.evaluate(scope)?.is_any(scope),

            Self::Ref(r) => match r.view() {
                ScopedRefView::Param(ParamRef { param_id, .. }) => {
                    let (registered, _) = scope.lookup(param_id)?;
                    if registered.is_rigid() {
                        return Some(false);
                    }
                    let (inferred, inferred_scope) = registered.inferred()?;
                    inferred.is_any(&inferred_scope)
                }
                ScopedRefView::ScopedExpr { expr, scope } => expr.is_any(scope),
            },

            // is_never(scope) is okay here because the result
            // of index() must be in the same scope as expr.
            Self::Index { expr, index } => {
                let (index_type, index_scope) = expr.index(index, scope, scope)?;
                index_type.is_any(&index_scope)
            }
            Self::Any => Some(true),
            Self::Never => Some(false),
        }
    }

    /// Builds an uninferred child scope for `self` with all parameters of `self` if it has any.
    /// # Returns
    /// - `self` without parameters. Removing the parameters is necessary when performing
    ///   inference because if they don't get removed here, they could get inferred again later.
    /// - the uninferred scope for `self`
    pub fn build_uninferred_child_scope<'a>(&'a self, scope: &ScopePointer<T>) -> (Cow<'a, Self>, ScopePointer<T>) {
        let (without_params, params) = self.extract_generic_parameters();
        let Some(params) = params else {
            return (without_params, ScopePointer::clone(scope));
        };
        let mut child_scope = Scope::new_child(scope);
        for (ident, param) in params {
            child_scope.define(*ident, param.clone().into_scoped());
        }
        (without_params, ScopePointer::new(child_scope))
    }

    /// If `self` has parameters, they will be attempted to be inferred from `source`.
    /// # Returns
    /// - `self` without parameters. Removing the parameters is necessary when performing
    ///   inference because if they don't get removed here, they could get inferred again later.
    /// - the inferred scope for `self`
    pub fn build_inferred_child_scope<'a, R2: AsScopedRef<T>>(
        &'a self,
        source: &TypeExpr<T, R2>,
        own_scope: &ScopePointer<T>,
        source_scope: &ScopePointer<T>,
    ) -> (Cow<'a, Self>, ScopePointer<T>) {
        let (self_without_params, own_params) = self.extract_generic_parameters();
        let Some(own_params) = own_params else {
            return (self_without_params, ScopePointer::clone(own_scope));
        };

        let mut to_infer = HashSet::new();

        let mut own_scope = Scope::new_child(own_scope);
        for (ident, param) in own_params {
            own_scope.define(*ident, param.clone().into_scoped());
        }
        let own_scope = ScopePointer::new(own_scope);
        for ident in own_params.keys() {
            to_infer.insert(GlobalParameterId { scope: ScopePointer::clone(&own_scope), local_id: *ident });
        }

        let flows = vec![Flow {
            source: source.clone().into_scoped(),
            target: self_without_params.as_ref().clone().into_scoped(),
            source_scope: ScopePointer::clone(source_scope),
            target_scope: ScopePointer::clone(&own_scope),
        }];
        let config = InferenceConfig {
            restrictions: Some(to_infer),
            steps: vec![
                // Infer candidates must be false here because if it is not than type
                // parameters in source might get inferred to type parameters in self
                // during candidate collection. When that happens the cycle detection
                // will prevent the variable in own_scope from ever getting inferred.
                InferenceStep {
                    direction: InferenceDirection::Forward,
                    allow_uninferred: false,
                    infer_candidates: false,
                    // These have to get ignored here
                    ignore_excluded: true,
                },
                InferenceStep {
                    direction: InferenceDirection::Forward,
                    allow_uninferred: true,
                    infer_candidates: false,
                    ignore_excluded: true,
                },
            ],
            respect_variance: false,
            ..Default::default()
        };
        infer(flows, &config);
        (self_without_params, own_scope)
    }

    /// # Returns
    /// `true` if `self` is and will always be never.
    /// `false` if `self` is either not never but could turn into never when more params get inferred.
    pub fn is_never_forever(&self, scope: &ScopePointer<T>) -> bool {
        self.is_never(scope).unwrap_or(false)
    }

    /// # Returns
    /// `true` if `self` is and will always be any.
    /// `false` if `self` is either not any but could turn into any when more params get inferred.
    pub fn is_any_forever(&self, scope: &ScopePointer<T>) -> bool {
        self.is_any(scope).unwrap_or(false)
    }
}

impl<T: Type> ScopedTypeExpr<T> {
    pub fn validate(&self, scope: &ScopePointer<T>) -> Result<(), TypeExprValidationError> {
        let mut res = Ok(());
        self.traverse(
            scope,
            &mut |expr, scope, _is_tl_union| {
                if let Some(ParamRef { param_id, .. }) = expr.as_param()
                    && scope.lookup(param_id).is_none()
                {
                    res = Err(TypeExprValidationError::UnknownVar(*param_id));
                }
                // Validate the parameters of every NodeSignature encountered in the
                // tree, not just `self`'s. Without this, a cyclic param like
                // `<T extends T>` on an inner NodeSignature would slip through and
                // make `infer`/`normalize` recurse forever via the TypeParameter arms.
                if let (_, Some(own_params)) = expr.extract_generic_parameters()
                    && let Err(CyclicReferenceError) = validate_type_parameters(own_params)
                {
                    res = Err(TypeExprValidationError::CyclicReference);
                }
            },
            true,
        );

        res
    }

    /// Collects all referenced type parameters that reference a parameter outside of self.
    /// Params that reference variables defined somewhere inside self are not included.
    pub fn collect_references_type_params(&self) -> HashSet<LocalParamID> {
        let mut params = HashSet::new();

        self.traverse(
            &ScopePointer::new_root(),
            &mut |expr, scope, _is_tl_union| {
                let Some(ParamRef { param_id, .. }) = expr.as_param() else {
                    return;
                };
                if scope.lookup(param_id).is_none() {
                    params.insert(*param_id);
                }
            },
            false,
        );

        params
    }

    pub fn contains_type_param(&self) -> bool {
        let mut contains_generic = false;
        let dummy_scope = ScopePointer::new_root();
        self.traverse(
            &dummy_scope,
            &mut |expr, _dummy_scope, _is_tl_union| {
                contains_generic |= expr.as_param().is_some();
            },
            false,
        );

        contains_generic
    }

    /// Tests if the expression references a type parameter that points outside of the expression itself.
    /// # Examples
    /// `<T>(T) -> ()` => returns false because T is defined within the expression
    /// `T & {}` => returns true because T is defined outside of the expression
    pub fn references_external_type_param(&self) -> bool {
        let mut contains_generic = false;
        let dummy_scope = ScopePointer::new_root();
        self.traverse(
            &dummy_scope,
            &mut |expr, scope, _is_tl_union| {
                let Some(ParamRef { param_id, .. }) = expr.as_param() else {
                    return;
                };
                if scope.lookup(param_id).is_none() {
                    contains_generic = true;
                } else {
                    // If look up succeeds, the parameter must have been defined within self.
                }
            },
            false,
        );

        contains_generic
    }

    pub fn contains_specific_type_param(&self, needle: &LocalParamID) -> bool {
        let mut contains = false;
        let dummy_scope = ScopePointer::new_root();
        self.traverse(
            &dummy_scope,
            &mut |expr, _dummy_scope, _is_tl_union| {
                let Some(ParamRef { param_id, .. }) = expr.as_param() else {
                    return;
                };
                if param_id == needle {
                    contains = true;
                }
            },
            false,
        );

        contains
    }

    pub fn contains_uninferred(&self, scope: &ScopePointer<T>) -> bool {
        let mut contains_uninferred = false;
        self.visit_referenced_params(scope, &mut |id| {
            contains_uninferred |=
                id.is_none_or(|id| id.scope.lookup(&id.local_id).is_none_or(|(var, _)| var.is_uninferred()));
        });
        contains_uninferred
    }

    /// Tests if the expression references the needle anywhere in its structure, also through the inferred types of
    /// the parameters it references (see [Self::referenced_params]).
    /// # Parameters
    /// - `scope`: The scope of self
    /// - `needle`: The parameter to look for
    pub fn references(&self, needle: &HashSet<GlobalParameterId<T>>, scope: &ScopePointer<T>) -> bool {
        self.referenced_params(scope).iter().any(|id| needle.contains(id))
    }

    /// Most type expressions can't widen. They only get narrower when parameters get inferred.
    ///
    /// The only exception to this are conditional types. When the test or test bound gets inferred, that
    /// might lead to the other branch to take effect which could widen the type.
    ///
    /// # Returns
    /// true if `self` contains a conditional whose t_test or t_test_bound references uninferred parameters.
    pub fn could_widen(&self, scope: &ScopePointer<T>) -> bool {
        let mut could_widen = false;
        self.traverse(
            scope,
            &mut |type_expr, scope, _is_top_level_union| {
                let TypeExpr::Conditional(conditional) = type_expr else {
                    return;
                };
                if conditional.t_test.contains_uninferred(scope) || conditional.t_test_bound.contains_uninferred(scope)
                {
                    could_widen = true;
                }
            },
            true,
        );
        could_widen
    }

    /// If the root expression does not have any parameters, returns a borrowed
    /// reference to self. Otherwise, returns an owned copy of self with all
    /// parameters removed (only one level).
    pub fn without_params<'a>(&'a self) -> Cow<'a, Self> {
        match self {
            Self::NodeSignature(sig) if !sig.parameters.is_empty() => {
                Cow::Owned(Self::NodeSignature(Box::new(NodeSignature {
                    parameters: TypeParameters::default(),
                    ..*sig.clone()
                })))
            }
            expr => Cow::Borrowed(expr),
        }
    }

    /// # Returns
    /// - `Some(Cow::Borrowed(port_types))` if `self` is already a `PortTypes` expression.
    /// - `Some(Cow::Owned(port_types))` if `self` is not a `PortTypes` expression but can be normalized to one.
    /// - `None` if `self` is not a `PortTypes` expression and cannot be normalized to one.
    pub fn get_port_types(&self, scope: &ScopePointer<T>) -> Option<Cow<'_, PortTypes<T, ScopedTypeRef<T>>>> {
        match self {
            Self::PortTypes(port_types) => Some(Cow::Borrowed(port_types.as_ref())),
            other => match other.normalize(scope) {
                Self::PortTypes(port_types) => Some(Cow::Owned(port_types.as_ref().clone())),
                _ => None,
            },
        }
    }
}
