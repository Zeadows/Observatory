//! Whether a workflow makes sense, and in what order it runs.
//!
//! [`Plan::build`] checks every wire that matters for a run, finds each loop's body, refuses
//! circles, and puts the boxes in order. Everything a run needs to know about the graph is
//! decided here, before anything runs.
//!
//! A wire into a Loop box's `result` is the one kind that may go backwards. The boxes reachable
//! from the loop's `item` or `number` are its body. In the order, a loop and its body count as one
//! box, so what the body needs from outside is ready before the loop starts.

use super::catalogue::{self, Settings, Sockets};
use super::model::{Node, Workflow};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};

pub const LOOP: &str = "loop";
pub const RESULT: &str = "result";
const MAX_NESTING: usize = 6;

/// What is wrong, and the box to mark.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    #[serde(rename = "box")]
    pub node: Option<String>,
    pub message: String,
}

impl Problem {
    pub fn at(node: &Node, message: impl Into<String>) -> Self {
        Self {
            node: Some(node.id.clone()),
            message: message.into(),
        }
    }

    pub fn whole(message: impl Into<String>) -> Self {
        Self {
            node: None,
            message: message.into(),
        }
    }
}

/// A box ready to run.
#[derive(Debug)]
pub struct Planned {
    pub node: Node,
    pub settings: Settings,
    pub sockets: Sockets,
    /// Input socket → the box (by its place in [`Plan::nodes`]) and output socket it comes from.
    pub from: HashMap<String, (usize, String)>,
}

impl Planned {
    pub fn title(&self) -> &str {
        title_of(&self.node)
    }
}

pub fn title_of(node: &Node) -> &str {
    if node.title.is_empty() {
        catalogue::find(&node.kind).map_or(node.kind.as_str(), |k| k.title)
    } else {
        &node.title
    }
}

#[derive(Debug)]
pub struct Plan {
    pub nodes: Vec<Planned>,
    /// What runs outside every loop, in order.
    pub order: Vec<usize>,
    /// What runs in each loop, in order (a loop inside it is one entry).
    pub bodies: HashMap<usize, Vec<usize>>,
    /// Boxes that run even when nothing changed (Run from here).
    pub forced: HashSet<usize>,
}

/// Follows `next` from `start`, not counting `start` itself unless a way leads back to it.
fn reach(start: impl IntoIterator<Item = usize>, next: &[Vec<usize>]) -> HashSet<usize> {
    let mut seen = HashSet::new();
    let mut todo: Vec<usize> = start.into_iter().collect();
    while let Some(at) = todo.pop() {
        if seen.insert(at) {
            todo.extend(next[at].iter().copied());
        }
    }
    seen
}

/// A wire between boxes by their place in the list.
struct Link {
    from: usize,
    out: String,
    to: usize,
    input: String,
    /// Into a loop's `result`.
    back: bool,
}

