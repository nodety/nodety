use crate::{
    scope::{ScopePointer, type_parameter::TypeParameter},
    r#type::Type,
    type_expr::{ScopedTypeExpr, ScopedTypeRef, TypeExpr, traversal::Variance},
};

/// A candidate for a type parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate<T: Type> {
    /// The type of the candidate.
    pub t: ScopedTypeExpr<T>,
    /// The scope of the candidate.
    pub scope: ScopePointer<T>,
    /// Which side the candidate bounds its parameter from.
    pub variance: Variance,
}

impl<T: Type> Candidate<T> {
    /// Removes candidates that duplicate a single arm of a top-level union candidate.
    ///
    /// During union traversal, candidate collection emits both the whole union (from the initial
    /// walker call) and each branch separately. Branch-only candidates can survive the uninferred
    /// filter before the whole union becomes concrete; dropping them avoids premature picks.
    ///
    /// # Example:
    /// candidates: `[T | Unit, T, Unit]`
    /// After dedupe: `[T | Unit]`
    pub fn drop_union_branch_duplicates(candidates: &mut Vec<Candidate<T>>) {
        let union_arms: Vec<_> = candidates
            .iter()
            .filter(|candidate| matches!(candidate.t, TypeExpr::Union(_, _)))
            .flat_map(|candidate| collect_union_arms(&candidate.t, &candidate.scope))
            .collect();

        if union_arms.is_empty() {
            return;
        }

        candidates.retain(|candidate| {
            if matches!(candidate.t, TypeExpr::Union(_, _)) {
                return true;
            }
            let normalized = candidate.t.normalize(&candidate.scope);
            !union_arms.iter().any(|arm| arm == &normalized)
        });
    }

    /// Picks the best candidate from the list, respecting bounds.
    /// Candidates flowing into the param are lower bounds and pick the common supertype.
    /// Candidates the param flows into are `upper_bounds` and pick the common subtype.
    /// Returns `None` if the parameter bound is uninferred or no candidate satisfies it.
    pub fn pick_for_param(
        mut candidates: Vec<Candidate<T>>,
        type_param: &TypeParameter<T, ScopedTypeRef<T>>,
        param_scope: &ScopePointer<T>,
        upper_bounds: bool,
    ) -> Option<(ScopedTypeExpr<T>, ScopePointer<T>)> {
        if let Some(bound) = &type_param.bound
            && !bound.is_any(param_scope).unwrap_or(false)
        {
            // If the bound of the parameter is not yet fully inferred than it might narrow in the future.
            // If that happens, the candidates that are now chosen might violate the later bound.
            // To mitigate that, candidates can only be picked for a type param if the bound of the param
            // is guaranteed not to change.
            if bound.contains_uninferred(param_scope) {
                return None;
            }

            // Discard all candidates that are not within the bounds of the parameter.
            // Or that could widen an in the future.
            let fits = |t: &ScopedTypeExpr<T>, scope: &ScopePointer<T>| {
                bound.supertype_of(t, param_scope, scope).is_supertype() && !t.could_widen(scope)
            };
            candidates = candidates
                .into_iter()
                .filter_map(|candidate| {
                    if fits(&candidate.t, &candidate.scope) {
                        return Some(candidate);
                    }
                    if !upper_bounds {
                        return None;
                    }
                    // A parameter that flows into a union can be any part of it, so it is the part within the bound.
                    let mut arms = Vec::new();
                    candidate.t.traverse_union(&candidate.scope, &mut |arm, scope| {
                        if fits(arm, scope) {
                            arms.push(TypeExpr::scope_portal(arm.clone(), ScopePointer::clone(scope)));
                        }
                    });
                    (!arms.is_empty()).then(|| Candidate { t: TypeExpr::from_unions(arms), ..candidate })
                })
                .collect();
        }

        if candidates.is_empty() {
            return None;
        }
        if upper_bounds {
            return Self::pick_meet(candidates);
        }
        if let Some(best_common_supertype) = Self::pick_best(&candidates) {
            return Some((best_common_supertype.t.clone(), best_common_supertype.scope.clone()));
        }
        if let Some(common_supertype) = Self::common_supertype(&candidates)
            && type_param.bound.as_ref().is_none_or(|bound| {
                bound.supertype_of(&common_supertype, param_scope, &ScopePointer::new_root()).is_supertype()
            })
        {
            return Some((common_supertype, ScopePointer::new_root()));
        }
        Some((
            TypeExpr::from_unions(
                candidates
                    .into_iter()
                    .map(|c| TypeExpr::Ref(ScopedTypeRef::ScopedExpr { expr: Box::new(c.t), scope: c.scope })),
            ),
            ScopePointer::new_root(),
        ))
    }

