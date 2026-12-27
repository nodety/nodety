use crate::{
    Type, TypeExpr,
    scope::{GlobalParameterId, LocalParamID, Scope, ScopePointer},
    type_expr::{ParamRef, ScopedTypeRef, TypeRef, subtyping::SupertypeResult},
};
use std::{borrow::Cow, collections::HashSet};

impl<T: Type, R: TypeRef> TypeExpr<T, R> {
    /// Traverses this expression for all "top level" unions.
    /// All non union expressions are considered leafs that are given to walker but not walked any further.
    pub fn traverse_union_non_context_sensitive<'a>(&'a self, walker: &mut impl FnMut(&'a Self)) {
        match self {
            Self::Union(a, b) => {
                a.traverse_union_non_context_sensitive(walker);
                b.traverse_union_non_context_sensitive(walker);
            }
            _ => walker(self),
        }
    }
}

/// What [TypeExpr::visit_referenced_params] follows from a parameter to further ones.
#[derive(Clone, Copy)]
pub(crate) enum Follow {
    /// Its inferred type.
    Inferred,
    /// Its inferred type, or its bound if it has none: all that is read to evaluate a type.
    Bounds,
}

// Traversal functions cannot be generic over R because the visitor functions have to always accept
// ScopedTypeExprs for walking inferred types.
impl<T: Type> TypeExpr<T, ScopedTypeRef<T>> {
    /// Calls walker for all types that are a "top level" union in self. Check out TypeExpr::traverse_mut for more infos
    /// Always visits
    pub fn traverse_union_mut(
        &mut self,
        scope: &ScopePointer<T>,
        walker: &mut impl FnMut(&mut Self, &ScopePointer<T>),
    ) {
        self.traverse_mut(
            scope,
            &mut |type_expr, scope, is_top_level_union| {
                if is_top_level_union {
                    walker(type_expr, scope);
                }
            },
            true,
        );
    }

    /// Calls walker for all types that are a "top level" union in self. Check out (TypeExpr::traverse_mut)[Self::traverse_mut] for more details.
    /// Always visits at least one type expr.
    pub fn traverse_union(&self, scope: &ScopePointer<T>, walker: &mut impl FnMut(&Self, &ScopePointer<T>)) {
        self.traverse(
            scope,
            &mut |type_expr, scope, is_top_level_union| {
                if !is_top_level_union {
                    return;
                }
                if let Some(param) = type_expr.as_param()
                    && scope.is_inferred(&param.param_id)
                {
                    // If the param is inferred, self.traverse will look it up and call this walker again.
                    return;
                }
                walker(type_expr, scope);
            },
            true,
        );
    }

    /// Calls `visit` for every reference to a type parameter as `self` is written, with whether the parameter is
    /// defined outside of `self`. References to the key of a mapped type are left out.
    ///
    /// Evaluates nothing, so it needs no scope and also ends if parameters are bound by themselves.
    ///
    /// Not [Self::traverse_mut] on a clone, which would be shorter: it runs all through inference, which then takes 6 to
    /// 10 % longer.
    pub(crate) fn visit_written_params(&self, visit: &mut impl FnMut(&ParamRef, bool)) {
        self.visit_params_defined_by(&mut Vec::new(), &ScopePointer::new_root(), visit);
    }