impl Plan {
    /// Plans a run of the whole workflow, or of what follows the box `from`.
    pub fn build(workflow: &Workflow, from: Option<&str>) -> Result<Self, Vec<Problem>> {
        let boxes = &workflow.boxes;
        let place: HashMap<&str, usize> = boxes
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id.as_str(), i))
            .collect();
        let sockets: Vec<Option<Sockets>> = boxes.iter().map(catalogue::sockets).collect();
        let links: Vec<Link> = workflow
            .wires
            .iter()
            .filter_map(|w| {
                let to = *place.get(w.to.0.as_str())?;
                Some(Link {
                    from: *place.get(w.from.0.as_str())?,
                    out: w.from.1.clone(),
                    to,
                    input: w.to.1.clone(),
                    back: boxes[to].kind == LOOP && w.to.1 == RESULT,
                })
            })
            .collect();
        let mut before = vec![Vec::new(); boxes.len()];
        let mut after = vec![Vec::new(); boxes.len()];
        for l in &links {
            before[l.to].push(l.from);
            after[l.from].push(l.to);
        }

        // ---- what is needed ------------------------------------------------------------
        let is_output = |i: usize| catalogue::find(&boxes[i].kind).is_some_and(|k| k.output);
        let mut forced = HashSet::new();
        let targets: Vec<usize> = match from {
            None => (0..boxes.len()).filter(|i| is_output(*i)).collect(),
            Some(id) => {
                let start = *place.get(id).ok_or_else(|| {
                    vec![Problem::whole("That box is not in this workflow any more.")]
                })?;
                forced = reach([start], &after);
                let outputs: Vec<usize> =
                    forced.iter().copied().filter(|i| is_output(*i)).collect();
                if outputs.is_empty() {
                    vec![start]
                } else {
                    outputs
                }
            }
        };
        if targets.is_empty() {
            return Err(vec![Problem::whole(
                "There is nothing to run yet. Add a box from Outputs, such as Show, and wire something into it.",
            )]);
        }
        let needed = reach(targets, &before);

        // ---- the boxes and wires in use --------------------------------------------------
        let mut problems = Vec::new();
        for &i in &needed {
            let b = &boxes[i];
            match catalogue::find(&b.kind) {
                None => problems.push(Problem::at(
                    b,
                    "This kind of box is not available in this version of Observatory.",
                )),
                Some(kind) if kind.still => {
                    problems.push(Problem::at(b, "This box can’t run."));
                }
                Some(_) => {}
            }
        }
        for l in links.iter().filter(|l| needed.contains(&l.to)) {
            let (Some(from), Some(to)) = (&sockets[l.from], &sockets[l.to]) else {
                continue;
            };
            let (a, b) = (&boxes[l.from], &boxes[l.to]);
            match (from.output(&l.out), to.input(&l.input)) {
                (Some(out), Some(input)) if out.kind.fits(input.kind) => {}
                (Some(out), Some(input)) => problems.push(Problem::at(
                    b,
                    format!(
                        "“{}” takes {}, but the wire from “{}” carries {}.",
                        input.label,
                        input.kind.name(),
                        title_of(a),
                        out.kind.name()
                    ),
                )),
                (None, _) => problems.push(Problem::at(
                    b,
                    format!(
                        "A wire comes from an output “{}” no longer has.",
                        title_of(a)
                    ),
                )),
                (_, None) => problems.push(Problem::at(
                    b,
                    "A wire goes into an input this box no longer has.",
                )),
            }
        }
        for &i in &needed {
            let wired: HashSet<&str> = links
                .iter()
                .filter(|l| l.to == i)
                .map(|l| l.input.as_str())
                .collect();
            for s in sockets[i].iter().flat_map(|s| &s.inputs) {
                if s.required && !wired.contains(s.id.as_str()) {
                    problems.push(Problem::at(
                        &boxes[i],
                        format!("“{}” needs a wire.", s.label),
                    ));
                }
            }
        }
        if !problems.is_empty() {
            problems.sort_by(|a, b| (&a.node, &a.message).cmp(&(&b.node, &b.message)));
            return Err(problems);
        }

        // ---- loops -----------------------------------------------------------------------
        let used: Vec<&Link> = links
            .iter()
            .filter(|l| needed.contains(&l.from) && needed.contains(&l.to))
            .collect();
        let mut onward = vec![Vec::new(); boxes.len()];
        for l in used.iter().filter(|l| !l.back) {
            onward[l.from].push(l.to);
        }
        if let Some(circle) = find_circle(&needed, &onward) {
            let names: Vec<String> = circle
                .iter()
                .take(6)
                .map(|i| format!("“{}”", title_of(&boxes[*i])))
                .collect();
            return Err(circle
                .iter()
                .map(|i| {
                    Problem::at(
                        &boxes[*i],
                        format!(
                            "These boxes go round in a circle: {}. Only a Loop box may repeat, through its Result input.",
                            names.join(", ")
                        ),
                    )
                })
                .collect());
        }
        let bodies = loop_bodies(boxes, &needed, &used, &onward)?;

        // ---- order -----------------------------------------------------------------------
        // The loops around each box, outermost first: a bigger body holds a smaller one.
        let mut around: HashMap<usize, Vec<usize>> = HashMap::new();
        for &i in &needed {
            let mut loops: Vec<usize> = bodies
                .iter()
                .filter(|(_, body)| body.contains(&i))
                .map(|(l, _)| *l)
                .collect();
            loops.sort_by_key(|l| (std::cmp::Reverse(bodies[l].len()), *l));
            if loops.len() > MAX_NESTING {
                return Err(vec![Problem::at(
                    &boxes[i],
                    format!("Loops can be at most {MAX_NESTING} deep."),
                )]);
            }
            around.insert(i, loops);
        }
        let mut scopes: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for &i in &needed {
            scopes
                .entry(around[&i].last().copied())
                .or_default()
                .push(i);
        }
        let mut orders: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (scope, members) in &scopes {
            let depth = scope.map_or(0, |l| around[&l].len() + 1);
            // What stands for a box in this scope: itself, or the loop here that holds it.
            let stand = |i: usize| -> Option<usize> {
                let loops = &around[&i];
                (scope.is_none_or(|l| loops.contains(&l)))
                    .then(|| loops.get(depth).copied().unwrap_or(i))
            };
            let wires: Vec<(usize, usize)> = used
                .iter()
                .filter(|l| !l.back)
                .filter_map(|l| Some((stand(l.from)?, stand(l.to)?)))
                .filter(|(a, b)| a != b)
                .collect();
            let Some(order) = in_order(boxes, members, &wires) else {
                let at = scope.or_else(|| members.first().copied()).unwrap_or(0);
                return Err(vec![Problem::at(
                    &boxes[at],
                    "A loop here waits for something that waits for the loop.",
                )]);
            };
            orders.insert(*scope, order);
        }

        // ---- the plan, holding only what runs ----------------------------------------------
        let mut kept: Vec<usize> = needed.iter().copied().collect();
        kept.sort_unstable();
        let new: HashMap<usize, usize> =
            kept.iter().enumerate().map(|(n, old)| (*old, n)).collect();
        let renumber = |list: &[usize]| -> Vec<usize> { list.iter().map(|i| new[i]).collect() };
        let nodes = kept
            .iter()
            .map(|&i| Planned {
                node: boxes[i].clone(),
                settings: Settings::of(&boxes[i]),
                sockets: sockets[i].clone().unwrap_or_default(),
                from: used
                    .iter()
                    .filter(|l| l.to == i)
                    .map(|l| (l.input.clone(), (new[&l.from], l.out.clone())))
                    .collect(),
            })
            .collect();
        Ok(Self {
            nodes,
            order: orders.get(&None).map_or_else(Vec::new, |o| renumber(o)),
            bodies: orders
                .iter()
                .filter_map(|(scope, order)| Some((new[&(*scope)?], renumber(order))))
                .collect(),
            forced: forced.iter().filter_map(|i| new.get(i).copied()).collect(),
        })
    }

    /// Every box whose text ends up in box `i`, through any number of wires.
    pub fn feeding(&self, i: usize) -> HashSet<usize> {
        let before: Vec<Vec<usize>> = self
            .nodes
            .iter()
            .map(|n| n.from.values().map(|(from, _)| *from).collect())
            .collect();
        reach(before[i].iter().copied(), &before)
    }
}

