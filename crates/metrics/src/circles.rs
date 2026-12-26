//! Finds what leads back to itself.

/// Sorts nodes into groups that can reach each other. A group comes after all groups it leads to.
///
/// Tarjan's algorithm, with its own stack: a chain can be longer than the stack of a thread allows.
pub(crate) fn circles(next: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut search = Search {
        next,
        index: vec![NEW; next.len()],
        low: vec![NEW; next.len()],
        is_open: vec![false; next.len()],
        open: Vec::new(),
        count: 0,
        found: Vec::new(),
    };
    for root in 0..next.len() {
        if search.index[root] == NEW {
            search.visit(root);
        }
    }
    search.found
}

const NEW: usize = usize::MAX;

struct Search<'a> {
    next: &'a [Vec<usize>],
    /// The order in which nodes were found.
    index: Vec<usize>,
    /// The first node that each one leads back to.
    low: Vec<usize>,
    /// Nodes whose group isn't complete.
    is_open: Vec<bool>,
    open: Vec<usize>,
    count: usize,
    found: Vec<Vec<usize>>,
}

impl Search<'_> {
    fn visit(&mut self, root: usize) {
        self.enter(root);
        // A node, and how many of those it leads to have been visited.
        let mut path = vec![(root, 0)];
        while let Some((node, done)) = path.last_mut() {
            let node = *node;
            if let Some(next) = self.next[node].get(*done).copied() {
                *done += 1;
                if self.index[next] == NEW {
                    self.enter(next);
                    path.push((next, 0));
                } else if self.is_open[next] {
                    self.low[node] = self.low[node].min(self.index[next]);
                }
                continue;
            }
            path.pop();
            if let Some((above, _)) = path.last() {
                self.low[*above] = self.low[*above].min(self.low[node]);
            }
            self.leave(node);
        }
    }

    fn enter(&mut self, node: usize) {
        (self.index[node], self.low[node], self.is_open[node]) = (self.count, self.count, true);
        self.count += 1;
        self.open.push(node);
    }

    /// Completes the group that begins with `node`, if one does.
    fn leave(&mut self, node: usize) {
        if self.low[node] != self.index[node] {
            return;
        }
        let start = self.open.iter().rposition(|open| *open == node).unwrap_or(0);
        let group = self.open.split_off(start);
        for node in &group {
            self.is_open[*node] = false;
        }
        self.found.push(group);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_are_what_can_reach_each_other() {
        assert_eq!(
            circles(&[vec![1], vec![2], vec![1, 3], vec![], vec![4]]),
            [vec![3], vec![1, 2], vec![0], vec![4]]
        );
        assert_eq!(circles(&[vec![1, 2], vec![0], vec![0]]), [vec![0, 1, 2]]);
        assert_eq!(circles(&[]), Vec::<Vec<usize>>::new());
    }

    #[test]
    fn a_long_chain_is_followed_to_its_end() {
        let n = 200_000;
        let next: Vec<_> = (0..n).map(|i| vec![(i + 1) % n]).collect();
        assert_eq!(circles(&next).len(), 1);
    }
}