    /// `defined` are the parameters defined around `self` within `scope`, innermost last.
    fn visit_params_defined_by(
        &self,
        defined: &mut Vec<(LocalParamID, Definition)>,
        scope: &ScopePointer<T>,
        visit: &mut impl FnMut(&ParamRef, bool),
    ) {
        let outer = defined.len();
        match self {
            Self::Type(_) | Self::Any | Self::Never => (),
            Self::Ref(ScopedTypeRef::Param(param)) => {
                match defined.iter().rev().find(|(id, _)| *id == param.param_id) {
                    Some((_, Definition::MappedKey)) => (),
                    Some((_, Definition::Parameter)) => visit(param, false),
                    None => visit(param, scope.lookup(&param.param_id).is_none()),
                }
            }
            Self::Ref(ScopedTypeRef::ScopedExpr { expr, scope }) => {
                expr.visit_params_defined_by(&mut Vec::new(), scope, visit);
            }
            Self::KeyOf(expr) => expr.visit_params_defined_by(defined, scope, visit),
            Self::Operation { a, b, .. }
            | Self::Index { expr: a, index: b }
            | Self::Union(a, b)
            | Self::Intersection(a, b)
            | Self::Bounded { lower: a, upper: b } => {
                a.visit_params_defined_by(defined, scope, visit);
                b.visit_params_defined_by(defined, scope, visit);
            }
            Self::Constructor { parameters, .. } => {
                parameters.values().for_each(|p| p.visit_params_defined_by(defined, scope, visit));
            }
            Self::PortTypes(ports) => ports.iter().for_each(|p| p.visit_params_defined_by(defined, scope, visit)),
            Self::NodeSignature(sig) => {
                defined.extend(sig.parameters.keys().map(|id| (*id, Definition::Parameter)));
                [&sig.inputs, &sig.outputs, &sig.effects, &sig.handles]
                    .into_iter()
                    .chain(sig.parameters.values().flat_map(|param| param.bound.iter().chain(&param.default)))
                    .for_each(|t| t.visit_params_defined_by(defined, scope, visit));
            }
            Self::Conditional(conditional) => {
                [&conditional.t_test, &conditional.t_test_bound, &conditional.t_then, &conditional.t_else]
                    .into_iter()
                    .for_each(|t| t.visit_params_defined_by(defined, scope, visit));
            }
            Self::Mapped(mapped) => {
                mapped.source.visit_params_defined_by(defined, scope, visit);
                defined.push((mapped.key_param, Definition::MappedKey));
                mapped.value.visit_params_defined_by(defined, scope, visit);
            }
        }
        defined.truncate(outer);
    }

    /// The type parameters `self` references, directly or through the inferred types of the parameters it
    /// references, each once. Parameters that can't be looked up are left out.
    pub fn referenced_params(&self, scope: &ScopePointer<T>) -> Vec<GlobalParameterId<T>> {
        let mut referenced = Vec::new();
        self.visit_referenced_params(scope, Follow::Inferred, &mut |id| referenced.extend(id.cloned()));
        referenced
    }