/// The boxes of one circle, if there is one.
fn find_circle(needed: &HashSet<usize>, onward: &[Vec<usize>]) -> Option<Vec<usize>> {
    let mut waiting: HashMap<usize, usize> = needed.iter().map(|i| (*i, 0)).collect();
    for i in needed {
        for to in &onward[*i] {
            *waiting.entry(*to).or_default() += 1;
        }
    }
    let mut free: Vec<usize> = waiting
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(i, _)| *i)
        .collect();
    while let Some(i) = free.pop() {
        waiting.remove(&i);
        for to in &onward[i] {
            if let Some(n) = waiting.get_mut(to) {
                *n -= 1;
                if *n == 0 {
                    free.push(*to);
                }
            }
        }
    }
    // What is left is in a circle or behind one. Going backwards inside it ends in the circle.
    let mut at = *waiting.keys().min()?;
    let mut way = Vec::new();
    while !way.contains(&at) {
        way.push(at);
        at = *waiting
            .keys()
            .filter(|i| onward[**i].contains(&at))
            .min()
            .expect("a box left over waits for another one left over");
    }
    let start = way.iter().position(|i| *i == at).unwrap_or(0);
    let mut circle = way.split_off(start);
    circle.reverse();
    Some(circle)
}

/// Each loop's body, checked: nothing in two loops unless one is inside the other, nothing that
/// uses both an item and the finished list, and a result that comes from the body.
fn loop_bodies(
    boxes: &[Node],
    needed: &HashSet<usize>,
    used: &[&Link],
    onward: &[Vec<usize>],
) -> Result<HashMap<usize, HashSet<usize>>, Vec<Problem>> {
    let mut bodies: HashMap<usize, HashSet<usize>> = HashMap::new();
    let mut loops: Vec<usize> = needed
        .iter()
        .copied()
        .filter(|i| boxes[*i].kind == LOOP)
        .collect();
    loops.sort_unstable();
    for &l in &loops {
        let starts = |outs: &[&str]| -> Vec<usize> {
            used.iter()
                .filter(|w| w.from == l && !w.back && outs.contains(&w.out.as_str()))
                .map(|w| w.to)
                .collect()
        };
        let body = reach(starts(&["item", "number"]), onward);
        let later = reach(starts(&["results"]), onward);
        if let Some(both) = body.intersection(&later).min() {
            return Err(vec![Problem::at(
                &boxes[*both],
                format!(
                    "This box uses both one item and the finished list of “{}”. It can only be inside the loop or after it.",
                    title_of(&boxes[l])
                ),
            )]);
        }
        let gives = |out: &str| used.iter().any(|w| w.from == l && w.out == out);
        if gives("results") && !used.iter().any(|w| w.to == l && w.back) {
            return Err(vec![Problem::at(
                &boxes[l],
                "Wire the last box of the loop back into Result, so there are results to pass on.",
            )]);
        }
        for w in used.iter().filter(|w| w.to == l && w.back) {
            let own = w.from == l && w.out != "results";
            if !own && !body.contains(&w.from) {
                return Err(vec![Problem::at(
                    &boxes[l],
                    format!(
                        "Result must come from a box inside the loop. “{}” does not use the loop’s Item.",
                        title_of(&boxes[w.from])
                    ),
                )]);
            }
        }
        bodies.insert(l, body);
    }
    for (n, &a) in loops.iter().enumerate() {
        for &b in &loops[n + 1..] {
            let nested = bodies[&a].contains(&b) || bodies[&b].contains(&a);
            if !nested && let Some(both) = bodies[&a].intersection(&bodies[&b]).min() {
                return Err(vec![Problem::at(
                    &boxes[*both],
                    format!(
                        "This box is inside two loops, “{}” and “{}”, that are not inside each other. Finish one with its Results first.",
                        title_of(&boxes[a]),
                        title_of(&boxes[b])
                    ),
                )]);
            }
        }
    }
    Ok(bodies)
}

