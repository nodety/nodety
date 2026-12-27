//! # Inference
//! This module contains the inference engine for a nodety type system.
//! It is used to infer the types of the nodes in a program.
use crate::{
    node_sorting::{SortDirection, sort_nodes_by_parent_depth},
    nodety::Nodety,
    scope::{GlobalParameterId, LocalParamID, Scope, ScopePointer, type_parameter::TypeParameter},
    r#type::Type,
    type_expr::{
        ScopedTypeExpr, TypeExpr,
        candidate_collection::ParamCandidates,
        conditional::Conditional,
        node_signature::candidate::Candidate,
        traversal::{Follow, Variance},
    },
};
use petgraph::algo::kosaraju_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::{EdgeRef, IntoEdgeReferences, IntoNodeReferences};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug)]
pub enum FlowSourceLocation {
    Output(NodeIndex, usize),
    DefaultType(NodeIndex, usize),
    /// The effects of a node that flow into the effects of its parent.
    Effects(NodeIndex),
}

#[derive(Debug)]
pub enum FlowTargetLocation {
    Input {
        node_idx: NodeIndex,
        input_idx: usize,
    },
    /// The effects of a node that its children's effects flow into.
    Effects(NodeIndex),
}

impl FlowSourceLocation {
    pub fn node_idx(&self) -> NodeIndex {
        match self {
            FlowSourceLocation::Output(n, _) => *n,
            FlowSourceLocation::DefaultType(n, _) => *n,
            FlowSourceLocation::Effects(n) => *n,
        }
    }
}

impl FlowTargetLocation {
    pub fn node_idx(&self) -> NodeIndex {
        match self {
            FlowTargetLocation::Input { node_idx, .. } => *node_idx,
            FlowTargetLocation::Effects(n) => *n,
        }
    }
}

/// A flow from one type into another.
/// Programs have three kinds of flows:
/// - Output to input
/// - default type to input
/// - and the effects of a child to the effects of its parent.
#[derive(Debug)]
pub struct Flow<T: Type> {
    pub source: ScopedTypeExpr<T>,
    pub source_scope: ScopePointer<T>,
    pub target: ScopedTypeExpr<T>,
    pub target_scope: ScopePointer<T>,
}

