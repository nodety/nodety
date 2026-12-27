use crate::{
    scope::ScopePointer,
    r#type::Type,
    type_expr::{
        AsScopedRef, ErasedScopedTypeRef, NoRef, ParamRef, RigidTypeExpr, ScopedRefView, ScopedTypeExpr, ScopedTypeRef,
        TypeExpr, rigid::WidenedFields, traversal::Variance,
    },
};
use std::{borrow::Cow, fmt::Debug};

#[cfg(feature = "json-schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "tsify")]
use tsify::Tsify;

/// PartialEq and Eq ignore diagnostics.
#[derive(Debug)]
pub enum SupertypeResult<Diagnostics> {
    Supertype,
    /// Definitely no supertype.
    Unrelated(Diagnostics),
    /// Can't be said for sure because of uninferred type variables.
    Unknown,
}

impl PartialEq for SupertypeResult<NoSupertypeDiagnostics> {
    fn eq(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (SupertypeResult::Supertype, SupertypeResult::Supertype)
                | (SupertypeResult::Unrelated(_), SupertypeResult::Unrelated(_))
                | (SupertypeResult::Unknown, SupertypeResult::Unknown)
        )
    }
}

impl Eq for SupertypeResult<NoSupertypeDiagnostics> {}

/// Result compatible version of [SupertypeResult]
/// Used only inside [supertype_of_impl] to enable the try operator.
#[derive(Debug)]
enum NoSupertypeReason<Diagnostics> {
    /// Definitely no supertype.
    Unrelated(Diagnostics),
    /// Can't be said for sure because of uninferred type variables.
    /// @Todo: add the unknown type parameter
    Unknown,
}

impl<D> PartialEq for NoSupertypeReason<D> {
    fn eq(&self, other: &Self) -> bool {
        matches!((self, other), (Self::Unrelated(_), Self::Unrelated(_)) | (Self::Unknown, Self::Unknown))
    }
}

impl<D> SupertypeResult<D> {
    pub fn is_supertype(&self) -> bool {
        matches!(self, SupertypeResult::Supertype)
    }
}

impl<D> From<Result<(), NoSupertypeReason<D>>> for SupertypeResult<D> {
    fn from(result: Result<(), NoSupertypeReason<D>>) -> Self {
        match result {
            Ok(()) => SupertypeResult::Supertype,
            Err(NoSupertypeReason::Unrelated(d)) => SupertypeResult::Unrelated(d),
            Err(NoSupertypeReason::Unknown) => SupertypeResult::Unknown,
        }
    }
}

impl<Diagnostics> NoSupertypeReason<Diagnostics> {
    pub fn map_unrelated(self, mapper: impl FnOnce(Diagnostics) -> Diagnostics) -> Self {
        match self {
            Self::Unrelated(d) => Self::Unrelated(mapper(d)),
            other => other,
        }
    }
}

/// `new`/`add_layer` are generic over the reference kind of `parent`/`child` so that diagnostics
/// can be built directly from whatever kind is being compared, without the hot comparison path in
/// [supertype_of_impl] ever needing to widen either side upfront. Diagnostics keep type parameter
/// references (so they stay printable) but drop scope portals, which makes them serializable.
pub trait SupertypeDiagnostics<T: Type>: Debug {
    fn new<Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
        parent: &TypeExpr<T, Rp>,
        child: &TypeExpr<T, Rc>,
        reason: Option<NoSupertypeLayerReason>,
    ) -> Self;

    fn new_empty() -> Self;

    fn add_layer<Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
        self,
        parent: &TypeExpr<T, Rp>,
        child: &TypeExpr<T, Rc>,
        reason: Option<NoSupertypeLayerReason>,
    ) -> Self;
}

#[derive(Debug)]
pub struct NoSupertypeDiagnostics;

impl<T: Type> SupertypeDiagnostics<T> for NoSupertypeDiagnostics {
    fn new<Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
        _parent: &TypeExpr<T, Rp>,
        _child: &TypeExpr<T, Rc>,
        _reason: Option<NoSupertypeLayerReason>,
    ) -> Self {
        NoSupertypeDiagnostics
    }

    fn new_empty() -> Self {
        Self
    }

    fn add_layer<Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
        self,
        _parent: &TypeExpr<T, Rp>,
        _child: &TypeExpr<T, Rc>,
        _reason: Option<NoSupertypeLayerReason>,
    ) -> Self {
        // Discard data
        self
    }
}

#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(feature = "tsify", derive(Tsify))]
#[derive(Debug, Clone, PartialEq)]
pub enum NoSupertypeLayerReason {
    /// A type parameter failed to be looked up.
    UnknownTypeParam,
    /// NodeSignature: inputs varg/arity mismatch.
    NodeSignatureInputsVarg,
    /// NodeSignature: inputs (contravariant) failed.
    NodeSignatureInputs,
    /// NodeSignature: outputs (covariant) failed.
    NodeSignatureOutputs,
    /// NodeSignature: effects (covariant) failed. The child may have effects the parent doesn't allow.
    NodeSignatureEffects,
    /// PortTypes: child has no varg but parent has.
    PortTypesVarg,
    /// PortTypes: arity mismatch (missing port).
    PortTypesArity,
    /// PortTypes: a port type comparison failed.
    PortTypesPort,
    /// Index access type comparison failed.
    Index,
    /// Constructor: arity mismatch (e.g. parent has params, child has none).
    ConstructorArity,
    /// Constructor: inner type or parameter comparison failed.
    ConstructorParam,
    /// Bounded `L..U`: the child is wider than `U`.
    BoundedUpper,
    /// Bounded `L..U`: the child is narrower than `L`.
    BoundedLower,
}

#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        rename_all = "camelCase",
        bound(
            serialize = "T: Serialize, T::Operator: Serialize, ErasedScopedTypeRef<T>: Serialize",
            deserialize = "T: Deserialize<'de>, T::Operator: Deserialize<'de>, ErasedScopedTypeRef<T>: Deserialize<'de>"
        )
    )
)]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "json-schema",
    schemars(bound = "T: JsonSchema, T::Operator: JsonSchema, ErasedScopedTypeRef<T>: JsonSchema")
)]
#[cfg_attr(feature = "tsify", derive(Tsify))]
#[derive(Debug, Clone, PartialEq)]
pub struct NoSupertypeLayer<T: Type> {
    pub parent: TypeExpr<T, ErasedScopedTypeRef<T>>,
    pub child: TypeExpr<T, ErasedScopedTypeRef<T>>,
    pub reason: Option<NoSupertypeLayerReason>,
}