/// `members` so that every wire goes forwards. Among boxes that are ready, the one furthest left
/// on the canvas goes first, then the highest. `None` when they wait for each other.
fn in_order(boxes: &[Node], members: &[usize], wires: &[(usize, usize)]) -> Option<Vec<usize>> {
    let mut ranked = members.to_vec();
    ranked.sort_by(|a, b| {
        let at = |i: &usize| (boxes[*i].x, boxes[*i].y);
        let ((ax, ay), (bx, by)) = (at(a), at(b));
        ax.total_cmp(&bx).then(ay.total_cmp(&by)).then(a.cmp(b))
    });
    let rank: HashMap<usize, usize> = ranked.iter().enumerate().map(|(r, i)| (*i, r)).collect();
    let mut waiting: HashMap<usize, usize> = members.iter().map(|i| (*i, 0)).collect();
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    for (a, b) in wires {
        if waiting.contains_key(a) && waiting.contains_key(b) {
            *waiting.get_mut(b)? += 1;
            next.entry(*a).or_default().push(*b);
        }
    }
    let mut ready: BTreeSet<usize> = members
        .iter()
        .filter(|i| waiting[i] == 0)
        .map(|i| rank[i])
        .collect();
    let mut order = Vec::with_capacity(members.len());
    while let Some(first) = ready.pop_first() {
        let i = ranked[first];
        order.push(i);
        for to in next.get(&i).into_iter().flatten() {
            let n = waiting.get_mut(to)?;
            *n -= 1;
            if *n == 0 {
                ready.insert(rank[to]);
            }
        }
    }
    (order.len() == members.len()).then_some(order)
}