    /// Calls `visit` for every type parameter `self` references, directly or through the inferred types of the
    /// parameters it references, with `None` for each reference that can't be looked up. With [Follow::Bounds] also
    /// through the bounds of the uninferred ones.
    ///
    /// The parameters a signature within `self` defines, like `P` in `<P>(P) -> (P)`, and the keys of mapped types are
    /// left out: they belong to the type and never get inferred.
    ///
    /// Each parameter is visited and each inferred type walked once, so nested inferred types
    /// (`T2 = {a: T1, b: T1}`, `T3 = {a: T2, b: T2}`, ...) take linear instead of exponential time.
    pub(crate) fn visit_referenced_params(
        &self,
        scope: &ScopePointer<T>,
        follow: Follow,
        visit: &mut impl FnMut(Option<&GlobalParameterId<T>>),
    ) {
        let mut visited = HashSet::new();
        // The scopes of the signatures and mapped types within the walked types.
        let mut inner_scopes = HashSet::new();
        let mut pending = vec![(self.clone(), ScopePointer::clone(scope))];
        while let Some((mut expr, expr_scope)) = pending.pop() {
            // `traverse_mut` doesn't follow inferred types, so that each one gets walked only once here.
            expr.traverse_mut(
                &expr_scope,
                &mut |expr, traversal_scope, _is_tl_union| {
                    // Like `traverse`, walk a mapped type as what it evaluates to. But not in search of a cycle: evaluating
                    // it reads the whole source, also what the result leaves out.
                    if matches!(follow, Follow::Inferred)
                        && let Self::Mapped(mapped) = expr
                        && let Some(evaluated) = mapped.evaluate(traversal_scope)
                    {
                        *expr = evaluated;
                    }
                    let mut read_in_inner_scope = |t: &mut Self, scope: &ScopePointer<T>| {
                        *t = TypeExpr::scope_portal(std::mem::take(t), ScopePointer::clone(scope));
                        inner_scopes.insert(ScopePointer::clone(scope));
                    };
                    match expr {
                        Self::Mapped(mapped) => {
                            let scope = mapped.value_scope(traversal_scope, None);
                            read_in_inner_scope(&mut mapped.value, &scope);
                        }
                        Self::NodeSignature(sig) if !sig.parameters.is_empty() => {
                            let mut scope = Scope::new_child(traversal_scope);
                            for (ident, param) in &sig.parameters {
                                scope.define(*ident, param.clone());
                            }
                            let scope = ScopePointer::new(scope);
                            [&mut sig.inputs, &mut sig.outputs, &mut sig.effects, &mut sig.handles]
                                .into_iter()
                                .chain(
                                    sig.parameters.values_mut().flat_map(|p| p.bound.iter_mut().chain(&mut p.default)),
                                )
                                .for_each(|t| read_in_inner_scope(t, &scope));
                        }
                        _ => (),
                    }
                    let Some(param) = expr.as_param() else { return };
                    let Some(param_scope) = traversal_scope.lookup_scope(&param.param_id) else {
                        visit(None);
                        return;
                    };
                    if inner_scopes.contains(&param_scope) {
                        return;
                    }
                    let id = GlobalParameterId { scope: param_scope, local_id: param.param_id };
                    if !visited.insert(id.clone()) {
                        return;
                    }
                    pending.extend(match follow {
                        Follow::Inferred => id.scope.lookup_inferred(&id.local_id),
                        Follow::Bounds => {
                            id.scope.lookup_bound(&id.local_id).map(|(bound, scope)| (bound.into_owned(), scope))
                        }
                    });
                    visit(Some(&id));
                },
                false,
            );
        }
    }

    /// Mutable version of `traverse` with the exception, that the inferred
    /// types of type parameters don't get visited because they are immutable.
    /// # Walker
    /// (type_expr, scope, is_top_level_union) -> ()
    /// # Unions
    /// is_top_level_union is true if the type_expr itself is not a union but a type that
    /// is part of the started types union (One type is always a union).
    ///
    /// for T | null | keyof T
    /// - T | null | keyof T: false
    /// - T: true
    /// - null: true
    /// - keyof T: true
    /// - T: false
    pub fn traverse_mut(
        &mut self,
        scope: &ScopePointer<T>,
        walker: &mut impl FnMut(&mut Self, &ScopePointer<T>, bool),
        is_top_level_union: bool,
    ) {
        let self_is_union = matches!(self, Self::Union(_, _));
        walker(self, scope, if self_is_union { false } else { is_top_level_union });

        let scope = self.uninferred_child_scope(scope);

        match self {
            Self::Operation { a, b, .. } => {
                a.traverse_mut(&scope, walker, false);
                b.traverse_mut(&scope, walker, false);
            }

            Self::Index { expr, index } => {
                expr.traverse_mut(&scope, walker, false);
                index.traverse_mut(&scope, walker, false);
            }

            Self::KeyOf(expr) => expr.traverse_mut(&scope, walker, false),

            Self::Union(a, b) => {
                a.traverse_mut(&scope, walker, is_top_level_union);
                b.traverse_mut(&scope, walker, is_top_level_union);
            }

            Self::Intersection(a, b) => {
                a.traverse_mut(&scope, walker, false);
                b.traverse_mut(&scope, walker, false);
            }

            Self::Bounded { lower, upper } => {
                lower.traverse_mut(&scope, walker, false);
                upper.traverse_mut(&scope, walker, false);
            }

            Self::Type(_) => (),

            // Type variables are immutable!
            Self::Ref(ScopedTypeRef::Param(_)) => (),

            Self::Ref(ScopedTypeRef::ScopedExpr { expr, scope: portal }) => expr.traverse_mut(portal, walker, false),

            Self::Constructor { parameters, .. } => {
                parameters.values_mut().for_each(|p| p.traverse_mut(&scope, walker, false))
            }

            Self::NodeSignature(sig) => {
                sig.inputs.traverse_mut(&scope, walker, false);
                sig.outputs.traverse_mut(&scope, walker, false);
                sig.effects.traverse_mut(&scope, walker, false);
                sig.handles.traverse_mut(&scope, walker, false);
                sig.parameters
                    .values_mut()
                    .flat_map(|param| param.bound.iter_mut().chain(param.default.iter_mut()))
                    .for_each(|t| t.traverse_mut(&scope, walker, false));
            }

            Self::PortTypes(pt) => {
                pt.iter_mut().for_each(|t| t.traverse_mut(&scope, walker, false));
            }

            Self::Conditional(conditional) => {
                conditional.t_test.traverse_mut(&scope, walker, false);
                conditional.t_test_bound.traverse_mut(&scope, walker, false);
                conditional.t_then.traverse_mut(&scope, walker, false);
                conditional.t_else.traverse_mut(&scope, walker, false);
            }

            Self::Mapped(mapped) => {
                let value_scope = mapped.value_scope(&scope, None);
                mapped.source.traverse_mut(&scope, walker, false);
                mapped.value.traverse_mut(&value_scope, walker, false);
            }

            Self::Any => (),
            Self::Never => (),
        }
    }