#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        rename_all = "camelCase",
        bound(
            serialize = "T: Serialize, T::Operator: Serialize, ErasedScopedTypeRef<T>: Serialize",
            deserialize = "T: Deserialize<'de>, T::Operator: Deserialize<'de>, ErasedScopedTypeRef<T>: Deserialize<'de>"
        )
    )
)]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(
    feature = "json-schema",
    schemars(bound = "T: JsonSchema, T::Operator: JsonSchema, ErasedScopedTypeRef<T>: JsonSchema")
)]
#[cfg_attr(feature = "tsify", derive(Tsify))]
#[derive(Debug, Clone, PartialEq)]
pub struct DetailedSupertypeDiagnostics<T: Type> {
    layers: Vec<NoSupertypeLayer<T>>,
}

impl<T: Type> DetailedSupertypeDiagnostics<T> {
    /// Innermost mismatch first.
    pub fn layers(&self) -> &[NoSupertypeLayer<T>] {
        &self.layers
    }
}

impl<T: Type> SupertypeDiagnostics<T> for DetailedSupertypeDiagnostics<T> {
    fn new<Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
        parent: &TypeExpr<T, Rp>,
        child: &TypeExpr<T, Rc>,
        reason: Option<NoSupertypeLayerReason>,
    ) -> Self {
        Self {
            layers: vec![NoSupertypeLayer {
                parent: parent.clone().into_erased_scope_refs(),
                child: child.clone().into_erased_scope_refs(),
                reason,
            }],
        }
    }

    fn new_empty() -> Self {
        Self { layers: vec![] }
    }

    fn add_layer<Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
        mut self,
        parent: &TypeExpr<T, Rp>,
        child: &TypeExpr<T, Rc>,
        reason: Option<NoSupertypeLayerReason>,
    ) -> Self {
        self.layers.push(NoSupertypeLayer {
            parent: parent.clone().into_erased_scope_refs(),
            child: child.clone().into_erased_scope_refs(),
            reason,
        });
        self
    }
}

impl<T: Type, R: AsScopedRef<T>> TypeExpr<T, R> {
    /// More ergonomic wrapper for supertype_of if both the scope and supertype diagnostics are not important.
    ///
    /// Generic over the reference kind of both `self` and `child` independently: only the actual
    /// scope portals encountered while comparing get widened, so comparing two already-scoped
    /// expressions costs nothing extra.
    pub fn supertype_of_naive<R2: AsScopedRef<T>>(
        &self,
        child: &TypeExpr<T, R2>,
    ) -> SupertypeResult<NoSupertypeDiagnostics> {
        let scope = ScopePointer::new_root();
        self.supertype_of_impl::<NoSupertypeDiagnostics, R2>(child, &scope, &scope).into()
    }

    /// Generic over the reference kind of both `self` and `child` independently — see [Self::supertype_of_naive].
    pub fn supertype_of<R2: AsScopedRef<T>>(
        &self,
        child: &TypeExpr<T, R2>,
        parent_scope: &ScopePointer<T>,
        child_scope: &ScopePointer<T>,
    ) -> SupertypeResult<NoSupertypeDiagnostics> {
        self.supertype_of_impl::<NoSupertypeDiagnostics, R2>(child, parent_scope, child_scope).into()
    }

    /// Generic over the reference kind of both `self` and `child` independently — see [Self::supertype_of_naive].
    pub fn supertype_of_detailed<R2: AsScopedRef<T>>(
        &self,
        child: &TypeExpr<T, R2>,
        parent_scope: &ScopePointer<T>,
        child_scope: &ScopePointer<T>,
    ) -> SupertypeResult<DetailedSupertypeDiagnostics<T>> {
        self.supertype_of_impl::<DetailedSupertypeDiagnostics<T>, R2>(child, parent_scope, child_scope).into()
    }

    /// What `self` computes to if it is an intersection, index, `keyof`, conditional or mapped type. Not normalized:
    /// that takes `{a: Unit} & {}` for `{}`.
    fn computed(&self, scope: &ScopePointer<T>) -> Option<(ScopedTypeExpr<T>, ScopePointer<T>)> {
        match self {
            TypeExpr::Intersection(a, b) => TypeExpr::intersection(a, b, scope, scope),
            TypeExpr::Index { expr, index } => expr.index(index, scope, scope),
            TypeExpr::KeyOf(expr) => expr.keyof(scope),
            TypeExpr::Conditional(conditional) => Some((conditional.distribute(scope)?, ScopePointer::clone(scope))),
            TypeExpr::Mapped(mapped) => Some((mapped.evaluate(scope)?, ScopePointer::clone(scope))),
            _ => None,
        }
    }

    /// Determines wether or not other is a supertype of self.
    /// When encountering uninferred arguments on either side, false is returned.
    ///
    /// # Returns
    /// Result because that enables the try operator which comes in handy here.
    /// When [std::ops::Try] is stabilized, [NoSupertypeReason] could get replaced by SupertypeResult.
    fn supertype_of_impl<D: SupertypeDiagnostics<T>, R2: AsScopedRef<T>>(
        &self,
        child: &TypeExpr<T, R2>,
        parent_scope: &ScopePointer<T>,
        child_scope: &ScopePointer<T>,
    ) -> Result<(), NoSupertypeReason<D>> {
        let result = self.supertype_of_evaluated(child, parent_scope, child_scope);
        // The parameters a signature defines are never inferred, so an output like `P['a']` is never known. The signature
        // is a supertype of itself all the same.
        if matches!(result, Err(NoSupertypeReason::Unknown))
            && matches!(self, TypeExpr::NodeSignature(sig) if !sig.parameters.is_empty())
        {
            let parent = self.clone().into_scoped();
            let (child, child_scope) = child.clone().into_scoped().resolve_references(child_scope);
            if parent == child && (*parent_scope == child_scope || !parent.references_external_type_param()) {
                return Ok(());
            }
        }
        result
    }