#[derive(Debug)]
pub struct FlowWithMetadata<T: Type> {
    pub flow: Flow<T>,
    pub source_location: FlowSourceLocation,
    pub target_location: FlowTargetLocation,
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub enum InferenceDirection {
    Forward,
    Backward,
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub struct InferenceStep {
    pub direction: InferenceDirection,
    pub allow_uninferred: bool,
    /// If true, target types will be used to infer the parameters of candidates.
    /// This is only relevant when working with generic functions (as ports).
    ///
    /// # Example:
    ///
    /// `|    <T>(T) -> (T) | ------- | (U) -> (Integer)    |`
    ///
    /// Here when `infer_candidates` is true, during candidate collection, the `T` will get inferred with Integer because it flows into that.
    /// If `infer_candidates` is false, the `T` will not get inferred during collection.
    ///
    /// For inferring nodes, inferring candidates is advantageous. But there are cases where this behavior is not desirable.
    /// For checking if a node signature is a supertype of another, the child must get inferred from the parent but not the other way around.
    /// Here `infer_candidates` will be set to false.
    ///
    /// See also: the `test_infer_during_candidate_collection` test in `tests/inference_tests.rs`.
    pub infer_candidates: bool,
    /// If true, type params with infer = false won't produce candidates, Otherwise all will emit candidates.
    pub ignore_excluded: bool,
}

impl InferenceStep {
    /// Recommended inference steps: covariant then contravariant, first strict then allowing uninferred.
    /// Strict backward runs before forward allow so that types (e.g. from sinks) propagate
    /// before identity-like flows infer params from uninferred sources.
    pub fn default_steps() -> Vec<InferenceStep> {
        vec![
            InferenceStep {
                direction: InferenceDirection::Forward,
                allow_uninferred: false,
                infer_candidates: true,
                ignore_excluded: false,
            },
            InferenceStep {
                direction: InferenceDirection::Backward,
                allow_uninferred: false,
                infer_candidates: true,
                ignore_excluded: false,
            },
            InferenceStep {
                direction: InferenceDirection::Forward,
                allow_uninferred: true,
                infer_candidates: true,
                ignore_excluded: false,
            },
            InferenceStep {
                direction: InferenceDirection::Backward,
                allow_uninferred: true,
                infer_candidates: true,
                ignore_excluded: false,
            },
        ]
    }
}

pub type Scopes<T> = BTreeMap<NodeIndex, ScopePointer<T>>;

/// Frees `scopes` and all the scopes they reach.
///
/// Dropping them is not enough: a parameter can be inferred to a type of another scope that refers back to it, and such
/// a cycle keeps itself alive until the process ends.
///
/// Every scope reached loses its inferred types, so call this when nothing reads them anymore: in a [`ScopePointer`]
/// kept from `scopes` all parameters are uninferred afterwards.
pub fn free_scopes<T: Type>(scopes: Scopes<T>) {
    let mut visited = HashSet::new();
    let mut waiting: Vec<_> = scopes.into_values().collect();
    while let Some(scope) = waiting.pop() {
        if visited.contains(&scope) {
            continue;
        }
        waiting.extend(scope.parent().clone());
        for inferred in scope.take_inferred() {
            let (inferred, inferred_scope) = &*inferred;
            inferred.traverse(inferred_scope, &mut |_, scope, _| waiting.push(ScopePointer::clone(scope)), false);
            waiting.push(ScopePointer::clone(inferred_scope));
        }
        visited.insert(scope);
    }
}

#[derive(Debug, Clone)]
pub struct InferenceConfig<T: Type> {
    /// The steps to perform the inference. (InferenceStep::default_steps() is usually the best choice)
    pub steps: Vec<InferenceStep>,
    /// If Some, only these parameters will get inferred. All others will stay untouched.
    pub restrictions: Option<HashSet<GlobalParameterId<T>>>,
    /// If some, inference will stop as soon as all of these parameters are inferred.
    /// Others might still get inferred first in order to get to these.
    pub stop_after: Option<HashSet<GlobalParameterId<T>>>,
    /// If true, a candidate from a contravariant position (the input of a node signature) bounds its parameter from
    /// the other side than one from a covariant position, and parameters are picked from their lower bounds.
    /// False when the flows are templates the parameters have to match, see
    /// [build_inferred_child_scope](crate::TypeExpr::build_inferred_child_scope).
    pub respect_variance: bool,
}

impl<T: Type> Default for InferenceConfig<T> {
    fn default() -> Self {
        Self { steps: InferenceStep::default_steps(), restrictions: None, stop_after: None, respect_variance: true }
    }
}

pub fn infer<T: Type>(mut flows: Vec<Flow<T>>, config: &InferenceConfig<T>) {
    let mut stop_after = config.stop_after.clone();
    let node_scopes = flow_scopes(&flows);
    for step in &config.steps {
        // Set after a strict pass without progress: parameters then stop waiting for the parameters that in turn wait for
        // them. Such a cycle (e.g. a closure whose output depends on its input) can only be entered from outside.
        let mut break_cycles = false;
        // Set after a pass that broke cycles without progress: parameters then stop waiting for what hides their
        // candidates, which may never get inferred.
        let mut ignore_hidden = step.allow_uninferred;
        loop {
            // Optimization:
            // All flows that don't contain any uninferred parameters won't produce
            // any candidates and can thus be removed in the name of efficiency.
            flows.retain(|flow| {
                flow.source.contains_uninferred(&flow.source_scope)
                    || flow.target.contains_uninferred(&flow.target_scope)
            });

            // Candidate collection, in the order of the flows: picking one parameter changes the candidates of the
            // next ones, so hash order would make the result random.
            // Each parameter with the flows it comes from, by index into `flows`.
            let mut params: Vec<(ParamCandidates<T>, Vec<usize>)> = Vec::new();
            let mut index_of = HashMap::new();
            for (flow_idx, flow) in flows.iter().enumerate() {
                for found in flow_candidates(flow, step, config, ignore_hidden) {
                    let index = *index_of.entry(found.id.clone()).or_insert_with(|| {
                        params.push((ParamCandidates::new(found.id.clone()), Vec::new()));
                        params.len() - 1
                    });
                    let (param, param_flows) = &mut params[index];
                    param.extend(found);
                    param_flows.push(flow_idx);
                }
            }
            let awaited: HashMap<_, HashSet<_>> = params
                .iter()
                .map(|(param, _)| {
                    let awaited = param.candidates.iter().flat_map(|c| awaited_params(c, &node_scopes, config));
                    (param.id.clone(), awaited.collect())
                })
                .collect();
            let cycle_of = if break_cycles { cycles(&awaited) } else { HashMap::new() };
            // What flows into each parameter so far, for the parameters of a cycle that wait for it.
            let lower_bounds: HashMap<_, _> = if break_cycles && config.respect_variance {
                params.iter().map(|(param, _)| (param.id.clone(), param.candidates.clone())).collect()
            } else {
                HashMap::new()
            };
            let mut progress = false;
            // The parameters this pass inferred. Candidates that waited for one of them were collected before it got
            // inferred, so they are stale (e.g. a union's covered arms couldn't be subtracted yet): they get collected
            // again from their flows before their parameter is picked. Otherwise the result would depend on the order
            // of the flows.
            let mut inferred_in_pass: HashSet<GlobalParameterId<T>> = HashSet::new();

            // Candidate picking
            if !step.allow_uninferred && (!break_cycles || ignore_hidden) {
                // Each parameter after those it waits for, so that one pass infers all of them, whatever the order of the
                // flows. Otherwise a chain of nodes could take a pass over all flows for each of its nodes.
                let waits_for = params
                    .iter()
                    .map(|(param, _)| {
                        // A candidate that references its own parameter is not picked, so it only counts without another.
                        let (own, others): (Vec<_>, Vec<_>) = param
                            .pending()
                            .map(|candidate| awaited_params(candidate, &node_scopes, config))
                            .partition(|awaited| awaited.contains(&param.id));

                        let awaited = if others.is_empty() { own } else { others };
                        (param.id.clone(), awaited.into_iter().flatten().collect())
                    })
                    .collect();

                let ranks = awaited_first(params.iter().map(|(param, _)| &param.id), &waits_for);
                params.sort_by_key(|(param, _)| ranks.get(&param.id).copied());
            }
            for (mut param, param_flows) in params {
                let global_id = param.id.clone();
                let Some((registered_param, param_scope)) = global_id.scope.lookup(&global_id.local_id) else {
                    continue;
                };
                if registered_param.is_inferred() {
                    continue;
                }
                if awaited.get(&global_id).is_some_and(|ids| ids.iter().any(|id| inferred_in_pass.contains(id)))
                    || param.hidden_by.iter().any(|hidden_by| !hidden_by.t.contains_uninferred(&hidden_by.scope))
                {
                    param = ParamCandidates::new(global_id.clone());
                    param_flows
                        .iter()
                        .flat_map(|&flow_idx| flow_candidates(&flows[flow_idx], step, config, ignore_hidden))
                        .filter(|found| found.id == global_id)
                        .for_each(|found| param.extend(found));
                }

                // Only an arm that flows into the parameter is a bound on its own. One the parameter flows into, or one of a
                // template, must not be picked before the whole union is known.
                let (flowing_in, mut others): (Vec<_>, Vec<_>) = param
                    .candidates
                    .into_iter()
                    .partition(|candidate| config.respect_variance && candidate.variance == Variance::Covariant);
                Candidate::drop_union_branch_duplicates(&mut others);
                param.candidates = flowing_in;
                param.candidates.append(&mut others);
                retain_arms(&mut param.candidates, config, |candidate| !depends_on(candidate, &global_id));
                param.hidden_by.retain(|hidden_by| !depends_on(hidden_by, &global_id));
                if !step.allow_uninferred {
                    // Picking from only the inferred candidates would commit the param to a partial view of its flows.
                    // Once the pending candidates get inferred, they might not fit the picked type anymore.
                    let known = awaited.get(&global_id);
                    let blocks = |awaited_id: &GlobalParameterId<T>| {
                        // Cheaper than to look for a way back: whether this pass started with the two in a cycle.
                        let in_no_cycle = || {
                            known.is_some_and(|known| known.contains(awaited_id))
                                && cycle_of.get(awaited_id) != cycle_of.get(&global_id)
                        };
                        !break_cycles || in_no_cycle() || !awaits_transitively(awaited_id, &global_id, &awaited)
                    };
                    if param
                        .pending()
                        .any(|candidate| awaited_params(candidate, &node_scopes, config).iter().any(blocks))
                    {
                        continue;
                    }
                    add_bounds_in_cycle(&mut param.candidates, &global_id, &lower_bounds);
                    retain_arms(&mut param.candidates, config, |candidate| {
                        !candidate.t.contains_uninferred(&candidate.scope)
                    });
                }
                // Not before: a union that is no candidate must not take one that equals an arm of it with it.
                Candidate::drop_union_branch_duplicates(&mut param.candidates);
                // Candidates that flow into the parameter are lower bounds, those it flows into upper bounds. The
                // parameter is picked from the lower bounds if it has any, so that a bound from the other side (like
                // the input of a closure) doesn't widen it.
                let backward = step.direction == InferenceDirection::Backward;
                let (lower, upper): (Vec<_>, Vec<_>) = param
                    .candidates
                    .into_iter()
                    .partition(|candidate| !config.respect_variance || candidate.variance == Variance::Covariant);
                // In a forward pass, a parameter with only upper bounds (from the inputs of closures) waits for the
                // passes that allow uninferred candidates: a flow whose source isn't inferred yet gives no lower bound
                // at all so far.
                if lower.is_empty() && !backward && config.respect_variance && !step.allow_uninferred {
                    continue;
                }
                let (candidates, upper_bounds) = if lower.is_empty() { (upper, true) } else { (lower, false) };
                let Some((picked_candidate_type, picked_candidate_scope)) =
                    Candidate::pick_for_param(candidates, registered_param.parameter(), param_scope, upper_bounds)
                else {
                    continue;
                };
                // A fully inferred candidate is stored normalized. Otherwise it stays a reference to the type of the
                // node before, and resolving a type n nodes deep walks all n scopes before it, on every access.
                let picked_candidate_type = if picked_candidate_type.contains_uninferred(&picked_candidate_scope) {
                    picked_candidate_type
                } else {
                    picked_candidate_type.normalize(&picked_candidate_scope)
                };
                if param_scope.infer(&global_id.local_id, picked_candidate_type, picked_candidate_scope).is_ok() {
                    // println!("inferred {:?} = {:#?}", global_id.local_id, picked_candidate.t);
                    inferred_in_pass.insert(global_id.clone());
                    if let Some(sa) = &mut stop_after {
                        sa.remove(&global_id);
                        if sa.is_empty() {
                            return;
                        }
                    }
                    progress = true;
                }
            }
            if !progress {
                if ignore_hidden {
                    // The current stage didn't produce any progress.
                    // Move on to the next step.
                    break;
                }
                ignore_hidden = break_cycles;
                break_cycles = true;
                continue;
            }
            break_cycles = false;
            ignore_hidden = step.allow_uninferred;
        }
    }
}

/// The candidates `flow` gives in `step`, by parameter in the order they are found, without the parameters
/// `config` restricts. With `ignore_hidden`, they have nothing in `hidden_by`.
fn flow_candidates<T: Type>(
    flow: &Flow<T>,
    step: &InferenceStep,
    config: &InferenceConfig<T>,
    ignore_hidden: bool,
) -> Vec<ParamCandidates<T>> {
    let mut params = if step.direction == InferenceDirection::Forward {
        flow.target.collect_candidates_in_order(
            &flow.source,
            &flow.target_scope,
            &flow.source_scope,
            step.infer_candidates,
            step.ignore_excluded,
            Variance::Covariant,
        )
    } else {
        flow.source.collect_candidates_in_order(
            &flow.target,
            &flow.source_scope,
            &flow.target_scope,
            step.infer_candidates,
            step.ignore_excluded,
            Variance::Contravariant,
        )
    };
    if let Some(restrictions) = &config.restrictions {
        params.retain(|param| restrictions.contains(&param.id));
    }
    if ignore_hidden {
        params.iter_mut().for_each(|param| param.hidden_by.clear());
    }
    params
}

/// The scopes of all flows including their ancestors. Parameters defined in these scopes can be inferred by the flows.
/// Parameters defined anywhere else belong to generics within a type (like `<T>(T) -> (T)`) and never get inferred.
fn flow_scopes<T: Type>(flows: &[Flow<T>]) -> HashSet<ScopePointer<T>> {
    let mut scopes = HashSet::new();
    for flow in flows {
        for scope in [&flow.source_scope, &flow.target_scope] {
            let mut current = Some(ScopePointer::clone(scope));
            while let Some(scope) = current {
                current = scope.parent().clone();
                if !scopes.insert(scope) {
                    break;
                }
            }
        }
    }
    scopes
}

/// The uninferred parameters the candidate references that might still get inferred during this inference.
fn awaited_params<T: Type>(
    candidate: &Candidate<T>,
    node_scopes: &HashSet<ScopePointer<T>>,
    config: &InferenceConfig<T>,
) -> Vec<GlobalParameterId<T>> {
    candidate
        .t
        .referenced_params(&candidate.scope)
        .into_iter()
        .filter(|id| {
            id.scope.lookup(&id.local_id).is_none_or(|(var, _)| var.is_uninferred())
                && node_scopes.contains(&id.scope)
                && config.restrictions.as_ref().is_none_or(|restrictions| restrictions.contains(id))
        })
        .collect()
}

/// Tests if the candidate references `param`, also through the bounds of the uninferred parameters it references.
/// Inferred from such a candidate, `param` would reference itself, and resolving it would never end.
fn depends_on<T: Type>(candidate: &Candidate<T>, param: &GlobalParameterId<T>) -> bool {
    let mut depends = false;
    candidate.t.visit_referenced_params(&candidate.scope, Follow::Bounds, &mut |id| depends |= id == Some(param));
    depends
}

/// Keeps the candidates `keep` accepts. Of a union that flows into the parameter, each arm does so too: it keeps those
/// arms, so that `T` gets `String` from `T | String`.
fn retain_arms<T: Type>(
    candidates: &mut Vec<Candidate<T>>,
    config: &InferenceConfig<T>,
    keep: impl Fn(&Candidate<T>) -> bool,
) {
    let mut kept = Vec::new();
    for candidate in candidates.drain(..) {
        if keep(&candidate) {
            kept.push(candidate);
        } else if config.respect_variance && candidate.variance == Variance::Covariant {
            candidate.t.traverse_union_non_context_sensitive(&mut |arm| {
                let arm = Candidate { t: arm.clone(), ..candidate.clone() };
                if keep(&arm) {
                    kept.push(arm);
                }
            });
        }
    }
    *candidates = kept;
}

/// Adds what flows into `param` through other parameters that aren't inferred yet: with `X` as a candidate for `T` and
/// `String` as one for `X`, `T` gets the `String` too. `T` is inferred first where the two wait for each other, and
/// `X` would no longer fit.
fn add_bounds_in_cycle<T: Type>(
    candidates: &mut Vec<Candidate<T>>,
    param: &GlobalParameterId<T>,
    lower_bounds: &HashMap<GlobalParameterId<T>, Vec<Candidate<T>>>,
) {
    let flows_in = |candidate: &&Candidate<T>| candidate.variance == Variance::Covariant;
    let mut visited = HashSet::from([param.clone()]);
    let mut pending: Vec<_> = candidates.iter().filter(flows_in).cloned().collect();
    while let Some(candidate) = pending.pop() {
        candidate.t.traverse_union(&candidate.scope, &mut |arm, scope| {
            let Some(param) = arm.as_param() else { return };
            let Some(scope) = scope.lookup_scope(&param.param_id) else { return };
            let id = GlobalParameterId { scope, local_id: param.param_id };
            if !visited.insert(id.clone()) {
                return;
            }
            for bound in lower_bounds.get(&id).into_iter().flatten().filter(flows_in) {
                pending.push(bound.clone());
                let is_known = bound.t.as_param().is_none() || !bound.t.contains_uninferred(&bound.scope);
                // Each type once: many parameters of a cycle can get the same one. The scope only matters for a type with
                // parameters.
                let is_same = |other: &Candidate<T>| {
                    other.t == bound.t
                        && other.variance == bound.variance
                        && (other.scope == bound.scope || !bound.t.contains_type_param())
                };
                if is_known && !candidates.iter().any(is_same) {
                    candidates.push(bound.clone());
                }
            }
        });
    }
}

/// Tests if `from` waits for `to`, directly or through other uninferred parameters.
fn awaits_transitively<T: Type>(
    from: &GlobalParameterId<T>,
    to: &GlobalParameterId<T>,
    awaited: &HashMap<GlobalParameterId<T>, HashSet<GlobalParameterId<T>>>,
) -> bool {
    let mut visited = HashSet::new();
    let mut pending = vec![from];
    while let Some(id) = pending.pop() {
        if id == to {
            return true;
        }
        if visited.insert(id) && !id.scope.is_inferred(&id.local_id) {
            pending.extend(awaited.get(id).into_iter().flatten());
        }
    }
    false
}

/// The cycle each parameter is in: all that wait for each other have the same number.
fn cycles<T: Type>(
    awaited: &HashMap<GlobalParameterId<T>, HashSet<GlobalParameterId<T>>>,
) -> HashMap<&GlobalParameterId<T>, usize> {
    let mut graph = DiGraph::<&GlobalParameterId<T>, ()>::new();
    let nodes: HashMap<_, _> = awaited.keys().map(|id| (id, graph.add_node(id))).collect();
    for (id, awaited) in awaited {
        for awaited_node in awaited.iter().filter_map(|awaited| nodes.get(awaited)) {
            graph.add_edge(nodes[id], *awaited_node, ());
        }
    }
    let cycles = kosaraju_scc(&graph).into_iter().enumerate();
    cycles
        .flat_map(|(cycle, nodes)| nodes.into_iter().map(move |node| (node, cycle)))
        .map(|(node, cycle)| (graph[node], cycle))
        .collect()
}

/// The rank of each parameter in an order in which it comes after those it waits for, except in a cycle.
fn awaited_first<'a, T: Type>(
    ids: impl Iterator<Item = &'a GlobalParameterId<T>>,
    awaited: &'a HashMap<GlobalParameterId<T>, Vec<GlobalParameterId<T>>>,
) -> HashMap<GlobalParameterId<T>, usize> {
    let mut visited = HashSet::new();
    let mut ranks = HashMap::new();
    for id in ids {
        let mut pending = vec![(id, false)];
        while let Some((id, awaited_are_ranked)) = pending.pop() {
            if awaited_are_ranked {
                ranks.insert(id.clone(), ranks.len());
            } else if visited.insert(id) {
                pending.push((id, true));
                pending.extend(awaited.get(id).into_iter().flatten().map(|id| (id, false)));
            }
        }
    }
    ranks
}

impl<T: Type> Nodety<T> {
    /// # Panics
    /// if the node is not found in the program.
    pub(super) fn build_node_scope(&self, node_idx: NodeIndex) -> ScopePointer<T> {
        let mut chain = vec![node_idx];
        let mut current = node_idx;
        while let Some(parent) = self.program[current].parent {
            chain.push(parent);
            current = parent;
        }

        let mut scope = ScopePointer::new(Scope::new_root());
        for &idx in chain.iter().rev() {
            let mut child_scope = Scope::new_child(&scope);
            for (local_param_id, param) in &self.program[idx].signature.parameters {
                child_scope.define(*local_param_id, param.clone().into_scoped());
            }
            scope = ScopePointer::new(child_scope);
        }
        scope
    }