    pub fn traverse(
        &self,
        scope: &ScopePointer<T>,
        walker: &mut impl FnMut(&Self, &ScopePointer<T>, bool),
        is_top_level_union: bool,
    ) {
        let self_is_union = matches!(self, Self::Union(_, _));
        walker(self, scope, if self_is_union { false } else { is_top_level_union });

        let scope = self.uninferred_child_scope(scope);

        match self {
            Self::Operation { a, b, .. } => {
                a.traverse(&scope, walker, false);
                b.traverse(&scope, walker, false);
            }

            Self::Index { expr, index } => {
                expr.traverse(&scope, walker, false);
                index.traverse(&scope, walker, false);
            }

            Self::KeyOf(expr) => expr.traverse(&scope, walker, false),

            Self::Union(a, b) => {
                a.traverse(&scope, walker, is_top_level_union);
                b.traverse(&scope, walker, is_top_level_union);
            }

            Self::Intersection(a, b) => {
                a.traverse(&scope, walker, false);
                b.traverse(&scope, walker, false);
            }

            Self::Bounded { lower, upper } => {
                lower.traverse(&scope, walker, false);
                upper.traverse(&scope, walker, false);
            }

            Self::Type(_) => (),

            Self::Ref(ScopedTypeRef::Param(param)) => {
                let Some(inferred) = scope.lookup_inferred_ref(&param.param_id) else {
                    return;
                };
                let (inferred, inferred_scope) = &*inferred;
                inferred.traverse(inferred_scope, walker, is_top_level_union);
            }

            Self::Ref(ScopedTypeRef::ScopedExpr { expr, scope: portal }) => expr.traverse(portal, walker, false),

            Self::Constructor { parameters, .. } => parameters.values().for_each(|p| p.traverse(&scope, walker, false)),

            Self::NodeSignature(sig) => {
                sig.inputs.traverse(&scope, walker, false);
                sig.outputs.traverse(&scope, walker, false);
                sig.effects.traverse(&scope, walker, false);
                sig.handles.traverse(&scope, walker, false);
                sig.parameters
                    .values()
                    .flat_map(|param| param.bound.iter().chain(param.default.iter()))
                    .for_each(|t| t.traverse(&scope, walker, false));
            }

            Self::PortTypes(pt) => {
                pt.iter().for_each(|t| t.traverse(&scope, walker, false));
            }

            Self::Conditional(conditional) => {
                conditional.t_test.traverse(&scope, walker, false);
                conditional.t_test_bound.traverse(&scope, walker, false);
                conditional.t_then.traverse(&scope, walker, false);
                conditional.t_else.traverse(&scope, walker, false);
            }

            // Like inferred parameters, a mapped type whose source is known is visited as what it stands for.
            // Otherwise its key parameter would count as uninferred.
            Self::Mapped(mapped) => match mapped.evaluate(&scope) {
                Some(evaluated) => evaluated.traverse(&scope, walker, is_top_level_union),
                None => {
                    mapped.source.traverse(&scope, walker, false);
                    mapped.value.traverse(&mapped.value_scope(&scope, None), walker, false);
                }
            },

            Self::Any => (),
            Self::Never => (),
        }
    }