    /// [Self::supertype_of_impl] going by what the types evaluate to.
    fn supertype_of_evaluated<D: SupertypeDiagnostics<T>, R2: AsScopedRef<T>>(
        &self,
        child: &TypeExpr<T, R2>,
        parent_scope: &ScopePointer<T>,
        child_scope: &ScopePointer<T>,
    ) -> Result<(), NoSupertypeReason<D>> {
        use NoSupertypeReason::*;
        let (parent, parent_scope) = self.build_uninferred_child_scope(parent_scope);
        // Use the parent to infer the child's types, once the parent is resolved to a signature: resolving it later opens
        // its own parameters again, in a scope the child wasn't inferred from.
        let (child, child_scope) = if matches!(parent.as_ref(), TypeExpr::NodeSignature(_)) {
            child.build_inferred_child_scope(parent.as_ref(), child_scope, &parent_scope, Variance::Contravariant)
        } else {
            (Cow::Borrowed(child), ScopePointer::clone(child_scope))
        };

        if let Some(parent_form) = parent.rigid_parent_form(&parent_scope) {
            return rigid_supertype_of::<T, D, R, R2>(&parent_form, parent.as_ref(), child.as_ref(), &child_scope);
        }

        // A rigid child is compared as its bound below, but a union arm or what the parent computes to may be the rigid
        // child itself.
        if child.rigid_parent_form(&child_scope).is_some() {
            let fits =
                |part: &TypeExpr<T, R>| part.supertype_of_impl::<D, R2>(&child, &parent_scope, &child_scope).is_ok();
            if let TypeExpr::Union(parent_a, parent_b) = parent.as_ref()
                && (fits(parent_a) || fits(parent_b))
            {
                return Ok(());
            }
            if let Some((computed, computed_scope)) = parent.computed(&parent_scope) {
                return computed.supertype_of_impl::<D, R2>(&child, &computed_scope, &child_scope);
            }
            // An intersection with a rigid parameter is never computed.
            if let TypeExpr::Intersection(parent_a, parent_b) = parent.as_ref()
                && fits(parent_a)
                && fits(parent_b)
            {
                return Ok(());
            }
        }

        match (parent.as_ref(), child.as_ref()) {
            // A bounded child behaves like its upper bound. First so that a bounded parent compares
            // against it.
            (parent, TypeExpr::Bounded { upper, .. }) => {
                parent.supertype_of_impl::<D, R2>(upper, &parent_scope, &child_scope)
            }

            // Before the special types: `Never` is no child of `Integer..Any`.
            (parent @ TypeExpr::Bounded { lower, upper }, child) => {
                upper.supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope).map_err(|e| {
                    e.map_unrelated(|d| d.add_layer(parent, child, Some(NoSupertypeLayerReason::BoundedUpper)))
                })?;
                child.supertype_of_impl::<D, R>(lower, &child_scope, &parent_scope).map_err(|e| {
                    e.map_unrelated(|d| d.add_layer(parent, child, Some(NoSupertypeLayerReason::BoundedLower)))
                })
            }

            // Special types
            (TypeExpr::Any, _) => Ok(()),
            (parent, TypeExpr::Any) => match parent.is_any(&parent_scope) {
                None => Err(Unknown),
                Some(true) => Ok(()),
                Some(false) => Err(Unrelated(D::new(parent, child.as_ref(), None))),
            },

            (_, TypeExpr::Never) => Ok(()),
            (parent @ TypeExpr::Never, child) => match child.is_never(&child_scope) {
                None => Err(Unknown),
                Some(true) => Ok(()),
                Some(false) => Err(Unrelated(D::new(parent, child, None))),
            },

            // Reference cases must be checked first because type parameters have to
            // get normalized all the way before being able to compare them.
            (parent @ TypeExpr::Ref(parent_ref), child @ TypeExpr::Ref(child_ref)) => {
                match (parent_ref.view(), child_ref.view()) {
                    (ScopedRefView::Param(parent_param), ScopedRefView::Param(child_param)) => {
                        both_params_supertype_of::<T, D, R, R2>(
                            parent,
                            parent_param,
                            child,
                            child_param,
                            &parent_scope,
                            &child_scope,
                        )
                    }
                    (ScopedRefView::Param(parent_param), _) => parent_param_supertype_of::<T, D, R, R2>(
                        parent,
                        parent_param,
                        child,
                        &parent_scope,
                        &child_scope,
                    ),
                    // Through the parent's portal, also for a child parameter: it may be a rigid parameter, a supertype of the
                    // same one, where the bound of the child is not.
                    (ScopedRefView::ScopedExpr { expr, scope }, _) => {
                        expr.supertype_of_impl::<D, R2>(child, scope, &child_scope)
                    }
                }
            }

            (parent @ TypeExpr::Ref(parent_ref), child) => match parent_ref.view() {
                ScopedRefView::Param(parent_param) => {
                    parent_param_supertype_of::<T, D, R, R2>(parent, parent_param, child, &parent_scope, &child_scope)
                }
                ScopedRefView::ScopedExpr { expr, scope } => {
                    expr.supertype_of_impl::<D, R2>(child, scope, &child_scope)
                }
            },

            (parent, child @ TypeExpr::Ref(child_ref)) => match child_ref.view() {
                ScopedRefView::Param(child_param) => {
                    child_param_supertype_of::<T, D, R, R2>(parent, child, child_param, &parent_scope, &child_scope)
                }
                ScopedRefView::ScopedExpr { expr, scope } => {
                    parent.supertype_of_impl::<D, ScopedTypeRef<T>>(expr, &parent_scope, scope)
                }
            },

            // As long as the operands aren't fully resolved, the operation can't be evaluated.
            // An operation over rigid parameters may compute to a concrete type, like `N - N`.
            (parent @ TypeExpr::Operation { .. }, child) => {
                let computed = parent.rigid_form(&parent_scope).and_then(|form| form.try_into_concrete().ok());
                computed.ok_or(Unknown)?.supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope)
            }

            // What the child computes to, like `0` for `N - N`. Otherwise a rigid parameter in it is its bound.
            (parent, child @ TypeExpr::Operation { .. }) => {
                let computed = child.rigid_form(&child_scope).and_then(|form| form.try_into_concrete().ok());
                let computed = computed.or_else(|| child.normalize_concrete_widened(&child_scope)).ok_or(Unknown)?;
                parent.supertype_of_impl::<D, NoRef>(&computed, &parent_scope, &child_scope)
            }

            (TypeExpr::KeyOf(parent_expr), child) => {
                if let Some((keyof, keyof_scope)) = parent_expr.keyof(&parent_scope) {
                    return keyof.supertype_of_impl::<D, R2>(child, &keyof_scope, &child_scope);
                }
                if let TypeExpr::KeyOf(child_expr) = child
                    && !child_expr.as_ref().clone().into_scoped().contains_uninferred(&child_scope)
                    && is_same_type(parent_expr.as_ref(), child_expr.as_ref(), &parent_scope, &child_scope)
                {
                    return Ok(());
                }
                if parent_expr.surely_has_fields(child, &parent_scope, &child_scope) {
                    return Ok(());
                }
                // A structural bound guarantees these keys, but an eventual subtype may
                // have more. Use them only to prove membership, never to reject it or
                // normalize keyof to an exact type during inference.
                let (keys, keys_scope) = parent_expr.keyof_structural_bound(&parent_scope).ok_or(Unknown)?;
                keys.supertype_of_impl::<D, R2>(child, &keys_scope, &child_scope).map_err(|_| Unknown)
            }