    // @todo: make this performant
    pub fn build_scopes(&self) -> BTreeMap<NodeIndex, ScopePointer<T>> {
        let mut scopes: BTreeMap<NodeIndex, ScopePointer<T>> = BTreeMap::new();

        let mut node_references = self.program.node_references().collect::<Vec<_>>();

        sort_nodes_by_parent_depth(
            &mut node_references,
            SortDirection::Asc,
            |(id, _node)| *id,
            |(_, node)| node.parent,
        )
        .expect("expected no cycles in parent relations");

        for (node_idx, node) in node_references {
            let mut scope = if let Some(parent) = &node.parent {
                let Some(parent_scope) = scopes.get(parent) else { continue };
                Scope::new_child(parent_scope)
            } else {
                Scope::new_root()
            };
            for (local_param_id, param) in &node.signature.parameters {
                scope.define(*local_param_id, param.clone().into_scoped());
            }
            scopes.insert(node_idx, ScopePointer::new(scope));
        }
        scopes
    }

    /// Infers the type parameters for all nodes in the program.
    ///
    /// # Parameters
    /// - `steps`: The steps to perform the inference. (InferenceStep::default_steps() is usually the best choice)
    pub fn infer(&self, config: &InferenceConfig<T>) -> Scopes<T> {
        let scopes = self.build_scopes();
        let flows = self.collect_flows(&scopes);
        infer(flows.into_iter().map(|flow| flow.flow).collect(), config);
        scopes
    }

