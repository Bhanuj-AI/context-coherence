//! Structural DAG certificate only. Validity and immutable provenance stay in Core/Salsa.
use std::collections::BTreeMap;

/// Iterative equivalent of the original ordered DFS; no guest/host work executes.
pub(crate) fn topological_order<K: Ord + Clone>(graph: &BTreeMap<K, Vec<K>>) -> Option<Vec<K>> {
    let mut marks = BTreeMap::<K, u8>::new();
    let mut order = Vec::new();
    for root in graph.keys() {
        if marks.get(root) == Some(&2) {
            continue;
        }
        marks.insert(root.clone(), 1);
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((key, position)) = stack.last_mut() {
            let edges = graph.get(key).map(Vec::as_slice).unwrap_or(&[]);
            if *position < edges.len() {
                let child = edges[*position].clone();
                *position += 1;
                match marks.get(&child) {
                    Some(1) => return None,
                    Some(2) => continue,
                    _ => {
                        marks.insert(child.clone(), 1);
                        stack.push((child, 0));
                    }
                }
            } else {
                let (key, _) = stack.pop().expect("nonempty traversal");
                marks.insert(key.clone(), 2);
                order.push(key);
            }
        }
    }
    Some(order)
}
#[cfg(any(test, feature = "persistence-sqlite"))]
pub(crate) fn has_cycle<K: Ord + Clone>(graph: &BTreeMap<K, Vec<K>>) -> bool {
    topological_order(graph).is_none()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StructuralGraph<K> {
    edges: BTreeMap<K, Vec<K>>,
    ranks: BTreeMap<K, usize>,
}
impl<K> Default for StructuralGraph<K> {
    fn default() -> Self {
        Self {
            edges: BTreeMap::new(),
            ranks: BTreeMap::new(),
        }
    }
}
/// Owned preflight result. Installing it cannot return a domain error.
pub(crate) struct StructuralUpdate<K> {
    replacements: BTreeMap<K, Vec<K>>,
    new_ranks: BTreeMap<K, usize>,
    complete_ranks: Option<BTreeMap<K, usize>>,
}
impl<K: Ord + Clone> StructuralGraph<K> {
    pub(crate) fn from_edges(edges: BTreeMap<K, Vec<K>>) -> Option<Self> {
        let ranks = topological_order(&edges)?
            .into_iter()
            .enumerate()
            .map(|(n, k)| (k, n))
            .collect();
        Some(Self { edges, ranks })
    }
    pub(crate) fn prepare(
        &self,
        replacements: &BTreeMap<K, Vec<K>>,
    ) -> Option<StructuralUpdate<K>> {
        let new_ranks: BTreeMap<_, _> = replacements
            .keys()
            .filter(|k| !self.ranks.contains_key(*k))
            .enumerate()
            .map(|(i, k)| (k.clone(), self.ranks.len() + i))
            .collect();
        let rank = |k: &K| self.ranks.get(k).or_else(|| new_ranks.get(k));
        let safe = replacements.iter().all(|(target, edges)| {
            edges
                .iter()
                .all(|upstream| matches!((rank(upstream),rank(target)),(Some(a),Some(b)) if a < b))
        });
        let complete_ranks = if safe {
            None
        } else {
            // Rare reordering: validate the entire simultaneous overlay before
            // touching the live index. Old edges of replaced slots are absent.
            let mut prospective = self.edges.clone();
            prospective.extend(replacements.clone());
            Some(
                topological_order(&prospective)?
                    .into_iter()
                    .enumerate()
                    .map(|(n, k)| (k, n))
                    .collect(),
            )
        };
        Some(StructuralUpdate {
            replacements: replacements.clone(),
            new_ranks,
            complete_ranks,
        })
    }
    pub(crate) fn install(&mut self, update: StructuralUpdate<K>) {
        self.edges.extend(update.replacements);
        if let Some(ranks) = update.complete_ranks {
            self.ranks = ranks;
        } else {
            self.ranks.extend(update.new_ranks);
        }
    }
    pub(crate) fn reaches(&self, start: &K, target: &K) -> bool {
        if start == target {
            return true;
        }
        let Some(target_rank) = self.ranks.get(target) else {
            return false;
        };
        if self.ranks.get(start).is_some_and(|r| r < target_rank) {
            return false;
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut stack = vec![start.clone()];
        while let Some(key) = stack.pop() {
            if &key == target {
                return true;
            }
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(edges) = self.edges.get(&key) {
                stack.extend(edges.iter().cloned());
            }
        }
        false
    }
}

/// Frozen structural oracle, compiled only for differential correctness tests.
#[cfg(test)]
pub(crate) fn reference_has_cycle<K: Ord + Clone>(graph: &BTreeMap<K, Vec<K>>) -> bool {
    fn visit<K: Ord + Clone>(
        key: &K,
        graph: &BTreeMap<K, Vec<K>>,
        active: &mut std::collections::BTreeSet<K>,
        done: &mut std::collections::BTreeSet<K>,
    ) -> bool {
        if done.contains(key) {
            return false;
        }
        if !active.insert(key.clone()) {
            return true;
        }
        if let Some(edges) = graph.get(key) {
            for child in edges {
                if visit(child, graph, active, done) {
                    return true;
                }
            }
        }
        active.remove(key);
        done.insert(key.clone());
        false
    }
    let mut done = std::collections::BTreeSet::new();
    graph
        .keys()
        .any(|k| visit(k, graph, &mut std::collections::BTreeSet::new(), &mut done))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn next(seed: &mut u64) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed as usize
    }
    #[test]
    fn generated_atomic_overlays_match_frozen_cycle_oracle() {
        for mut seed in [7, 12345, 20264, 28183, 99991] {
            let mut edges: BTreeMap<usize, Vec<usize>> = (0..32).map(|k| (k, vec![])).collect();
            let mut index = StructuralGraph::from_edges(edges.clone()).unwrap();
            for _ in 0..5000 {
                let before = index.clone();
                let mut changes = BTreeMap::new();
                for _ in 0..1 + next(&mut seed) % 4 {
                    let target = next(&mut seed) % 40;
                    let deps = (0..next(&mut seed) % 4)
                        .map(|_| next(&mut seed) % 40)
                        .collect();
                    changes.insert(target, deps);
                }
                let mut prospective = edges.clone();
                prospective.extend(changes.clone());
                let expected = !reference_has_cycle(&prospective);
                assert_eq!(!has_cycle(&prospective), expected);
                let prepared = index.prepare(&changes);
                assert_eq!(prepared.is_some(), expected);
                if let Some(update) = prepared {
                    index.install(update);
                    edges = prospective;
                    assert_eq!(index.edges, edges);
                } else {
                    assert_eq!(index, before);
                }
                // Reconstructability and removal/replacement are checked on every accepted graph.
                let rebuilt = StructuralGraph::from_edges(edges.clone()).unwrap();
                for _ in 0..3 {
                    let a = next(&mut seed) % 40;
                    let b = next(&mut seed) % 40;
                    assert_eq!(index.reaches(&a, &b), rebuilt.reaches(&a, &b));
                    // Independent reachability oracle ignores the rank certificate.
                    let mut seen = std::collections::BTreeSet::new();
                    let mut pending = vec![a];
                    while let Some(key) = pending.pop() {
                        if seen.insert(key) {
                            pending.extend(edges.get(&key).into_iter().flatten().copied());
                        }
                    }
                    assert_eq!(index.reaches(&a, &b), seen.contains(&b));
                    for (node, upstream) in &index.edges {
                        assert!(upstream.iter().all(|d| index.ranks[d] < index.ranks[node]));
                    }
                }
            }
        }
    }
    #[test]
    fn append_chain_and_atomic_reversals_preserve_structure() {
        let mut index = StructuralGraph::<usize>::default();
        for k in 0..10000 {
            let update = index
                .prepare(&BTreeMap::from([(
                    k,
                    if k == 0 { vec![] } else { vec![k - 1] },
                )]))
                .unwrap();
            index.install(update);
        }
        assert!(index.reaches(&9999, &0));
        assert!(!index.reaches(&0, &9999));
        assert!(index.prepare(&BTreeMap::from([(0, vec![9999])])).is_none());
        let changes = BTreeMap::from([(0, vec![9999]), (5000, vec![])]);
        index.install(index.prepare(&changes).unwrap());
        assert!(index.reaches(&0, &9999));
        assert!(!index.reaches(&9999, &0));
    }
}