            (parent, child @ TypeExpr::KeyOf(child_expr)) => {
                let Some((keyof, keyof_scope)) = child_expr.keyof(&child_scope) else {
                    return computed_over_rigid_supertype_of::<T, D, R, R2>(parent, child, &parent_scope, &child_scope);
                };
                parent.supertype_of_impl::<D, ScopedTypeRef<T>>(&keyof, &parent_scope, &keyof_scope).map_err(|e| {
                    e.map_unrelated(|d| d.add_layer(parent, child, Some(NoSupertypeLayerReason::UnknownTypeParam)))
                })
            }

            // A child that computes to another type, possibly a union, is computed before a union parent splits into
            // its arms: `'a' | 'b'` is a supertype of a child that computes to `'a' | 'b'`, but neither arm alone is.
            (parent, TypeExpr::Intersection(child_a, child_b)) => {
                let Some((intersection, intersection_scope)) =
                    TypeExpr::intersection(child_a, child_b, &child_scope, &child_scope)
                else {
                    return computed_over_rigid_supertype_of::<T, D, R, R2>(
                        parent,
                        child.as_ref(),
                        &parent_scope,
                        &child_scope,
                    );
                };
                parent
                    .supertype_of_impl::<D, ScopedTypeRef<T>>(&intersection, &parent_scope, &intersection_scope)
                    .map_err(|e| e.map_unrelated(|d| d.add_layer(parent, &child, None)))
            }

            (parent, TypeExpr::Conditional(conditional)) => match conditional.distribute(&child_scope) {
                Some(branch) => parent.supertype_of_impl::<D, ScopedTypeRef<T>>(&branch, &parent_scope, &child_scope),
                None => {
                    computed_over_rigid_supertype_of::<T, D, R, R2>(parent, child.as_ref(), &parent_scope, &child_scope)
                }
            },

            (parent, TypeExpr::Mapped(mapped)) => match mapped.evaluate(&child_scope) {
                Some(evaluated) => {
                    parent.supertype_of_impl::<D, ScopedTypeRef<T>>(&evaluated, &parent_scope, &child_scope)
                }
                None => {
                    computed_over_rigid_supertype_of::<T, D, R, R2>(parent, child.as_ref(), &parent_scope, &child_scope)
                }
            },

            (parent, TypeExpr::Index { expr, index }) => {
                let Some((index_type, index_scope)) = expr.index(index, &child_scope, &child_scope) else {
                    return computed_over_rigid_supertype_of::<T, D, R, R2>(
                        parent,
                        child.as_ref(),
                        &parent_scope,
                        &child_scope,
                    );
                };
                parent
                    .supertype_of_impl::<D, ScopedTypeRef<T>>(&index_type, &parent_scope, &index_scope)
                    .map_err(|e| e.map_unrelated(|d| d.add_layer(parent, &child, Some(NoSupertypeLayerReason::Index))))
            }

            // self must be a supertype of both child_a and child_b.
            (parent @ TypeExpr::Union(_, _), TypeExpr::Union(child_a, child_b)) => {
                match (
                    parent.supertype_of_impl::<D, R2>(child_a, &parent_scope, &child_scope),
                    parent.supertype_of_impl::<D, R2>(child_b, &parent_scope, &child_scope),
                ) {
                    (Ok(()), Ok(())) => Ok(()),
                    (_, Err(Unknown)) | (Err(Unknown), _) => Err(Unknown),
                    (Err(Unrelated(e)), _) | (_, Err(Unrelated(e))) => Err(Unrelated(e)),
                }
            }

