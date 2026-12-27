use crate::{
    scope::{LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    r#type::Type,
    type_expr::{AsScopedRef, ParamRef, ScopedTypeExpr, ScopedTypeRef, TypeExpr, TypeRef},
};
use std::{borrow::Cow, collections::BTreeSet};

#[cfg(feature = "json-schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "tsify")]
use tsify::Tsify;

/// Represents the following: `t_test` extends `t_test_bound` ? `t_then` : `t_else`
/// Besides the infer keyword, works almost exactly like conditional types in typescript.
/// Checkout [this doc](https://www.typescriptlang.org/docs/handbook/2/conditional-types.html) for a good guide on the ts conditionals.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        rename_all = "camelCase",
        bound(
            serialize = "T: Serialize, T::Operator: Serialize, R: Serialize",
            deserialize = "T: Deserialize<'de>, T::Operator: Deserialize<'de>, R: Deserialize<'de>"
        )
    )
)]
#[cfg_attr(feature = "json-schema", derive(JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(bound = "T: JsonSchema, T::Operator: JsonSchema, R: JsonSchema"))]
#[cfg_attr(feature = "tsify", derive(Tsify))]
pub struct Conditional<T: Type, R: TypeRef> {
    pub t_test: TypeExpr<T, R>,
    pub t_test_bound: TypeExpr<T, R>,
    pub t_then: TypeExpr<T, R>,
    pub t_else: TypeExpr<T, R>,
    /// @todo
    pub infer: BTreeSet<LocalParamID>,
}

impl<T: Type, R: TypeRef> Conditional<T, R> {
    pub fn try_map_refs<RO: TypeRef, E, F>(self, mut mapper: F) -> Result<Conditional<T, RO>, E>
    where
        F: FnMut(R) -> Result<RO, E>,
    {
        Ok(Conditional {
            t_test: self.t_test.try_map_refs_mut(&mut mapper)?,
            t_test_bound: self.t_test_bound.try_map_refs_mut(&mut mapper)?,
            t_then: self.t_then.try_map_refs_mut(&mut mapper)?,
            t_else: self.t_else.try_map_refs_mut(&mut mapper)?,
            infer: self.infer,
        })
    }

    pub fn map_refs<RO: TypeRef, F>(self, mut mapper: F) -> Conditional<T, RO>
    where
        F: FnMut(R) -> RO,
    {
        self.try_map_refs::<RO, std::convert::Infallible, _>(move |r| Ok(mapper(r))).expect("infallible")
    }
}

impl<T: Type, R: AsScopedRef<T>> Conditional<T, R> {
    /// Widens `self` into the scope aware representation used internally.
    pub fn into_scoped(self) -> Conditional<T, ScopedTypeRef<T>> {
        self.map_refs(|r: R| r.into_scoped_ref())
    }
}

pub struct ConditionalDistribution<'a, T: Type> {
    pub new_t_test: Cow<'a, ScopedTypeExpr<T>>,
    pub new_t_test_scope: ScopePointer<T>,
    pub new_then_else_scope: ScopePointer<T>,
}

impl<'a, T: Type> ConditionalDistribution<'a, T> {
    pub fn into_conditional(self, conditional: &Conditional<T, ScopedTypeRef<T>>) -> Conditional<T, ScopedTypeRef<T>> {
        Conditional {
            // `new_t_test` is only valid in its own scope. Without the portal it would get resolved in the
            // conditional's scope, where a param of the same name can resolve back to the original union.
            t_test: TypeExpr::scope_portal(self.new_t_test.into_owned(), self.new_t_test_scope),
            t_test_bound: conditional.t_test_bound.clone(),
            t_then: TypeExpr::scope_portal(conditional.t_then.clone(), ScopePointer::clone(&self.new_then_else_scope)),
            t_else: TypeExpr::scope_portal(conditional.t_else.clone(), self.new_then_else_scope),
            infer: BTreeSet::new(),
        }
    }
}

impl<T: Type, R: AsScopedRef<T>> Conditional<T, R> {
    /// If the conditional can get distributed, returns a union for all the distributions.
    /// If it can't get distributed, checks if `t_test_bound` ⊒ `t_test` holds and returns the
    /// appropriate branch (or non if the relation is unknown).
    ///
    /// # Returns
    /// None if the conditional can't get distributed and the subtyping between t_test and t_test_bound is not yet known.
    pub fn distribute(&self, scope: &ScopePointer<T>) -> Option<ScopedTypeExpr<T>> {
        use super::SupertypeResult::*;
        let (first_dist, remaining_dist) = self.build_conditional_distributions(scope);
        if remaining_dist.is_empty() {
            return match self.t_test_bound.supertype_of(&self.t_test, scope, scope) {
                Supertype => Some(self.t_then.clone().into_scoped()),
                Unrelated(_) => Some(self.t_else.clone().into_scoped()),
                Unknown => return None,
            };
        }
        let scoped_self = self.clone().into_scoped();
        let mut current = TypeExpr::Conditional(Box::new(first_dist.into_conditional(&scoped_self)));
        for distribution in remaining_dist {
            current = TypeExpr::Union(
                Box::new(current),
                Box::new(TypeExpr::Conditional(Box::new(distribution.into_conditional(&scoped_self)))),
            );
        }
        Some(current)
    }