    pub fn collect_flows(&self, scopes: &Scopes<T>) -> Vec<FlowWithMetadata<T>> {
        let mut flows: Vec<FlowWithMetadata<T>> = Vec::with_capacity(self.program.edge_count());
        // contains node indices with their input indices.
        let mut populated_inputs: HashSet<(NodeIndex, usize)> = HashSet::new();

        for edge in self.program.edge_references() {
            populated_inputs.insert((edge.target(), edge.weight().target_port));

            let source_node = &self.program[edge.source()];
            let target_node = &self.program[edge.target()];

            let TypeExpr::PortTypes(source_ports) = &source_node.signature.outputs else { continue };
            let TypeExpr::PortTypes(target_ports) = &target_node.signature.inputs else { continue };

            let Some(source_port) = source_ports.get_port_type(edge.weight().source_port) else { continue };
            let source_port = source_port.clone().into_scoped();

            let Some(target_port) = target_ports.get_port_type(edge.weight().target_port) else { continue };
            let target_port = target_port.clone().into_scoped();

            if !source_port.contains_type_param() && !target_port.contains_type_param() {
                // If neither of these contains a type param, they won't take part in inference.
                continue;
            }

            let Some(source_scope) = scopes.get(&edge.source()) else { continue };
            let Some(target_scope) = scopes.get(&edge.target()) else { continue };

            flows.push(FlowWithMetadata {
                flow: Flow {
                    source: source_port,
                    target: target_port,
                    source_scope: ScopePointer::clone(source_scope),
                    target_scope: ScopePointer::clone(target_scope),
                },
                source_location: FlowSourceLocation::Output(edge.source(), edge.weight().source_port),
                target_location: FlowTargetLocation::Input {
                    node_idx: edge.target(),
                    input_idx: edge.weight().target_port,
                },
            });
        }

        // Apply default types for inputs that don't have an edge.
        for (node_idx, node) in self.program.node_references() {
            for (&input_idx, default_type) in &node.signature.default_input_types {
                if populated_inputs.contains(&(node_idx, input_idx)) {
                    continue;
                }

                let TypeExpr::PortTypes(ports) = &node.signature.inputs else { continue };
                let Some(port) = ports.get_port_type(input_idx) else { continue };
                let Some(scope) = scopes.get(&node_idx) else { continue };

                flows.push(FlowWithMetadata {
                    flow: Flow {
                        source: default_type.clone().into_scoped(),
                        target: port.clone().into_scoped(),
                        source_scope: ScopePointer::clone(scope),
                        target_scope: ScopePointer::clone(scope),
                    },
                    source_location: FlowSourceLocation::DefaultType(node_idx, input_idx),
                    target_location: FlowTargetLocation::Input { node_idx, input_idx },
                });
            }
        }

        // The order of the flows can decide what a parameter becomes. By their target it doesn't depend on the order of the
        // edges (an input takes only one), and a part of the graph has the same order as the whole.
        flows.sort_by_key(|flow| match flow.target_location {
            FlowTargetLocation::Input { node_idx, input_idx } => (node_idx, input_idx),
            FlowTargetLocation::Effects(node_idx) => (node_idx, usize::MAX),
        });

        // Effects are the least solution: a node's effects and what it handles start at `Never`, and the other candidates
        // (children, inputs) get unioned with it. Without this, the effects of a node without effectful children only
        // got inferred from its parent's effects and handles, which may themselves wait on this node.
        for (node_idx, node) in self.program.node_references() {
            let Some(scope) = scopes.get(&node_idx) else { continue };
            for target in [&node.signature.effects, &node.signature.handles] {
                let target = target.clone().into_scoped();
                if !target.contains_type_param() {
                    continue;
                }
                flows.push(FlowWithMetadata {
                    flow: Flow {
                        source: TypeExpr::Never,
                        target,
                        source_scope: ScopePointer::clone(scope),
                        target_scope: ScopePointer::clone(scope),
                    },
                    source_location: FlowSourceLocation::Effects(node_idx),
                    target_location: FlowTargetLocation::Effects(node_idx),
                });
            }
        }

        // The effects of children that their parent doesn't handle become effects of the parent. Those it handles infer
        // the parameters of its `handles`: the rows `R` of a handled `Dq<'k', R>` are those its children throw.
        for (node_idx, node) in self.program.node_references() {
            let Some(parent_idx) = node.parent else { continue };
            let parent = &self.program[parent_idx];
            let (Some(scope), Some(parent_scope)) = (scopes.get(&node_idx), scopes.get(&parent_idx)) else { continue };
            let effects = node.signature.effects.clone().into_scoped();
            let handles = parent.signature.handles.clone().into_scoped();
            let mut effect_flow = |source: (ScopedTypeExpr<T>, ScopePointer<T>), target: ScopedTypeExpr<T>| {
                flows.push(FlowWithMetadata {
                    flow: Flow {
                        source: source.0,
                        target,
                        source_scope: source.1,
                        target_scope: ScopePointer::clone(parent_scope),
                    },
                    source_location: FlowSourceLocation::Effects(node_idx),
                    target_location: FlowTargetLocation::Effects(parent_idx),
                })
            };
            let mut handled_arms = Vec::new();
            handles.traverse_union_non_context_sensitive(&mut |arm| handled_arms.push(arm.clone()));
            for handled in handled_arms.into_iter().filter(ScopedTypeExpr::contains_type_param) {
                let shape = handled.clone().with_params_as_bounds(parent_scope);
                effect_flow(effect_arms(effects.clone(), scope, shape, parent_scope, Arms::Matching), handled);
            }
            // By the shape of `handles`: what a handled `Dq<'k', R>` handles doesn't wait for `R`, which may never get
            // inferred (if no child has a `Dq<'k', _>`), and the parent's effects would then only get the bound of its
            // own parent. A handled `Q extends Fallible` handles only what is `Fallible`.
            let parent_effects = parent.signature.effects.clone().into_scoped();
            if effects.contains_type_param() || parent_effects.contains_type_param() {
                let handled_shape = handles.with_params_as_bounds(parent_scope);
                effect_flow(
                    effect_arms(effects, scope, handled_shape, parent_scope, Arms::NotMatching),
                    parent_effects,
                );
            }
        }
        flows
    }
}

/// Which arms of the effects [effect_arms] keeps.
enum Arms {
    /// The subtypes of the pattern.
    Matching,
    NotMatching,
}

/// The arms of `effects` that are (or are not) subtypes of `pattern`: `X extends pattern ? X : Never` (or
/// `? Never : X`) with `X = effects`, which distributes over the arms of `effects` once they are known.
fn effect_arms<T: Type>(
    effects: ScopedTypeExpr<T>,
    scope: &ScopePointer<T>,
    pattern: ScopedTypeExpr<T>,
    pattern_scope: &ScopePointer<T>,
    keep: Arms,
) -> (ScopedTypeExpr<T>, ScopePointer<T>) {
    if let (TypeExpr::Never, Arms::NotMatching) = (&pattern, &keep) {
        return (effects, ScopePointer::clone(scope));
    }
    let effects_param = LocalParamID(0);
    let mut exclusion_scope = Scope::new_child(scope);
    exclusion_scope.define(effects_param, TypeParameter::default());
    exclusion_scope.infer(&effects_param, effects, ScopePointer::clone(scope)).expect("the parameter was just defined");
    let (t_then, t_else) = match keep {
        Arms::Matching => (TypeExpr::param(effects_param), TypeExpr::Never),
        Arms::NotMatching => (TypeExpr::Never, TypeExpr::param(effects_param)),
    };
    let exclusion = Conditional {
        t_test: TypeExpr::param(effects_param),
        t_test_bound: TypeExpr::scope_portal(pattern, ScopePointer::clone(pattern_scope)),
        t_then,
        t_else,
        infer: BTreeSet::new(),
    };
    (exclusion.into(), ScopePointer::new(exclusion_scope))
}