            // At least one of the parents must be a supertype of child.
            (parent @ TypeExpr::Union(parent_a, parent_b), child) => {
                let Err(reason_a) = parent_a.supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope) else {
                    return Ok(());
                };
                match (reason_a, parent_b.supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope)) {
                    (_, Ok(())) => Ok(()),
                    (Unknown, _) | (_, Err(Unknown)) => Err(Unknown),
                    (Unrelated(e), _) => Err(Unrelated(e.add_layer(parent, child, None))),
                }
            }

            // Parent must be supertype of both a and b.
            (parent, child @ TypeExpr::Union(child_a, child_b)) => {
                match (
                    parent.supertype_of_impl::<D, R2>(child_a, &parent_scope, &child_scope),
                    parent.supertype_of_impl::<D, R2>(child_b, &parent_scope, &child_scope),
                ) {
                    (Ok(()), Ok(())) => Ok(()),
                    (_, Err(Unknown)) | (Err(Unknown), _) => Err(Unknown),
                    (_, Err(Unrelated(e))) | (Err(Unrelated(e)), _) => Err(Unrelated(e.add_layer(parent, child, None))),
                }
            }

            (TypeExpr::Intersection(parent_a, parent_b), child) => {
                let Some((intersection, intersection_scope)) =
                    TypeExpr::intersection(parent_a, parent_b, &parent_scope, &parent_scope)
                else {
                    // With a rigid parameter it is never computed. A subtype of it is one of both sides.
                    if parent.clone().into_owned().into_scoped().contains_uninferred(&parent_scope) {
                        return Err(Unknown);
                    }
                    parent_a.supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope)?;
                    return parent_b.supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope);
                };
                intersection
                    .supertype_of_impl::<D, R2>(child, &intersection_scope, &child_scope)
                    .map_err(|e| e.map_unrelated(|d| d.add_layer(self, child, None)))
            }

            (TypeExpr::Conditional(conditional), child) => conditional
                .distribute(&parent_scope)
                .ok_or(Unknown)?
                .supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope),

            (TypeExpr::Mapped(mapped), child) => mapped
                .evaluate(&parent_scope)
                .ok_or(Unknown)?
                .supertype_of_impl::<D, R2>(child, &parent_scope, &child_scope),

            (parent @ TypeExpr::NodeSignature(parent_sig), child @ TypeExpr::NodeSignature(child_sig)) => {
                // Inputs: parent (interface) with varg cannot be supertype of child (impl) when child
                // has more fixed ports than parent (child requires more args than parent's minimum).
                // Child with fewer or equal fixed ports is allowed (node may receive more inputs than it has).
                if let (TypeExpr::PortTypes(parent_in), TypeExpr::PortTypes(child_in)) =
                    (&parent_sig.inputs, &child_sig.inputs)
                    && parent_in.varg.is_some()
                    && child_in.varg.is_none()
                    && child_in.ports.len() > parent_in.ports.len()
                {
                    return Err(Unrelated(D::new(
                        parent,
                        child,
                        Some(NoSupertypeLayerReason::NodeSignatureInputsVarg),
                    )));
                }

                // contravariant
                child_sig.inputs.supertype_of_impl::<D, R>(&parent_sig.inputs, &child_scope, &parent_scope).map_err(
                    |e| {
                        e.map_unrelated(|d| {
                            d.add_layer(parent, child, Some(NoSupertypeLayerReason::NodeSignatureInputs))
                        })
                    },
                )?;

                // covariant
                parent_sig
                    .outputs
                    .supertype_of_impl::<D, R2>(&child_sig.outputs, &parent_scope, &child_scope)
                    .map_err(|e| {
                        e.map_unrelated(|d| {
                            d.add_layer(parent, child, Some(NoSupertypeLayerReason::NodeSignatureOutputs))
                        })
                    })?;

                // covariant
                parent_sig
                    .effects
                    .supertype_of_impl::<D, R2>(&child_sig.effects, &parent_scope, &child_scope)
                    .map_err(|e| {
                        e.map_unrelated(|d| {
                            d.add_layer(parent, child, Some(NoSupertypeLayerReason::NodeSignatureEffects))
                        })
                    })?;
                Ok(())
            }

            (parent @ TypeExpr::PortTypes(parent_ports), child @ TypeExpr::PortTypes(child_ports)) => {
                if parent_ports.varg.is_some() && child_ports.varg.is_none() {
                    return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::PortTypesVarg))));
                }
                // + 1 to also capture the varg.
                let max_arg_count = parent_ports.ports.len().max(child_ports.ports.len()) + 1;
                for i in 0..max_arg_count {
                    let Some(parent_arg) = parent_ports.get_port_type(i) else {
                        break;
                    };
                    let Some(child_arg) = child_ports.get_port_type(i) else {
                        return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::PortTypesArity))));
                    };
                    parent_arg.supertype_of_impl::<D, R2>(child_arg, &parent_scope, &child_scope).map_err(|e| {
                        e.map_unrelated(|d| d.add_layer(parent, child, Some(NoSupertypeLayerReason::PortTypesPort)))
                    })?;
                }
                Ok(())
            }

            (TypeExpr::Index { expr, index }, child) => {
                let (index_type, index_scope) = expr.index(index, &parent_scope, &parent_scope).ok_or(Unknown)?;
                index_type
                    .supertype_of_impl::<D, R2>(child, &index_scope, &child_scope)
                    .map_err(|e| e.map_unrelated(|d| d.add_layer(self, child, Some(NoSupertypeLayerReason::Index))))
            }

            // Last so that child is not TypeParameter or Union variant.
            (parent @ TypeExpr::Type(inst_parent), child @ TypeExpr::Type(inst_child)) => {
                if inst_parent.supertype_of(inst_child) { Ok(()) } else { Err(Unrelated(D::new(parent, child, None))) }
            }

            (parent @ TypeExpr::Type(inst_parent), child @ TypeExpr::Constructor { inner: inst_child, .. }) => {
                if inst_parent.supertype_of(inst_child) {
                    Ok(())
                } else {
                    Err(Unrelated(D::new(parent, child, None)))
                }
            }
            // Treat a constructor with no args the same as its inner type.
            // Normalization turns a constructor without args into its inner type, so the child lacks every parameter:
            // like a constructor child, it is a subtype if the parent's parameters are all optional.
            (parent @ TypeExpr::Constructor { inner: inst_parent, parameters }, child @ TypeExpr::Type(inst_child)) => {
                if !parameters.values().all(|parameter| parameter.is_optional_in_constructor(&parent_scope)) {
                    return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::ConstructorArity))));
                }
                if inst_parent.supertype_of(inst_child) { Ok(()) } else { Err(Unrelated(D::new(parent, child, None))) }
            }

            (
                parent @ TypeExpr::Constructor { inner: parent_inner, parameters: parent_parameters },
                child @ TypeExpr::Constructor { inner: child_inner, parameters: child_parameters },
            ) => {
                if !parent_inner.supertype_of(child_inner) {
                    return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::ConstructorParam))));
                }
                for (ident, parent_param) in parent_parameters {
                    let Some(child_param) = child_parameters.get(ident) else {
                        if parent_param.is_optional_in_constructor(&parent_scope) {
                            continue;
                        }
                        return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::ConstructorArity))));
                    };
                    parent_param.supertype_of_impl::<D, R2>(child_param, &parent_scope, &child_scope).map_err(|e| {
                        e.map_unrelated(|d| d.add_layer(parent, child, Some(NoSupertypeLayerReason::ConstructorParam)))
                    })?;
                }
                Ok(())
            }

            (TypeExpr::NodeSignature(_), _) | (_, TypeExpr::NodeSignature(_)) => {
                Err(Unrelated(D::new(parent.as_ref(), child.as_ref(), None)))
            }
            (TypeExpr::PortTypes { .. }, _) | (_, TypeExpr::PortTypes { .. }) => {
                Err(Unrelated(D::new(parent.as_ref(), child.as_ref(), None)))
            }
        }
    }
}

impl<T: Type, R: AsScopedRef<T>> TypeExpr<T, R> {
    /// Determines wether or not the type is optional in a constructor.
    ///
    /// That is if it:
    /// - normalizes to either a concrete [Type] that returns true for [Type::optional_in_constructor]
    /// - or to [TypeExpr::Any] while [Type::any_optional_in_constructor] returns true
    /// - or it normalizes to a union with at least one such type.
    ///
    /// Uninferred type parameters are not optional.
    ///
    /// A bounded `L..U` is optional if `L` is: the field may only be missing if its writer accepts that.
    pub fn is_optional_in_constructor(&self, scope: &ScopePointer<T>) -> bool {
        match self {
            TypeExpr::Type(t) => t.optional_in_constructor(),
            TypeExpr::Any => T::any_optional_in_constructor(),
            TypeExpr::Union(a, b) => a.is_optional_in_constructor(scope) || b.is_optional_in_constructor(scope),
            TypeExpr::Bounded { lower, .. } => lower.is_optional_in_constructor(scope),
            // Like its inner type if it has no parameters.
            TypeExpr::Constructor { inner, parameters } => parameters.is_empty() && inner.optional_in_constructor(),
            TypeExpr::NodeSignature(_) | TypeExpr::PortTypes(_) | TypeExpr::Never => false,
            TypeExpr::Ref(r) => match r.view() {
                ScopedRefView::ScopedExpr { expr, scope } => expr.is_optional_in_constructor(scope),
                ScopedRefView::Param(param) => scope
                    .lookup_inferred_ref(&param.param_id)
                    .is_some_and(|(inferred, scope)| inferred.is_optional_in_constructor(scope)),
            },
            // Computed, possibly to a union. What can't be computed yet is not optional.
            _ => match self.normalize(scope) {
                computed @ (TypeExpr::Type(_)
                | TypeExpr::Any
                | TypeExpr::Union(..)
                | TypeExpr::Bounded { .. }
                | TypeExpr::Constructor { .. }
                | TypeExpr::Ref(_)) => computed.is_optional_in_constructor(scope),
                _ => false,
            },
        }
    }
}