    /// The param must be a subtype of all upper bounds.
    /// Picks the candidate that is a subtype of all others or the intersection of all candidates if it is not never.
    fn pick_meet(candidates: Vec<Candidate<T>>) -> Option<(ScopedTypeExpr<T>, ScopePointer<T>)> {
        let common_subtype = candidates.iter().find(|candidate| {
            candidates
                .iter()
                .all(|other| other.t.supertype_of(&candidate.t, &other.scope, &candidate.scope).is_supertype())
        });
        if let Some(common_subtype) = common_subtype {
            return Some((common_subtype.t.clone(), common_subtype.scope.clone()));
        }
        let mut candidates = candidates.into_iter();
        let first = candidates.next()?;
        let (meet, meet_scope) = candidates.try_fold((first.t, first.scope), |(meet, meet_scope), candidate| {
            TypeExpr::intersection(&meet, &candidate.t, &meet_scope, &candidate.scope)
        })?;
        if meet.is_never(&meet_scope).unwrap_or(true) {
            return None;
        }
        Some((meet, meet_scope))
    }

    /// The [Type::common_supertype] of all candidates, if all of them are plain types and the type system has one.
    fn common_supertype(candidates: &[Candidate<T>]) -> Option<ScopedTypeExpr<T>> {
        let mut types = candidates.iter().map(|candidate| match candidate.t.normalize(&candidate.scope) {
            TypeExpr::Type(t) => Some(t),
            _ => None,
        });
        let first = types.next()??;
        types
            .try_fold(first, |common, t| {
                let t = t?;
                if common.supertype_of(&t) {
                    Some(common)
                } else if t.supertype_of(&common) {
                    Some(t)
                } else {
                    common.common_supertype(&t)
                }
            })
            .map(TypeExpr::Type)
    }

    fn pick_best(candidates: &[Candidate<T>]) -> Option<&Candidate<T>> {
        let mut common_supertypes = Vec::new();
        for (candidate_i, candidate) in candidates.iter().enumerate() {
            let mut supertype_of_all = true;
            for (test_i, test) in candidates.iter().enumerate() {
                if candidate_i == test_i {
                    continue;
                }
                if !candidate.t.supertype_of(&test.t, &candidate.scope, &test.scope).is_supertype() {
                    supertype_of_all = false;
                    break;
                }
            }
            if supertype_of_all {
                common_supertypes.push(candidate);
            }
        }
        // If there are more than one, apply rating
        common_supertypes.sort_by_key(|c| -rate_candidate(c));
        if common_supertypes.is_empty() {
            return None;
        }
        Some(common_supertypes.swap_remove(0))
    }
}

fn collect_union_arms<T: Type>(expr: &ScopedTypeExpr<T>, scope: &ScopePointer<T>) -> Vec<ScopedTypeExpr<T>> {
    match expr {
        TypeExpr::Union(a, b) => {
            let mut arms = collect_union_arms(a, scope);
            arms.extend(collect_union_arms(b, scope));
            arms
        }
        other => vec![other.normalize(scope)],
    }
}

fn rate_candidate<T: Type>(candidate: &Candidate<T>) -> i8 {
    if candidate.t.is_never(&candidate.scope).unwrap_or(false) {
        return -1;
    };
    if candidate.t.contains_type_param() { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notation::parse::{expr, scope};
    use crate::scope::ScopePointer;

    fn candidate(t: &str, scope: ScopePointer<crate::demo_type::DemoType>) -> Candidate<crate::demo_type::DemoType> {
        Candidate { t: expr(t), scope, variance: Variance::Covariant }
    }

    #[test]
    fn drop_union_branch_duplicates_removes_arms() {
        let s = ScopePointer::new(scope("<T>"));
        let mut candidates = vec![
            candidate("T | Unit", ScopePointer::clone(&s)),
            candidate("T", ScopePointer::clone(&s)),
            candidate("Unit", ScopePointer::clone(&s)),
        ];

        Candidate::drop_union_branch_duplicates(&mut candidates);

        assert_eq!(vec![candidate("T | Unit", s)], candidates);
    }

    #[test]
    fn drop_union_branch_duplicates_keeps_unrelated_candidates() {
        let s = ScopePointer::new(scope("<T>"));
        let mut candidates =
            vec![candidate("Integer", ScopePointer::clone(&s)), candidate("String", ScopePointer::clone(&s))];

        Candidate::drop_union_branch_duplicates(&mut candidates);

        assert_eq!(vec![candidate("Integer", ScopePointer::clone(&s)), candidate("String", s)], candidates);
    }
}
