//! Engine-independent behaviour of the neighbour: a point graph and a state machine.
//!
//! This is *our* design, inspired by names found in the original (see `docs/original-notes.md`).
//! It has no rendering or physics: the host feeds it the player's position and noises, and
//! applies the movement it returns. That keeps it testable and reusable in any engine.

pub type V3 = [f32; 3];

fn dist(a: V3, b: V3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointType {
    Empty,
    Important,
    Barricade,
    Room,
    Ambush,
    Start,
}

#[derive(Debug, Clone)]
pub struct Point {
    pub pos: V3,
    pub kind: PointType,
}

#[derive(Debug, Default, Clone)]
pub struct Graph {
    pub points: Vec<Point>,
    edges: Vec<Vec<usize>>,
}

impl Graph {
    pub fn add_point(&mut self, pos: V3, kind: PointType) -> usize {
        self.points.push(Point { pos, kind });
        self.edges.push(Vec::new());
        self.points.len() - 1
    }
    pub fn connect(&mut self, a: usize, b: usize) {
        if !self.edges[a].contains(&b) {
            self.edges[a].push(b);
            self.edges[b].push(a);
        }
    }
    /// Cheapest route by Dijkstra over straight-line edge lengths, never through `Barricade` points
    /// unless the destination is one.
    pub fn path(&self, from: usize, to: usize) -> Option<Vec<usize>> {
        let n = self.points.len();
        let mut best = vec![f32::INFINITY; n];
        let mut prev = vec![usize::MAX; n];
        let mut done = vec![false; n];
        best[from] = 0.0;
        for _ in 0..n {
            let u = (0..n).filter(|i| !done[*i] && best[*i].is_finite()).min_by(|a, b| best[*a].total_cmp(&best[*b]))?;
            if u == to {
                break;
            }
            done[u] = true;
            for &v in &self.edges[u] {
                if self.points[v].kind == PointType::Barricade && v != to {
                    continue;
                }
                let w = best[u] + dist(self.points[u].pos, self.points[v].pos);
                if w < best[v] {
                    best[v] = w;
                    prev[v] = u;
                }
            }
        }
        if !best[to].is_finite() {
            return None;
        }
        let mut p = vec![to];
        while *p.last().unwrap() != from {
            p.push(prev[*p.last().unwrap()]);
        }
        p.reverse();
        Some(p)
    }
    pub fn nearest(&self, pos: V3) -> Option<usize> {
        (0..self.points.len()).min_by(|a, b| dist(self.points[*a].pos, pos).total_cmp(&dist(self.points[*b].pos, pos)))
    }
}

/// Things the neighbour can be busy with at an `Important` point (clip names of the original).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Bath,
    Bed,
    Tv,
    WashFloor,
    WashHands,
    WaterFlowers,
    Training,
}

/// Distance (m) within which a hunting neighbour checks the player's hiding place.
pub const HIDING_CHECK_DIST: f32 = 2.0;

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Standing at a point, thinking about where to go next.
    Idle { left: f32 },
    /// Walking along a route (indices into the graph), `next` is the index into `route`.
    Walk { route: Vec<usize>, next: usize },
    /// Busy with an activity for `left` seconds.
    Doing { activity: Activity, left: f32 },
    /// Going to where a noise came from, then looking around.
    Investigate { target: V3, route: Vec<usize>, next: usize, looking: f32 },
    /// Running after the player.
    Chase { lost_for: f32 },
    /// Looking into the place the player hides in (cupboard / under the bed).
    CheckHiding { spot: Hiding, left: f32 },
}

/// Where the player is hiding right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hiding {
    #[default]
    None,
    Cupboard,
    UnderBed,
}

#[derive(Debug, Clone, Copy)]
pub struct Tuning {
    pub walk_speed: f32,
    pub run_speed: f32,
    pub sight_range: f32,
    /// Cosine of the half field of view.
    pub sight_cos: f32,
    pub hearing_range: f32,
    pub lose_player_after: f32,
    pub activity_time: f32,
}
impl Default for Tuning {
    fn default() -> Self {
        Tuning { walk_speed: 1.6, run_speed: 4.2, sight_range: 12.0, sight_cos: 0.5, hearing_range: 8.0, lose_player_after: 4.0, activity_time: 6.0 }
    }
}