impl<T: Type, R: AsScopedRef<T>> TypeExpr<T, R> {
    /// Whether `self` has the fields `keys`, whatever its rigid parameters are. `false` also if that isn't known.
    fn surely_has_fields<R2: AsScopedRef<T>>(
        &self,
        keys: &TypeExpr<T, R2>,
        scope: &ScopePointer<T>,
        keys_scope: &ScopePointer<T>,
    ) -> bool {
        match self {
            TypeExpr::Constructor { .. } => self.keyof(scope).is_some_and(|(own_keys, own_scope)| {
                own_keys.supertype_of(keys, &own_scope, keys_scope).is_supertype()
            }),
            TypeExpr::Union(a, b) => {
                a.surely_has_fields(keys, scope, keys_scope) && b.surely_has_fields(keys, scope, keys_scope)
            }
            TypeExpr::Intersection(a, b) => {
                a.surely_has_fields(keys, scope, keys_scope) || b.surely_has_fields(keys, scope, keys_scope)
            }
            TypeExpr::Mapped(mapped) => mapped.source.surely_has_fields(keys, scope, keys_scope),
            TypeExpr::Ref(r) => match r.view() {
                ScopedRefView::ScopedExpr { expr, scope } => expr.surely_has_fields(keys, scope, keys_scope),
                ScopedRefView::Param(param) => scope.lookup(&param.param_id).is_some_and(|(var, param_scope)| {
                    let (boundary, boundary_scope) = var.get_boundary(param_scope);
                    !var.is_uninferred() && boundary.surely_has_fields(keys, &boundary_scope, keys_scope)
                }),
            },
            _ => false,
        }
    }

    fn keyof_structural_bound(&self, scope: &ScopePointer<T>) -> Option<(ScopedTypeExpr<T>, ScopePointer<T>)> {
        let TypeExpr::Ref(reference) = self else { return None };
        match reference.view() {
            ScopedRefView::ScopedExpr { expr, scope } => expr.keyof_structural_bound(scope),
            ScopedRefView::Param(param) => {
                if let Some((inferred, inferred_scope)) = scope.lookup_inferred_ref(&param.param_id) {
                    return inferred.keyof_structural_bound(inferred_scope);
                }
                let (bound, bound_scope) = scope.lookup_bound(&param.param_id)?;
                match bound.as_ref() {
                    TypeExpr::Constructor { .. } => bound.keyof(&bound_scope),
                    _ => None,
                }
            }
        }
    }
}

impl<T: Type> ScopedTypeExpr<T> {
    /// What `self` stands for if it is a scope portal or an inferred parameter, with the scope to read it in.
    fn resolve_references(mut self, scope: &ScopePointer<T>) -> (Self, ScopePointer<T>) {
        let mut scope = ScopePointer::clone(scope);
        loop {
            (self, scope) = match self {
                TypeExpr::Ref(ScopedTypeRef::ScopedExpr { expr, scope }) => (*expr, scope),
                TypeExpr::Ref(ScopedTypeRef::Param(param)) => match scope.lookup_inferred(&param.param_id) {
                    Some(inferred) => inferred,
                    None => return (self, scope),
                },
                _ => return (self, scope),
            };
        }
    }
}

/// `parent` and `child` both reference a type parameter.
fn both_params_supertype_of<T: Type, D: SupertypeDiagnostics<T>, Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
    parent: &TypeExpr<T, Rp>,
    parent_param: &ParamRef,
    child: &TypeExpr<T, Rc>,
    child_param: &ParamRef,
    parent_scope: &ScopePointer<T>,
    child_scope: &ScopePointer<T>,
) -> Result<(), NoSupertypeReason<D>> {
    use NoSupertypeReason::*;

    // If any of them can't be be looked up fail quietly with unrelated.
    let Some((parent_registered, parent_param_scope)) = parent_scope.lookup(&parent_param.param_id) else {
        return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::UnknownTypeParam))));
    };
    let Some((child_registered, child_param_scope)) = child_scope.lookup(&child_param.param_id) else {
        return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::UnknownTypeParam))));
    };

    if parent_param_scope == child_param_scope && parent_param.param_id == child_param.param_id {
        // both reference the same exact type variable
        return Ok(());
    }

    // Check if the child boundary or inferred type is Never.
    let (child_boundary, child_boundary_scope) = child_registered.get_boundary(child_param_scope);
    if child_boundary.is_never(&child_boundary_scope).unwrap_or(false) {
        return Ok(());
    }

    match (parent_registered.inferred_ref(), child_registered.inferred_ref()) {
        (Some((parent_inferred, parent_inferred_scope)), Some((child_inferred, child_inferred_scope))) => {
            parent_inferred.supertype_of_impl(child_inferred, parent_inferred_scope, child_inferred_scope)
        }
        (Some((parent_inferred, parent_inferred_scope)), None) => {
            let (child_boundary, child_boundary_scope) = child_registered.get_boundary(child_param_scope);
            if parent_inferred
                .supertype_of(child_boundary.as_ref(), parent_inferred_scope, &child_boundary_scope)
                .is_supertype()
            {
                // if the child boundary is not yet inferred it could still be a subtype if its
                // bound falls inside the parent parameter's bound. But if that fails, return
                // Unknown because the result might still change when the child is inferred.
                return Ok(());
            }
            parent_inferred.supertype_of_impl::<D, Rc>(child, parent_inferred_scope, child_scope)
        }
        (None, Some((child_inferred, child_inferred_scope))) => {
            parent.supertype_of_impl::<D, ScopedTypeRef<T>>(child_inferred, parent_scope, child_inferred_scope)
        }
        (None, None) => Err(Unknown),
    }
}

/// Only `parent` references a type parameter.
fn parent_param_supertype_of<T: Type, D: SupertypeDiagnostics<T>, Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
    parent: &TypeExpr<T, Rp>,
    parent_param: &ParamRef,
    child: &TypeExpr<T, Rc>,
    parent_scope: &ScopePointer<T>,
    child_scope: &ScopePointer<T>,
) -> Result<(), NoSupertypeReason<D>> {
    use NoSupertypeReason::*;

    let Some((parent_registered, _parent_param_scope)) = parent_scope.lookup(&parent_param.param_id) else {
        return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::UnknownTypeParam))));
    };
    if let Some((parent_inferred, parent_inferred_scope)) = parent_registered.inferred_ref() {
        parent_inferred
            .supertype_of_impl::<D, Rc>(child, parent_inferred_scope, child_scope)
            .map_err(|e| e.map_unrelated(|d| d.add_layer(parent, child, None)))
    } else {
        Err(Unknown)
    }
}