    /// Used for candidate search.
    /// if infer_other is true, `self` will be used to infer parameters in `other`.
    /// `variance` is the direction of the flow between `self` and `other`, see [Variance].
    pub(crate) fn traverse_parallel(
        &self,
        other: &Self,
        own_scope: &ScopePointer<T>,
        other_scope: &ScopePointer<T>,
        infer_other: bool,
        variance: Variance,
        walker: &mut impl FnMut(
            &Self,            // own_type
            &Self,            // other_type
            &ScopePointer<T>, // current own scope
            &ScopePointer<T>, // current other scope (potentially inferred from `self`)
            Variance,         // of the current position, see [Variance]
        ),
    ) {
        walker(self, other, own_scope, other_scope, variance);

        let (own, own_scope) = self.build_uninferred_child_scope(own_scope);
        let (other, other_scope) = if infer_other {
            other.build_inferred_child_scope(own.as_ref(), other_scope, &own_scope, variance.flip())
        } else {
            other.build_uninferred_child_scope(other_scope)
        };

        match (own.as_ref(), other.as_ref()) {
            // What an operation computes to has no parameters that could get a candidate. First, so that it isn't computed for
            // each arm of a union.
            (Self::Operation { .. }, _) => (),

            // Unions first so that during candidate collection type type type params get visited by all union variants before being looked up.
            (own @ Self::Union(_, _), other) => {
                let mut own_arms = Vec::new();
                own.traverse_union_non_context_sensitive(&mut |arm| own_arms.push(arm));
                let (generic, concrete): (Vec<&Self>, Vec<&Self>) =
                    own_arms.into_iter().partition(|arm| arm.contains_type_param());
                // In `P | C`, the arms of `other` that `C` already covers are no candidates for `P`: `'a' | Unit`
                // against `O | Unit` gives `O = 'a'`. `C` itself has no parameter that could get a candidate.
                let uncovered = other.without_arms_covered_by(&concrete, &own_scope, &other_scope);
                for arm in generic {
                    arm.traverse_parallel(&uncovered, &own_scope, &other_scope, infer_other, variance, walker);
                }
            }

            // An uninferred parameter takes the union as a whole, `walker` got it above. Each arm and each union nested in
            // it would only be another candidate to compare with all the others.
            (own, Self::Union(_, _)) if own.is_uninferred_param(&own_scope) => (),

            (own, Self::Union(other_a, other_b)) => {
                own.traverse_parallel(other_a, &own_scope, &other_scope, infer_other, variance, walker);
                own.traverse_parallel(other_b, &own_scope, &other_scope, infer_other, variance, walker);
            }

            (Self::Bounded { lower, upper }, other) => {
                lower.traverse_parallel(other, &own_scope, &other_scope, infer_other, variance, walker);
                upper.traverse_parallel(other, &own_scope, &other_scope, infer_other, variance, walker);
            }

            (own, Self::Bounded { upper, .. }) => {
                own.traverse_parallel(upper, &own_scope, &other_scope, infer_other, variance, walker);
            }

            (own, Self::Operation { a, b, operator }) => {
                let (Some(a_normalized), Some(b_normalized)) =
                    (a.normalize_concrete(&other_scope), b.normalize_concrete(&other_scope))
                else {
                    return;
                };
                own.traverse_parallel(
                    &T::operation(&a_normalized, operator, &b_normalized).into(),
                    &own_scope,
                    &other_scope,
                    infer_other,
                    variance,
                    walker,
                );
            }

            (Self::Ref(own_ref), other) => match own_ref {
                ScopedTypeRef::Param(param) => {
                    let Some(inferred) = own_scope.lookup_inferred_ref(&param.param_id) else {
                        return;
                    };
                    let (own_inferred, own_inferred_scope) = &*inferred;
                    own_inferred.traverse_parallel(
                        other,
                        own_inferred_scope,
                        &other_scope,
                        infer_other,
                        variance,
                        walker,
                    );
                }
                ScopedTypeRef::ScopedExpr { expr, scope } => {
                    expr.traverse_parallel(other, scope, &other_scope, infer_other, variance, walker)
                }
            },
            (own, Self::Ref(other_ref)) => match other_ref {
                ScopedTypeRef::Param(param) => {
                    let Some(inferred) = other_scope.lookup_inferred_ref(&param.param_id) else {
                        return;
                    };
                    let (other_inferred, other_inferred_scope) = &*inferred;
                    own.traverse_parallel(
                        other_inferred,
                        &own_scope,
                        other_inferred_scope,
                        infer_other,
                        variance,
                        walker,
                    );
                }
                ScopedTypeRef::ScopedExpr { expr, scope } => {
                    own.traverse_parallel(expr, &own_scope, scope, infer_other, variance, walker)
                }
            },

            (Self::KeyOf(own_expr), other) => {
                let Some((keyof, keyof_scope)) = own_expr.keyof(&own_scope) else {
                    return;
                };
                keyof.traverse_parallel(other, &keyof_scope, &other_scope, infer_other, variance, walker);
            }

            (own, Self::KeyOf(other_expr)) => {
                let Some((keyof, keyof_scope)) = other_expr.keyof(&other_scope) else {
                    return;
                };
                own.traverse_parallel(&keyof, &own_scope, &keyof_scope, infer_other, variance, walker);
            }

            (Self::Intersection(own_a, own_b), other) => {
                if let Some((own_intersection, own_intersection_scope)) =
                    Self::intersection(own_a, own_b, &own_scope, &own_scope)
                {
                    own_intersection.traverse_parallel(
                        other,
                        &own_intersection_scope,
                        &other_scope,
                        infer_other,
                        variance,
                        walker,
                    );
                }
            }

            (own, Self::Intersection(other_a, other_b)) => {
                if let Some((other_intersection, other_intersection_scope)) =
                    Self::intersection(other_a, other_b, &other_scope, &other_scope)
                {
                    own.traverse_parallel(
                        &other_intersection,
                        &own_scope,
                        &other_intersection_scope,
                        infer_other,
                        variance,
                        walker,
                    );
                }
            }

            (Self::Type(_), Self::Type(_)) => (),

            (
                Self::Constructor { parameters: own_params, inner: own_inner },
                Self::Constructor { parameters: other_params, inner: other_inner },
            ) => {
                if !own_inner.supertype_of(other_inner) {
                    return;
                }
                // A parameter that rules `other` out, like the key of `Dq<'dns', R>` against `Dq<'dnf', X>`: none of the
                // other parameters is a candidate then. Which of the two has to be the supertype depends on the
                // direction of the flow at this position.
                let rules_out = |(key, own_param): &(String, Self)| {
                    other_params.get(key).is_some_and(|other_param| {
                        !own_param.contains_type_param()
                            && matches!(
                                match variance {
                                    Variance::Covariant => {
                                        own_param.supertype_of(other_param, &own_scope, &other_scope)
                                    }
                                    Variance::Contravariant => {
                                        other_param.supertype_of(own_param, &other_scope, &own_scope)
                                    }
                                },
                                SupertypeResult::Unrelated(_)
                            )
                    })
                };
                if own_params.iter().any(rules_out) {
                    return;
                }
                // Traverse over all common params
                for (key, own_param) in own_params {
                    if let Some(other_param) = other_params.get(key) {
                        own_param.traverse_parallel(
                            other_param,
                            &own_scope,
                            &other_scope,
                            infer_other,
                            variance,
                            walker,
                        );
                    }
                }
            }

            (Self::NodeSignature(own_signature), Self::NodeSignature(other_signature)) => {
                own_signature.inputs.traverse_parallel(
                    &other_signature.inputs,
                    &own_scope,
                    &other_scope,
                    infer_other,
                    variance.flip(),
                    walker,
                );
                own_signature.outputs.traverse_parallel(
                    &other_signature.outputs,
                    &own_scope,
                    &other_scope,
                    infer_other,
                    variance,
                    walker,
                );
                own_signature.effects.traverse_parallel(
                    &other_signature.effects,
                    &own_scope,
                    &other_scope,
                    infer_other,
                    variance,
                    walker,
                );
                // What to do with type parameters?
            }

            (Self::PortTypes(own_ports), Self::PortTypes(other_ports)) => {
                let max_arg_count = own_ports.ports.len().max(other_ports.ports.len()) + 1;
                // Each port index (ports+varg) that is present in both is visited at least once.
                let mut i = 0;
                while let (Some(own_port), Some(other_port)) =
                    (own_ports.get_port_type(i), other_ports.get_port_type(i))
                {
                    own_port.traverse_parallel(other_port, &own_scope, &other_scope, infer_other, variance, walker);
                    i += 1;
                    if i >= max_arg_count {
                        break; // In case both have variadic ports.
                    }
                }
            }

            (Self::Index { expr, index }, other) => {
                let Some((own_idx, own_idx_scope)) = expr.index(index, &own_scope, &own_scope) else {
                    return;
                };
                own_idx.traverse_parallel(other, &own_idx_scope, &other_scope, infer_other, variance, walker)
            }
            (own, Self::Index { expr, index }) => {
                let Some((other_idx, other_idx_scope)) = expr.index(index, &other_scope, &other_scope) else {
                    return;
                };
                own.traverse_parallel(&other_idx, &own_scope, &other_idx_scope, infer_other, variance, walker)
            }

            (Self::Conditional(own_conditional), other) => {
                let Some(distributed) = own_conditional.distribute(&own_scope) else {
                    return;
                };
                distributed.traverse_parallel(other, &own_scope, &other_scope, infer_other, variance, walker)
            }
            (own, Self::Conditional(other_conditional)) => {
                let Some(distributed) = other_conditional.distribute(&other_scope) else {
                    return;
                };
                own.traverse_parallel(&distributed, &own_scope, &other_scope, infer_other, variance, walker)
            }

            (Self::Mapped(own_mapped), other) => match own_mapped.evaluate(&own_scope) {
                Some(evaluated) => {
                    evaluated.traverse_parallel(other, &own_scope, &other_scope, infer_other, variance, walker)
                }
                // The keys of the source are the keys of `other`. If the mapped values don't depend on the source,
                // nothing else is known about it, so `other` is the best guess for the source.
                None => {
                    if let Some(source_param) = own_mapped.source.as_param()
                        && !own_mapped.value.contains_specific_type_param(&source_param.param_id)
                    {
                        own_mapped.source.traverse_parallel(
                            other,
                            &own_scope,
                            &other_scope,
                            infer_other,
                            variance,
                            walker,
                        );
                    }
                }
            },
            (own, Self::Mapped(other_mapped)) => {
                let Some(evaluated) = other_mapped.evaluate(&other_scope) else {
                    return;
                };
                own.traverse_parallel(&evaluated, &own_scope, &other_scope, infer_other, variance, walker)
            }

            (Self::Any | Self::Never, _) => (),
            (_, Self::Any | Self::Never) => (),
            (_, Self::PortTypes(_)) => (),
            (Self::PortTypes(_), _) => (),
            (Self::Constructor { .. }, Self::Type(_)) => (),
            (Self::Type(_), Self::Constructor { .. }) => (),
            (Self::Type(_), Self::NodeSignature(_)) => (),
            (Self::Constructor { .. }, Self::NodeSignature(_)) => (),
            (Self::NodeSignature(_), Self::Type(_)) => (),
            (Self::NodeSignature(_), Self::Constructor { .. }) => (),
        }
    }
}

