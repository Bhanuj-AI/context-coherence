//! Private deterministic validity interface; provenance is owned by the store.
use crate::domain::{ComputationId, ResourceId};
use salsa::Setter;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    Resource(ResourceId, u64),
    Computation(ComputationId, u64),
}

pub(crate) trait DependencyEngine: Send {
    fn resource_changed(&mut self, id: &ResourceId, generation: u64);
    fn replace(&mut self, id: &ComputationId, generation: u64, inputs: &[Input]);
    fn is_valid(&self, id: &ComputationId) -> bool;
}

#[salsa::input]
struct ResourceInput {
    generation: u64,
}

#[derive(Clone, PartialEq, Eq)]
enum Edge {
    Resource(ResourceInput, u64),
    Computation(NodeInput, u64),
}

#[salsa::input]
struct NodeInput {
    generation: u64,
    edges: Vec<Edge>,
}

#[salsa::db]
#[derive(Default)]
struct Database {
    storage: salsa::Storage<Self>,
}
#[salsa::db]
impl salsa::Database for Database {}

#[salsa::tracked]
fn valid(db: &dyn salsa::Database, node: NodeInput) -> bool {
    node.edges(db).iter().all(|edge| match edge {
        Edge::Resource(resource, generation) => resource.generation(db) == generation,
        Edge::Computation(upstream, generation) => {
            upstream.generation(db) == generation && *valid(db, *upstream)
        }
    })
}

#[derive(Default)]
pub(crate) struct SalsaEngine {
    db: Database,
    resources: BTreeMap<ResourceId, ResourceInput>,
    nodes: BTreeMap<ComputationId, NodeInput>,
    // Verification schedule only: no cached validity values. Invalidate markers
    // using Salsa's exact revision, including equal-value setters.
    warmed: RefCell<(Option<salsa::Revision>, HashSet<NodeInput>)>,
}

impl SalsaEngine {
    pub(crate) fn statistics(&mut self) -> crate::lifecycle::EngineStatistics {
        let info = (&mut self.db as &mut dyn salsa::Database).memory_usage();
        crate::lifecycle::EngineStatistics {
            resource_inputs: self.resources.len(),
            node_inputs: self.nodes.len(),
            edges: self.nodes.values().map(|n| n.edges(&self.db).len()).sum(),
            measured_struct_slots: info.structs.iter().map(|i| i.count()).sum(),
            measured_memos: info.queries.values().map(|i| i.count()).sum(),
            measured_fields_and_metadata_bytes: info
                .structs
                .iter()
                .chain(info.queries.values())
                .map(|i| i.size_of_fields() + i.size_of_metadata())
                .sum(),
            measured_pages: info
                .structs
                .iter()
                .filter_map(|i| i.page_info())
                .map(|i| i.page_count())
                .sum(),
        }
    }
}

impl DependencyEngine for SalsaEngine {
    fn resource_changed(&mut self, id: &ResourceId, generation: u64) {
        if let Some(input) = self.resources.get(id) {
            input.set_generation(&mut self.db).to(generation);
        } else {
            self.resources
                .insert(id.clone(), ResourceInput::new(&self.db, generation));
        }
    }

    fn replace(&mut self, id: &ComputationId, generation: u64, inputs: &[Input]) {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("salsa_projection");
        let edges = inputs
            .iter()
            .map(|input| match input {
                Input::Resource(id, generation) => Edge::Resource(self.resources[id], *generation),
                Input::Computation(id, generation) => {
                    Edge::Computation(self.nodes[id], *generation)
                }
            })
            .collect();
        if let Some(node) = self.nodes.get(id) {
            node.set_generation(&mut self.db).to(generation);
            node.set_edges(&mut self.db).to(edges);
        } else {
            self.nodes
                .insert(id.clone(), NodeInput::new(&self.db, generation, edges));
        }
    }

    fn is_valid(&self, id: &ComputationId) -> bool {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("salsa_validity");
        let revision = salsa::plumbing::current_revision(&self.db);
        let mut warmed = self.warmed.borrow_mut();
        if warmed.0 != Some(revision) {
            warmed.0 = Some(revision);
            warmed.1.clear();
        }
        let target = self.nodes[id];
        let mut stack = vec![(target, false)];
        while let Some((node, ready)) = stack.pop() {
            if warmed.1.contains(&node) {
                continue;
            }
            if ready {
                // Every query prerequisite is already verified in this revision.
                // Both Salsa execution and memo verification therefore hit fresh
                // child memos instead of recursively verifying an entire chain.
                valid(&self.db, node);
                warmed.1.insert(node);
            } else {
                stack.push((node, true));
                for edge in node.edges(&self.db).iter().rev() {
                    if let Edge::Computation(upstream, _) = edge
                        && !warmed.1.contains(upstream)
                    {
                        stack.push((*upstream, false));
                    }
                }
            }
        }
        *valid(&self.db, target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Reference {
        resources: BTreeMap<ResourceId, u64>,
        nodes: BTreeMap<ComputationId, (u64, Vec<Input>)>,
    }
    impl DependencyEngine for Reference {
        fn resource_changed(&mut self, id: &ResourceId, generation: u64) {
            self.resources.insert(id.clone(), generation);
        }
        fn replace(&mut self, id: &ComputationId, generation: u64, inputs: &[Input]) {
            self.nodes.insert(id.clone(), (generation, inputs.to_vec()));
        }
        fn is_valid(&self, id: &ComputationId) -> bool {
            self.nodes[id].1.iter().all(|input| match input {
                Input::Resource(id, generation) => self.resources[id] == *generation,
                Input::Computation(id, generation) => {
                    self.nodes[id].0 == *generation && self.is_valid(id)
                }
            })
        }
    }
    fn contract(mut engine: impl DependencyEngine) {
        let (a, b): (ResourceId, ResourceId) = ("a".into(), "b".into());
        let (x, y, independent): (ComputationId, ComputationId, ComputationId) =
            ("x".into(), "y".into(), "independent".into());
        engine.resource_changed(&a, 1);
        engine.resource_changed(&b, 1);
        engine.replace(&x, 1, &[Input::Resource(a.clone(), 1)]);
        engine.replace(&y, 1, &[Input::Computation(x.clone(), 1)]);
        engine.replace(&independent, 1, &[Input::Resource(b.clone(), 1)]);
        assert!(engine.is_valid(&x) && engine.is_valid(&y) && engine.is_valid(&independent));
        engine.resource_changed(&a, 1);
        assert!(engine.is_valid(&y));
        engine.resource_changed(&a, 2);
        assert!(!engine.is_valid(&x) && !engine.is_valid(&y) && engine.is_valid(&independent));
        engine.replace(&x, 2, &[Input::Resource(b.clone(), 1)]);
        assert!(engine.is_valid(&x));
        assert!(!engine.is_valid(&y));
        engine.replace(&y, 2, &[Input::Computation(x.clone(), 2)]);
        assert!(engine.is_valid(&y));
        engine.resource_changed(&a, 3);
        assert!(engine.is_valid(&x) && engine.is_valid(&y));
        engine.resource_changed(&b, 2);
        assert!(!engine.is_valid(&x) && !engine.is_valid(&y) && !engine.is_valid(&independent));
    }
    #[test]
    fn salsa_satisfies_contract() {
        contract(SalsaEngine::default());
    }
    #[test]
    fn reference_satisfies_same_contract() {
        contract(Reference::default());
    }
}