/// Only `child` references a type parameter.
fn child_param_supertype_of<T: Type, D: SupertypeDiagnostics<T>, Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
    parent: &TypeExpr<T, Rp>,
    child: &TypeExpr<T, Rc>,
    child_param: &ParamRef,
    parent_scope: &ScopePointer<T>,
    child_scope: &ScopePointer<T>,
) -> Result<(), NoSupertypeReason<D>> {
    use NoSupertypeReason::*;

    let Some((child_registered, child_param_scope)) = child_scope.lookup(&child_param.param_id) else {
        return Err(Unrelated(D::new(parent, child, Some(NoSupertypeLayerReason::UnknownTypeParam))));
    };

    // Check if the child boundary or inferred type is Never.
    let (child_boundary, child_boundary_scope) = child_registered.get_boundary(child_param_scope);
    if child_boundary.is_never(&child_boundary_scope).unwrap_or(false) {
        return Ok(());
    }

    if let Some((child_inferred, child_inferred_scope)) = child_registered.inferred_ref() {
        parent
            .supertype_of_impl::<D, ScopedTypeRef<T>>(child_inferred, parent_scope, child_inferred_scope)
            .map_err(|e| e.map_unrelated(|d| d.add_layer(parent, child, None)))
    } else {
        let (child_boundary, child_boundary_scope) = child_registered.get_boundary(child_param_scope);
        let result = parent.supertype_of_impl::<D, ScopedTypeRef<T>>(
            child_boundary.as_ref(),
            parent_scope,
            &child_boundary_scope,
        );
        if child_registered.is_rigid() {
            // A rigid parameter is its bound, so the result is final.
            return result.map_err(|e| e.map_unrelated(|d| d.add_layer(parent, child, None)));
        }
        result.map_err(|_| Unknown)
    }
}

/// `child` can't be computed because of a parameter in it.
///
/// If that is a rigid one, it never can: `child` is a subtype of itself, of the sides of an intersection, and of what
/// it computes to with the bounds of the rigid parameters.
fn computed_over_rigid_supertype_of<T: Type, D: SupertypeDiagnostics<T>, Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
    parent: &TypeExpr<T, Rp>,
    child: &TypeExpr<T, Rc>,
    parent_scope: &ScopePointer<T>,
    child_scope: &ScopePointer<T>,
) -> Result<(), NoSupertypeReason<D>> {
    use NoSupertypeReason::*;

    if child.clone().into_scoped().contains_uninferred(child_scope) {
        return Err(Unknown);
    }
    if is_same_type(parent, child, parent_scope, child_scope) {
        return Ok(());
    }
    // The parent goes first: an arm or what it computes to may be the same type as the child.
    match parent {
        TypeExpr::Union(a, b) => {
            if [a, b].into_iter().any(|arm| arm.supertype_of_impl::<D, Rc>(child, parent_scope, child_scope).is_ok()) {
                return Ok(());
            }
        }
        // Its sides go one by one below.
        TypeExpr::Intersection(..) => (),
        parent => {
            if let Some((computed, computed_scope)) = parent.computed(parent_scope) {
                return computed.supertype_of_impl::<D, Rc>(child, &computed_scope, child_scope);
            }
        }
    }
    let widened: Vec<_> = match child {
        // Also with the parameters in the fields widened, as two fields may have such an intersection again.
        TypeExpr::Intersection(a, b) => [WidenedFields::Keep, WidenedFields::Widen]
            .into_iter()
            .filter_map(|fields| {
                let [a, b] = [a, b].map(|side| side.widen_rigid_parameters(child_scope, fields));
                TypeExpr::intersection(&a, &b, child_scope, child_scope)
            })
            .collect(),
        TypeExpr::Index { expr, index } => {
            let index = index.widen_rigid_parameters(child_scope, WidenedFields::Widen);
            // The bound says nothing about other fields.
            let is_field = expr.surely_has_fields(&index, child_scope, child_scope);
            let expr = expr.widen_rigid_parameters(child_scope, WidenedFields::Keep);
            if is_field { expr.index(&index, child_scope, child_scope) } else { None }.into_iter().collect()
        }
        TypeExpr::Mapped(mapped) => mapped
            .widen_rigid_source(child_scope, WidenedFields::Keep)
            .evaluate(child_scope)
            .map(|widened| (widened, ScopePointer::clone(child_scope)))
            .into_iter()
            .collect(),
        _ => vec![],
    };
    // Both intersections as lists, so that a nested one isn't compared again on every level.
    let child_sides = match child {
        TypeExpr::Intersection(..) => intersection_sides(child, child_scope),
        _ => vec![],
    };
    let parent_sides = intersection_sides(parent, parent_scope);
    for (side, side_scope) in &parent_sides {
        match side {
            // One side of the child alone doesn't tell: `{b: Unit}` takes a side without the field `b`, but not the
            // intersection if another side has it.
            TypeExpr::Constructor { .. }
            | TypeExpr::Type(_)
            | TypeExpr::NodeSignature(_)
            | TypeExpr::PortTypes(_)
            | TypeExpr::Any
            | TypeExpr::Never => (),
            TypeExpr::Ref(_) => {
                if child_sides.iter().any(|(own, scope)| side.supertype_of(own, side_scope, scope).is_supertype()) {
                    continue;
                }
            }
            // Its arms or what it computes to.
            side if parent_sides.len() > 1 => {
                side.supertype_of_impl::<D, Rc>(child, side_scope, child_scope)?;
                continue;
            }
            side => {
                let computes_later = !matches!(side, TypeExpr::Union(..) | TypeExpr::Bounded { .. });
                if computes_later
                    && child_sides.iter().any(|(own, scope)| side.supertype_of(own, side_scope, scope).is_supertype())
                {
                    continue;
                }
            }
        }
        let mut result = Err(Unknown);
        for (widened, widened_scope) in &widened {
            result = side.supertype_of_impl::<D, ScopedTypeRef<T>>(widened, side_scope, widened_scope);
            if result.is_ok() {
                break;
            }
        }
        result.map_err(|e| e.map_unrelated(|d| d.add_layer(side, child, None)))?;
    }
    Ok(())
}