/// What the host tells the neighbour each tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct Senses {
    pub player: V3,
    /// Whether geometry blocks the line between the neighbour's eyes and the player.
    pub player_visible: bool,
    /// A noise made this tick: position and loudness (hearing range multiplier).
    pub noise: Option<(V3, f32)>,
    /// The player's hiding place type and how far (m) the neighbour is from it.
    pub hiding: Hiding,
    pub hiding_dist: f32,
}

#[derive(Debug)]
pub struct Neighbor {
    pub pos: V3,
    pub facing: V3,
    pub state: State,
    pub at: usize,
    pub tune: Tuning,
    pub awareness: awareness::Awareness,
    rng: u64,
}

impl Neighbor {
    pub fn new(graph: &Graph, seed: u64) -> Option<Neighbor> {
        let at = graph.points.iter().position(|p| p.kind == PointType::Start).or(if graph.points.is_empty() { None } else { Some(0) })?;
        Some(Neighbor { pos: graph.points[at].pos, facing: [1.0, 0.0, 0.0], state: State::Idle { left: 1.0 }, at, tune: Tuning::default(), awareness: awareness::Awareness::default(), rng: seed | 1 })
    }

    fn rand(&mut self) -> u64 {
        // xorshift64: deterministic, no dependencies
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// 0 = not seen, up to 1 = clearly seen. The curve (closer = clearer, 0.5..1 inside the cone) is my
    /// approximation; the original's exact formula is not read yet.
    fn visibility(&self, s: &Senses) -> f32 {
        let d = dist(self.pos, s.player);
        if !s.player_visible || d > self.tune.sight_range || d < 1e-3 {
            return 0.0;
        }
        let to = [(s.player[0] - self.pos[0]) / d, (s.player[1] - self.pos[1]) / d, (s.player[2] - self.pos[2]) / d];
        if to[0] * self.facing[0] + to[1] * self.facing[1] + to[2] * self.facing[2] < self.tune.sight_cos {
            return 0.0;
        }
        1.0 - 0.5 * d / self.tune.sight_range
    }

    /// Moves toward `target` by at most `step`; returns true when it arrived.
    fn go(&mut self, target: V3, step: f32) -> bool {
        let d = dist(self.pos, target);
        if d <= step || d < 1e-4 {
            self.pos = target;
            return true;
        }
        let dir = [(target[0] - self.pos[0]) / d, (target[1] - self.pos[1]) / d, (target[2] - self.pos[2]) / d];
        self.facing = dir;
        for i in 0..3 {
            self.pos[i] += dir[i] * step;
        }
        false
    }

    fn pick_destination(&mut self, graph: &Graph) -> Option<Vec<usize>> {
        let candidates: Vec<usize> = (0..graph.points.len())
            .filter(|i| *i != self.at && matches!(graph.points[*i].kind, PointType::Important | PointType::Room))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let to = candidates[(self.rand() % candidates.len() as u64) as usize];
        graph.path(self.at, to)
    }

    fn pick_activity(&mut self) -> Activity {
        const ALL: [Activity; 7] = [Activity::Bath, Activity::Bed, Activity::Tv, Activity::WashFloor, Activity::WashHands, Activity::WaterFlowers, Activity::Training];
        ALL[(self.rand() % ALL.len() as u64) as usize]
    }

    pub fn step(&mut self, dt: f32, graph: &Graph, senses: &Senses) {
        let vis = self.visibility(senses);
        self.awareness.update(dt, vis);
        let sees = vis > 0.0;
        use awareness::Level;
        // Alert (Attack) always wins; Suspicious (Hunt) goes to where the player was seen.
        if self.awareness.level == Level::Alert {
            if !matches!(self.state, State::Chase { .. }) {
                self.state = State::Chase { lost_for: 0.0 };
            }
        } else if self.awareness.level == Level::Suspicious {
            if !matches!(self.state, State::Chase { .. } | State::Investigate { .. }) {
                if let (Some(from), Some(to)) = (graph.nearest(self.pos), graph.nearest(senses.player)) {
                    let route = graph.path(from, to).unwrap_or_default();
                    self.state = State::Investigate { target: senses.player, route, next: 0, looking: 2.0 };
                }
            }
        } else if let Some((at, loud)) = senses.noise {
            let heard = dist(self.pos, at) <= self.tune.hearing_range * loud.max(0.0);
            let busy_chasing = matches!(self.state, State::Chase { .. });
            if heard && !busy_chasing {
                if let (Some(from), Some(to)) = (graph.nearest(self.pos), graph.nearest(at)) {
                    let route = graph.path(from, to).unwrap_or_default();
                    self.state = State::Investigate { target: at, route, next: 0, looking: 2.0 };
                }
            }
        }

        // Hunting and standing close to the place the player hides in: he looks inside it (original: the
        // Hunt behaviour switches to InsideCupboard / UnderBed when the spot is within ~2 m).
        if senses.hiding != Hiding::None
            && senses.hiding_dist < HIDING_CHECK_DIST
            && matches!(self.state, State::Investigate { .. } | State::Chase { .. })
        {
            self.state = State::CheckHiding { spot: senses.hiding, left: 2.5 };
        }

        let state = std::mem::replace(&mut self.state, State::Idle { left: 0.0 });
        self.state = match state {
            State::Idle { left } => {
                let left = left - dt;
                if left > 0.0 {
                    State::Idle { left }
                } else {
                    match self.pick_destination(graph) {
                        Some(route) => State::Walk { route, next: 1 },
                        None => State::Idle { left: 1.0 },
                    }
                }
            }
            State::Walk { route, mut next } => {
                if next >= route.len() {
                    self.at = *route.last().unwrap_or(&self.at);
                    if graph.points[self.at].kind == PointType::Important {
                        let a = self.pick_activity();
                        State::Doing { activity: a, left: self.tune.activity_time }
                    } else {
                        State::Idle { left: 2.0 }
                    }
                } else {
                    if self.go(graph.points[route[next]].pos, self.tune.walk_speed * dt) {
                        self.at = route[next];
                        next += 1;
                    }
                    State::Walk { route, next }
                }
            }
            State::Doing { activity, left } => {
                let left = left - dt;
                if left > 0.0 { State::Doing { activity, left } } else { State::Idle { left: 1.0 } }
            }
            State::Investigate { target, route, mut next, looking } => {
                if next < route.len() {
                    if self.go(graph.points[route[next]].pos, self.tune.walk_speed * 1.4 * dt) {
                        self.at = route[next];
                        next += 1;
                    }
                    State::Investigate { target, route, next, looking }
                } else if !self.go(target, self.tune.walk_speed * 1.4 * dt) {
                    State::Investigate { target, route, next, looking }
                } else if looking - dt > 0.0 {
                    State::Investigate { target, route, next, looking: looking - dt }
                } else {
                    State::Idle { left: 0.5 }
                }
            }
            State::CheckHiding { spot, left } => {
                let left = left - dt;
                if senses.hiding != spot {
                    // he lost the spot or the player moved: back to the hunt
                    State::Investigate { target: senses.player, route: Vec::new(), next: 0, looking: 2.0 }
                } else if left > 0.0 {
                    State::CheckHiding { spot, left }
                } else {
                    // opens it and finds the player
                    State::Chase { lost_for: 0.0 }
                }
            }
            State::Chase { lost_for } => {
                if sees {
                    self.go(senses.player, self.tune.run_speed * dt);
                    State::Chase { lost_for: 0.0 }
                } else {
                    let lost = lost_for + dt;
                    // keep running to the last place the player was seen for a moment
                    self.go(senses.player, self.tune.run_speed * dt * 0.5);
                    if lost >= self.tune.lose_player_after { State::Idle { left: 1.0 } } else { State::Chase { lost_for: lost } }
                }
            }
        };
        if let Some(p) = graph.nearest(self.pos) {
            if dist(graph.points[p].pos, self.pos) < 0.05 {
                self.at = p;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// start --- tv(important) --- hall(room) --- bath(important); a barricaded shortcut start--bath.
    fn house() -> Graph {
        let mut g = Graph::default();
        let s = g.add_point([0.0, 0.0, 0.0], PointType::Start);
        let tv = g.add_point([4.0, 0.0, 0.0], PointType::Important);
        let hall = g.add_point([8.0, 0.0, 0.0], PointType::Room);
        let bath = g.add_point([12.0, 0.0, 0.0], PointType::Important);
        let b = g.add_point([6.0, 3.0, 0.0], PointType::Barricade);
        g.connect(s, tv);
        g.connect(tv, hall);
        g.connect(hall, bath);
        g.connect(s, b);
        g.connect(b, bath);
        g
    }

    #[test]
    fn routes_avoid_barricades() {
        let g = house();
        assert_eq!(g.path(0, 3).unwrap(), vec![0, 1, 2, 3]);
        assert!(g.path(0, 4).is_some(), "a barricade can still be a destination");
        let mut lonely = Graph::default();
        let a = lonely.add_point([0.0; 3], PointType::Start);
        let b = lonely.add_point([5.0, 0.0, 0.0], PointType::Room);
        assert!(lonely.path(a, b).is_none());
    }

    #[test]
    fn walks_to_important_point_and_does_an_activity() {
        let g = house();
        let mut n = Neighbor::new(&g, 7).unwrap();
        let far = Senses { player: [100.0, 0.0, 0.0], player_visible: false, noise: None, ..Default::default() };
        let mut did = false;
        for _ in 0..4000 {
            n.step(0.05, &g, &far);
            if matches!(n.state, State::Doing { .. }) {
                did = true;
                break;
            }
        }
        assert!(did, "no activity after 200 simulated seconds");
        assert_eq!(g.points[n.at].kind, PointType::Important);
    }

    #[test]
    fn noise_makes_him_investigate_and_then_he_goes_back_to_routine() {
        let g = house();
        let mut n = Neighbor::new(&g, 3).unwrap();
        let quiet = Senses { player: [100.0, 0.0, 0.0], player_visible: false, noise: None, ..Default::default() };
        let bang = Senses { noise: Some(([6.0, 0.0, 0.0], 1.0)), ..quiet };
        n.step(0.05, &g, &bang);
        assert!(matches!(n.state, State::Investigate { .. }));
        for _ in 0..2000 {
            n.step(0.05, &g, &quiet);
        }
        assert!(!matches!(n.state, State::Investigate { .. }));
    }

    #[test]
    fn far_noise_is_ignored() {
        let g = house();
        let mut n = Neighbor::new(&g, 3).unwrap();
        let s = Senses { player: [100.0, 0.0, 0.0], player_visible: false, noise: Some(([90.0, 0.0, 0.0], 1.0)), ..Default::default() };
        n.step(0.05, &g, &s);
        assert!(!matches!(n.state, State::Investigate { .. }));
    }

    #[test]
    fn hunting_neighbor_checks_cupboard_when_close() {
        let g = house();
        let mut n = Neighbor::new(&g, 5).unwrap();
        n.facing = [1.0, 0.0, 0.0];
        let far = Senses { player: [11.0, 0.0, 0.0], player_visible: true, ..Default::default() };
        n.step(0.05, &g, &far);
        let hide = Senses { player: [3.0, 0.0, 0.0], player_visible: false, hiding: Hiding::Cupboard, hiding_dist: 1.5, ..Default::default() };
        n.step(0.05, &g, &hide);
        assert!(matches!(n.state, State::CheckHiding { .. }));
    }

    #[test]
    fn far_sighting_is_hunt_first_then_attack() {
        let g = house();
        let mut n = Neighbor::new(&g, 5).unwrap();
        n.facing = [1.0, 0.0, 0.0];
        let far = Senses { player: [11.0, 0.0, 0.0], player_visible: true, noise: None, ..Default::default() };
        n.step(0.05, &g, &far);
        assert!(matches!(n.state, State::Investigate { .. }));
        for _ in 0..30 {
            n.step(0.05, &g, &far);
        }
        assert!(matches!(n.state, State::Chase { .. }));
    }

    #[test]
    fn sees_player_in_front_and_chases_then_gives_up() {
        let g = house();
        let mut n = Neighbor::new(&g, 5).unwrap();
        n.facing = [1.0, 0.0, 0.0];
        let seen = Senses { player: [6.0, 0.0, 0.0], player_visible: true, noise: None, ..Default::default() };
        n.step(0.05, &g, &seen);
        assert!(matches!(n.state, State::Chase { .. }));
        // behind a wall, far away: after the timeout he returns to routine
        let hidden = Senses { player: [60.0, 0.0, 0.0], player_visible: false, noise: None, ..Default::default() };
        for _ in 0..400 {
            n.step(0.05, &g, &hidden);
        }
        assert!(!matches!(n.state, State::Chase { .. }));
    }

    #[test]
    fn does_not_see_behind_his_back() {
        let g = house();
        let mut n = Neighbor::new(&g, 5).unwrap();
        n.facing = [-1.0, 0.0, 0.0];
        let s = Senses { player: [6.0, 0.0, 0.0], player_visible: true, noise: None, ..Default::default() };
        n.step(0.05, &g, &s);
        assert!(!matches!(n.state, State::Chase { .. }));
    }

    #[test]
    fn same_seed_same_behaviour() {
        let g = house();
        let run = |seed| {
            let mut n = Neighbor::new(&g, seed).unwrap();
            let far = Senses { player: [100.0, 0.0, 0.0], player_visible: false, noise: None, ..Default::default() };
            for _ in 0..1500 {
                n.step(0.05, &g, &far);
            }
            (n.pos, format!("{:?}", n.state))
        };
        assert_eq!(run(11), run(11));
    }
}

/// How aware the neighbour is of the player. Behaviour read from the original's per-tick check
/// (described here in my own words): a "visibility" number in 0..=1 says how much of the player the
/// neighbour currently sees. Three levels follow from it, matching the modes Idle / Hunt / Attack.
pub mod awareness {
    /// Visibility above this jumps straight to `Alert` (measured from the original's constant).
    pub const ALERT_AT: f32 = 0.64;
    /// Seconds of continuous suspicion after which the neighbour becomes alert anyway.
    pub const SUSPICION_LIMIT: f32 = 1.0;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub enum Level {
        /// Idle: calm, doing his routine.
        #[default]
        Calm,
        /// Hunt: saw something, looking for the player.
        Suspicious,
        /// Attack: chasing.
        Alert,
    }

    #[derive(Debug, Clone, Copy, Default)]
    pub struct Awareness {
        pub level: Level,
        pub timer: f32,
    }

    impl Awareness {
        pub fn update(&mut self, dt: f32, visibility: f32) {
            match self.level {
                Level::Calm => {
                    if visibility > ALERT_AT {
                        self.level = Level::Alert;
                    } else if visibility > 0.0 {
                        self.level = Level::Suspicious;
                    }
                }
                Level::Suspicious => {
                    self.timer += dt;
                    if visibility <= 0.0 {
                        self.level = Level::Calm;
                    } else if self.timer > SUSPICION_LIMIT || visibility > ALERT_AT {
                        self.level = Level::Alert;
                    }
                }
                Level::Alert => {
                    if visibility <= 0.0 {
                        self.level = Level::Calm;
                    }
                }
            }
            if self.level != Level::Suspicious {
                self.timer = 0.0;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn levels() {
            let mut a = Awareness::default();
            a.update(0.1, 0.3);
            assert_eq!(a.level, Level::Suspicious);
            a.update(0.5, 0.3);
            assert_eq!(a.level, Level::Suspicious);
            a.update(0.6, 0.3);
            assert_eq!(a.level, Level::Alert);
            a.update(0.1, 0.0);
            assert_eq!(a.level, Level::Calm);
            a.update(0.1, 0.9);
            assert_eq!(a.level, Level::Alert);
        }
    }
}