impl<T: Type> TypeExpr<T, ScopedTypeRef<T>> {
    /// `self` without the top level union arms that one of `covering` (in `covering_scope`) is a supertype of. `Never`
    /// if all of them are covered.
    fn without_arms_covered_by<'a>(
        &'a self,
        covering: &[&Self],
        covering_scope: &ScopePointer<T>,
        scope: &ScopePointer<T>,
    ) -> Cow<'a, Self> {
        if covering.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut arms = Vec::new();
        let mut covered_any = false;
        self.traverse_union(scope, &mut |arm, arm_scope| {
            // As a child, an operation is the concrete type it computes to. Computed here once for all of `covering`.
            let computed = match arm {
                Self::Operation { .. } => arm.rigid_form(arm_scope).and_then(|form| form.try_into_concrete().ok()),
                _ => None,
            };
            let child = computed.map_or(Cow::Borrowed(arm), |computed| Cow::Owned(computed.into_scoped()));
            if covering.iter().any(|cover| cover.is_supertype_of(&*child, covering_scope, arm_scope)) {
                covered_any = true;
            } else {
                arms.push(TypeExpr::scope_portal(arm.clone(), ScopePointer::clone(arm_scope)));
            }
        });
        if !covered_any {
            return Cow::Borrowed(self);
        }
        Cow::Owned(TypeExpr::from_unions(arms))
    }

    /// `self` with every type parameter replaced by its declared bound in `scope` (or `Any` if it has none): the shape
    /// it matches whatever the parameters get inferred to. The parameters inside a bound are replaced by `Any`.
    /// References that don't infer (`!T`) stay: their parameter gets inferred elsewhere, and the shape is that type.
    pub(crate) fn with_params_as_bounds(mut self, scope: &ScopePointer<T>) -> Self {
        let root = ScopePointer::new_root();
        self.traverse_mut(
            &root,
            &mut |expr, _, _| {
                if let Some(param) = expr.as_param().filter(|param| param.infer) {
                    let bound = scope.lookup(&param.param_id).and_then(|(var, _)| var.parameter().bound.clone());
                    *expr = bound.map_or(TypeExpr::Any, Self::with_params_as_any);
                }
            },
            false,
        );
        self
    }

    /// `self` with every type parameter replaced by `Any`: the shape it matches whatever the parameters are.
    pub(crate) fn with_params_as_any(mut self) -> Self {
        let scope = ScopePointer::new_root();
        self.traverse_mut(
            &scope,
            &mut |expr, _, _| {
                if expr.as_param().is_some() {
                    *expr = TypeExpr::Any;
                }
            },
            false,
        );
        self
    }
}

/// What defines a type parameter within an expression.
enum Definition {
    Parameter,
    MappedKey,
}

/// The direction of the flow at a position of a type that collects candidates from another type. It turns around in
/// the inputs of a node signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Variance {
    /// The other type flows into the collecting one, which has to be its supertype: a candidate bounds its parameter
    /// from below.
    Covariant,
    /// The collecting type flows into the other one, which has to be its supertype: a candidate bounds its parameter
    /// from above.
    Contravariant,
}

impl Variance {
    pub fn flip(self) -> Self {
        match self {
            Self::Covariant => Self::Contravariant,
            Self::Contravariant => Self::Covariant,
        }
    }
}