/// Whether both are written the same, with everything known in them computed and each parameter being the same one.
///
/// Being supertypes of each other isn't enough: `{a: Unit}` and `{}` are, but have other keys.
fn is_same_type<T: Type, Ra: AsScopedRef<T>, Rb: AsScopedRef<T>>(
    a: &TypeExpr<T, Ra>,
    b: &TypeExpr<T, Rb>,
    a_scope: &ScopePointer<T>,
    b_scope: &ScopePointer<T>,
) -> bool {
    let (a, a_scope) = a.clone().into_scoped().resolve_computed(a_scope);
    let (b, b_scope) = b.clone().into_scoped().resolve_computed(b_scope);
    let same = |a: &ScopedTypeExpr<T>, b: &ScopedTypeExpr<T>| is_same_type(a, b, &a_scope, &b_scope);
    match (&a, &b) {
        (TypeExpr::Ref(ScopedTypeRef::Param(a)), TypeExpr::Ref(ScopedTypeRef::Param(b))) => {
            let a_scope = a_scope.lookup_scope(&a.param_id);
            a.param_id == b.param_id && a_scope.is_some() && a_scope == b_scope.lookup_scope(&b.param_id)
        }
        (
            TypeExpr::Constructor { inner: a, parameters: a_parameters },
            TypeExpr::Constructor { inner: b, parameters: b_parameters },
        ) => {
            a == b
                && a_parameters.len() == b_parameters.len()
                && a_parameters.iter().all(|(name, a)| b_parameters.get(name).is_some_and(|b| same(a, b)))
        }
        (TypeExpr::Union(a1, a2), TypeExpr::Union(b1, b2))
        | (TypeExpr::Intersection(a1, a2), TypeExpr::Intersection(b1, b2))
        | (TypeExpr::Index { expr: a1, index: a2 }, TypeExpr::Index { expr: b1, index: b2 }) => {
            same(a1, b1) && same(a2, b2)
        }
        (TypeExpr::KeyOf(a), TypeExpr::KeyOf(b)) => same(a, b),
        (TypeExpr::Conditional(a), TypeExpr::Conditional(b)) => {
            same(&a.t_test, &b.t_test)
                && same(&a.t_test_bound, &b.t_test_bound)
                && same(&a.t_then, &b.t_then)
                && same(&a.t_else, &b.t_else)
        }
        (TypeExpr::Mapped(_), TypeExpr::Mapped(_)) if a_scope == b_scope => {
            a.normalize(&a_scope) == b.normalize(&b_scope)
        }
        (a, b) => a == b && (a_scope == b_scope || !a.contains_type_param()),
    }
}

impl<T: Type> ScopedTypeExpr<T> {
    /// What `self` stands for, with the scope to read it in: no scope portal, inferred parameter or type that can be
    /// computed.
    fn resolve_computed(mut self, scope: &ScopePointer<T>) -> (Self, ScopePointer<T>) {
        let mut scope = ScopePointer::clone(scope);
        loop {
            let resolved = match &self {
                TypeExpr::Ref(ScopedTypeRef::ScopedExpr { expr, scope }) => {
                    Some((expr.as_ref().clone(), ScopePointer::clone(scope)))
                }
                TypeExpr::Ref(ScopedTypeRef::Param(param)) => scope.lookup_inferred(&param.param_id),
                computed => computed.computed(&scope),
            };
            match resolved {
                Some(resolved) => (self, scope) = resolved,
                None => return (self, scope),
            }
        }
    }
}

/// The types that `expr` is the intersection of, or `expr` alone if it is no intersection.
fn intersection_sides<T: Type, R: AsScopedRef<T>>(
    expr: &TypeExpr<T, R>,
    scope: &ScopePointer<T>,
) -> Vec<(ScopedTypeExpr<T>, ScopePointer<T>)> {
    let mut sides = Vec::new();
    let mut pending = vec![(expr.clone().into_scoped(), ScopePointer::clone(scope))];
    while let Some((expr, scope)) = pending.pop() {
        match expr {
            TypeExpr::Intersection(a, b) => pending.extend([(*b, ScopePointer::clone(&scope)), (*a, scope)]),
            TypeExpr::Ref(ScopedTypeRef::ScopedExpr { expr, scope }) => pending.push((*expr, scope)),
            TypeExpr::Ref(ScopedTypeRef::Param(param)) => match scope.lookup_inferred(&param.param_id) {
                Some(inferred) => pending.push(inferred),
                None => sides.push((TypeExpr::Ref(ScopedTypeRef::Param(param)), scope)),
            },
            side => sides.push((side, scope)),
        }
    }
    sides
}

/// `parent` has the [rigid_form](TypeExpr::rigid_form) `parent_form`, which references a rigid parameter: it is a
/// supertype only of `Never` and of children with the same form.
fn rigid_supertype_of<T: Type, D: SupertypeDiagnostics<T>, Rp: AsScopedRef<T>, Rc: AsScopedRef<T>>(
    parent_form: &RigidTypeExpr<T>,
    parent: &TypeExpr<T, Rp>,
    child: &TypeExpr<T, Rc>,
    child_scope: &ScopePointer<T>,
) -> Result<(), NoSupertypeReason<D>> {
    use NoSupertypeReason::*;
    match child {
        TypeExpr::Never => return Ok(()),
        TypeExpr::Bounded { upper, .. } => return rigid_supertype_of(parent_form, parent, upper.as_ref(), child_scope),
        TypeExpr::Union(a, b) => {
            return match (
                rigid_supertype_of::<T, D, Rp, Rc>(parent_form, parent, a, child_scope),
                rigid_supertype_of::<T, D, Rp, Rc>(parent_form, parent, b, child_scope),
            ) {
                (Ok(()), Ok(())) => Ok(()),
                (_, Err(Unknown)) | (Err(Unknown), _) => Err(Unknown),
                (_, Err(Unrelated(e))) | (Err(Unrelated(e)), _) => Err(Unrelated(e.add_layer(parent, child, None))),
            };
        }
        TypeExpr::Ref(r) => match r.view() {
            ScopedRefView::ScopedExpr { expr, scope } => return rigid_supertype_of(parent_form, parent, expr, scope),
            ScopedRefView::Param(param) => {
                if let Some((inferred, inferred_scope)) = child_scope.lookup_inferred_ref(&param.param_id) {
                    return rigid_supertype_of(parent_form, parent, inferred, inferred_scope);
                }
            }
        },
        // An intersection with a rigid parameter is a subtype of that parameter.
        TypeExpr::Intersection(..)
            if intersection_sides(child, child_scope)
                .iter()
                .any(|(side, scope)| side.rigid_form(scope).as_ref() == Some(parent_form)) =>
        {
            return Ok(());
        }
        // Computed types that may compute to a union or to an expression over rigid parameters.
        TypeExpr::Intersection(..)
        | TypeExpr::Conditional(_)
        | TypeExpr::Index { .. }
        | TypeExpr::KeyOf(_)
        | TypeExpr::Mapped(_) => {
            let normalized = child.normalize(child_scope);
            if std::mem::discriminant(&normalized) != std::mem::discriminant(&child.clone().into_scoped()) {
                return rigid_supertype_of(parent_form, parent, &normalized, child_scope);
            }
        }
        _ => (),
    }
    match child.rigid_form(child_scope) {
        Some(child_form) if child_form == *parent_form => Ok(()),
        None if child.clone().into_scoped().contains_uninferred(child_scope) => Err(Unknown),
        _ => Err(Unrelated(D::new(parent, child, None))),
    }
}