    /// Always returns at least one distribution.
    pub fn build_conditional_distributions<'a>(
        &self,
        scope: &ScopePointer<T>,
    ) -> (ConditionalDistribution<'a, T>, Vec<ConditionalDistribution<'a, T>>) {
        let mut distributions = vec![];
        let t_test_scoped: ScopedTypeExpr<T> = self.t_test.clone().into_scoped();
        t_test_scoped.visit_evaluated_arms(scope, &mut |union_expr, union_expr_scope| {
            let mut inferred_scope = Scope::new_child(scope);
            let union_expr_scoped = union_expr.clone();
            if let Some(&ParamRef { param_id: param, .. }) = self.t_test.as_param() {
                inferred_scope.define(param, TypeParameter::default());
                let _ = inferred_scope.infer(&param, union_expr_scoped.clone(), ScopePointer::clone(union_expr_scope));
                // println!("inferred {param:?}={union_expr:?}");
                distributions.push(ConditionalDistribution {
                    new_t_test: Cow::Owned(union_expr_scoped),
                    new_t_test_scope: ScopePointer::clone(union_expr_scope),
                    new_then_else_scope: ScopePointer::new(inferred_scope),
                });
            } else {
                distributions.push(ConditionalDistribution {
                    new_t_test: Cow::Owned(union_expr_scoped),
                    new_t_test_scope: ScopePointer::clone(union_expr_scope),
                    new_then_else_scope: ScopePointer::clone(scope),
                });
            };
        });

        (distributions.pop().expect("Unions was expected to be at least one long"), distributions)
    }
}

impl<T: Type> ScopedTypeExpr<T> {
    /// Calls `visit` for every arm of the union `self` evaluates to, or for `self` if it is no union.
    ///
    /// A conditional has to give the same type whether its test is written as a union or computes to one, like
    /// `{a: Integer | Unit}['a']`: normalizing turns the second into the first.
    fn visit_evaluated_arms(&self, scope: &ScopePointer<T>, visit: &mut impl FnMut(&Self, &ScopePointer<T>)) {
        match self {
            TypeExpr::Union(a, b) => {
                a.visit_evaluated_arms(scope, visit);
                b.visit_evaluated_arms(scope, visit);
            }
            TypeExpr::Ref(ScopedTypeRef::ScopedExpr { expr, scope: portal }) => {
                expr.visit_evaluated_arms(portal, visit);
            }
            TypeExpr::Ref(ScopedTypeRef::Param(param)) => match scope.lookup_inferred(&param.param_id) {
                Some((inferred, inferred_scope)) => inferred.visit_evaluated_arms(&inferred_scope, visit),
                None => visit(self, scope),
            },
            TypeExpr::Index { .. }
            | TypeExpr::KeyOf(_)
            | TypeExpr::Intersection(..)
            | TypeExpr::Conditional(_)
            | TypeExpr::Mapped(_)
            | TypeExpr::Operation { .. } => {
                let evaluated = self.normalize(scope);
                if std::mem::discriminant(&evaluated) == std::mem::discriminant(self) {
                    visit(self, scope);
                } else {
                    evaluated.visit_evaluated_arms(scope, visit);
                }
            }
            _ => visit(self, scope),
        }
    }
}

// fn infer_param<T: Type>(
//     t_test: &ScopedTypeExpr<T>,
//     t_test_bound: &ScopedTypeExpr<T>,
//     scope: &ScopePointer<T>, // The scope for source and target
//     param: GlobalParameter<T>,
// ) -> TypeExpr<T, ScopedTypeRef<T>> {
//     source.collect_candidates(source, &param, Variance::Covariant, scope, scope, false)
// }

// #[cfg(test)]
// mod tests {
//     use super::*;

//     #[test]
//     pub fn test_build_conditional_distributions() {
//         let mut scope = Scope::new_root();
//         scope.define(LocalParamID(0), TypeParameter::default());
//         scope.infer(&LocalParamID(0), expr("String|Unit"), ScopePointer::new_root());

//         let scope = ScopePointer::new(scope);
//         let t_test = Box::new(expr("#0"));
//         let distributions = build_conditional_distributions(&t_test, &true, &scope);

//         assert!(distributions.len() == 2);
//         assert_eq!(distributions[0].new_t_test.as_ref().clone(), expr("String"));
//         assert_eq!(distributions[1].new_t_test.as_ref().clone(), expr("Unit"));

//         // Check that in each of the distributions #0 is inferred as the narrowed type.
//         assert_eq!(
//             expr("String"),
//             distributions[0].new_then_else_scope.lookup(&LocalParamID(0)).unwrap().1.inferred.clone().unwrap().0
//         );
//         assert_eq!(
//             expr("Unit"),
//             distributions[1].new_then_else_scope.lookup(&LocalParamID(0)).unwrap().1.inferred.clone().unwrap().0
//         );
//     }
// }
