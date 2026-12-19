//! Pure, per-output workspace partitioning. Workspace eligibility, native
//! compositor actions, and conversion from dispatcher arguments belong to the adapter.

use std::collections::{BTreeMap, BTreeSet};

pub type Workspace = i64;
pub type Id = u64;
pub type Result<T = ()> = std::result::Result<T, &'static str>;
pub type Renumbering = [(Workspace, Workspace)];
pub const MAX_TILES: usize = 3;
const MAX_HISTORY: usize = 64;
pub const DEFAULT_MINIMUM: f64 = 240.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Box {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Box {
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    fn valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub id: Id,
    pub workspace: Workspace,
    pub width: f64,
    pub history: Vec<Workspace>,
}

impl Tile {
    fn remember_current(&mut self) {
        let workspace = self.workspace;
        self.history.retain(|&w| w != workspace);
        self.history.insert(0, workspace);
        self.history.truncate(MAX_HISTORY);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub output: Box,
    pub minimum: f64,
    pub tiles: Vec<Tile>,
    pub focused: Id,
    pub next_id: Id,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Activation {
    #[default]
    Focus,
    Swap,
}

// Internal stateless adapter. The compositor owns its State value and all native
// side effects; Rust imports a checked copy and returns a committed snapshot.
mod bridge {
    use super::*;

    // Mirror Operation in rust_tiles_model.hpp; accept the wire tag as an integer.
    const INIT: u32 = 0;
    const ADD: u32 = 1;
    const RESIZE: u32 = 2;
    const RESIZE_PAIR: u32 = 3;
    const REMOVE: u32 = 4;
    const FOCUS: u32 = 5;
    const ACTIVATE: u32 = 6;
    const GEOMETRY: u32 = 7;
    const RESTORE: u32 = 8;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TileSnapshot {
        id: Id,
        workspace: Workspace,
        width: f64,
        history_count: u32,
        history: [Workspace; MAX_HISTORY],
    }

    #[repr(C)]
    struct Snapshot {
        output: Box,
        minimum: f64,
        focused: Id,
        next_id: Id,
        generation: u64,
        tile_count: u32,
        tiles: [TileSnapshot; MAX_TILES],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Request {
        operation: u32,
        flags: u32,
        direction: i32,
        workspace: Workspace,
        index_or_generation: u64,
        width_or_minimum: f64,
        output: Box,
    }

    #[repr(C)]
    struct Error {
        bytes: [u8; 96],
    }

    impl Snapshot {
        fn decode(&self) -> Result<State> {
            let records = self
                .tiles
                .get(..self.tile_count as usize)
                .ok_or("invalid tile snapshot count")?;
            let mut tiles = Vec::with_capacity(records.len());
            for record in records {
                let history = record
                    .history
                    .get(..record.history_count as usize)
                    .ok_or("invalid tile history count")?;
                tiles.push(Tile {
                    id: record.id,
                    workspace: record.workspace,
                    width: record.width,
                    history: history.to_vec(),
                });
            }
            Ok(State {
                output: self.output,
                minimum: self.minimum,
                tiles,
                focused: self.focused,
                next_id: self.next_id,
                generation: self.generation,
            })
        }

        fn encode(state: &State) -> Self {
            let mut tiles = [TileSnapshot {
                id: 0,
                workspace: 0,
                width: 0.0,
                history_count: 0,
                history: [0; MAX_HISTORY],
            }; MAX_TILES];
            for (record, tile) in tiles.iter_mut().zip(&state.tiles) {
                record.id = tile.id;
                record.workspace = tile.workspace;
                record.width = tile.width;
                record.history_count = tile.history.len() as u32;
                record.history[..tile.history.len()].copy_from_slice(&tile.history);
            }
            Self {
                output: state.output,
                minimum: state.minimum,
                focused: state.focused,
                next_id: state.next_id,
                generation: state.generation,
                tile_count: state.tiles.len() as u32,
                tiles,
            }
        }
    }

    fn mutate(snapshot: &Snapshot, request: &Request, restore: Option<&Snapshot>) -> Result<Model> {
        let r = request;
        if r.operation == INIT {
            return Model::new(r.output, r.workspace, r.width_or_minimum);
        }
        let state = snapshot.decode()?;
        if !Model::valid(&state) {
            return Err("invalid tile snapshot");
        }
        let mut model = Model { state };
        match r.operation {
            ADD if r.flags <= 3 => model.add(
                r.workspace,
                (r.flags & 1 != 0).then_some(r.width_or_minimum),
                r.flags & 2 != 0,
            ),
            RESIZE => model.resize(r.width_or_minimum, r.direction),
            RESIZE_PAIR => model.resize_pair(
                usize::try_from(r.index_or_generation).map_err(|_| "invalid divider")?,
                r.width_or_minimum,
            ),
            REMOVE => model.remove(),
            FOCUS => model.focus(r.direction),
            ACTIVATE if r.flags <= 1 => model.activate(
                r.workspace,
                if r.flags == 0 {
                    Activation::Focus
                } else {
                    Activation::Swap
                },
            ),
            GEOMETRY => model.geometry(r.output, r.width_or_minimum),
            RESTORE => model.restore(
                &restore.ok_or("missing tile restore snapshot")?.decode()?,
                r.index_or_generation,
            ),
            _ => Err("invalid tile operation"),
        }?;
        Ok(model)
    }

    // SAFETY: Required pointers must reference initialized, properly aligned wire
    // values; snapshot and error must be exclusive. Restore may be null.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn hymission_rust_tiles_mutate(
        snapshot: *mut Snapshot,
        request: *const Request,
        restore: *const Snapshot,
        error: *mut Error,
    ) -> u32 {
        // SAFETY: C++ lends initialized, non-overlapping wire values for the call.
        let (snapshot, request, restore, error) =
            unsafe { (&mut *snapshot, &*request, restore.as_ref(), &mut *error) };
        match mutate(snapshot, request, restore) {
            Ok(model) => {
                if request.operation == INIT || model.state().generation != snapshot.generation {
                    *snapshot = Snapshot::encode(model.state());
                }
                0
            }
            Err(message) => {
                let count = message.len().min(error.bytes.len());
                error.bytes[..count].copy_from_slice(&message.as_bytes()[..count]);
                count as u32
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn transaction_round_trip() {
        fn call(wire: &mut Snapshot, request: Request, restore: Option<&Snapshot>) -> String {
            let mut error = Error { bytes: [0; 96] };
            let restore = restore.map_or(std::ptr::null(), |saved| saved as *const Snapshot);
            let count = unsafe { hymission_rust_tiles_mutate(wire, &request, restore, &mut error) };
            std::str::from_utf8(&error.bytes[..count as usize])
                .unwrap()
                .into()
        }

        let output = Box {
            width: 1200.0,
            height: 800.0,
            ..Box::default()
        };
        let mut wire = Snapshot::encode(Model::new(output, 99, DEFAULT_MINIMUM).unwrap().state());
        assert_eq!(
            call(
                &mut wire,
                Request {
                    operation: INIT,
                    workspace: 1,
                    output,
                    width_or_minimum: DEFAULT_MINIMUM,
                    ..Request::default()
                },
                None
            ),
            ""
        );
        assert_eq!(wire.generation, 1);
        assert_eq!(
            call(
                &mut wire,
                Request {
                    operation: ADD,
                    workspace: 2,
                    ..Request::default()
                },
                None
            ),
            ""
        );
        assert_eq!(wire.generation, 2);
        assert_eq!(
            call(
                &mut wire,
                Request {
                    operation: FOCUS,
                    direction: 1,
                    ..Request::default()
                },
                None
            ),
            ""
        );
        assert_eq!(wire.generation, 2);
        assert_eq!(
            call(
                &mut wire,
                Request {
                    operation: ACTIVATE,
                    workspace: 3,
                    ..Request::default()
                },
                None
            ),
            ""
        );
        let before = wire.decode().unwrap();
        assert_eq!(before.tiles[1].history, [2]);
        let mut saved = Snapshot::encode(&before);
        assert_eq!(
            call(
                &mut wire,
                Request {
                    operation: RESIZE_PAIR,
                    width_or_minimum: 500.0,
                    ..Request::default()
                },
                None
            ),
            ""
        );
        let changed = wire.decode().unwrap();
        assert_eq!(changed.generation, before.generation + 1);
        let restore = Request {
            operation: RESTORE,
            index_or_generation: changed.generation,
            ..Request::default()
        };
        saved.tiles[1].history_count = (MAX_HISTORY + 1) as u32;
        assert_eq!(
            call(&mut wire, restore, Some(&saved)),
            "invalid tile history count"
        );
        assert_eq!(wire.decode().unwrap(), changed);
        saved.tiles[1].history_count = 1;
        assert_eq!(call(&mut wire, restore, Some(&saved)), "");
        assert_eq!(
            wire.decode().unwrap(),
            State {
                generation: changed.generation + 1,
                ..before
            }
        );
    }
}

/// Validates each draft before publishing it, advancing the generation only on change.
#[derive(Debug)]
pub struct Model {
    state: State,
}

impl Model {
    pub fn new(output: Box, initial: Workspace, minimum: f64) -> Result<Self> {
        let state = State {
            output,
            minimum,
            tiles: vec![Tile {
                id: 1,
                workspace: initial,
                width: output.width,
                history: vec![],
            }],
            focused: 1,
            next_id: 2,
            generation: 1,
        };
        if !Self::valid(&state) {
            return Err("invalid tile geometry or workspace");
        }
        Ok(Self { state })
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn valid(s: &State) -> bool {
        if !s.output.valid()
            || !s.minimum.is_finite()
            || s.minimum <= 0.0
            || s.tiles.is_empty()
            || s.tiles.len() > MAX_TILES
        {
            return false;
        }
        let mut sum = 0.0;
        for (i, t) in s.tiles.iter().enumerate() {
            if t.id == 0
                || t.id >= s.next_id
                || t.workspace == 0
                || t.history.len() > MAX_HISTORY
                || !t.width.is_finite()
                || t.width <= 0.0
                || (s.tiles.len() > 1 && t.width + 1e-7 < s.minimum)
                || s.tiles[..i]
                    .iter()
                    .any(|other| other.id == t.id || other.workspace == t.workspace)
            {
                return false;
            }
            sum += t.width;
        }
        s.tiles.iter().any(|t| t.id == s.focused)
            && (sum - s.output.width).abs() <= 1e-7_f64.max(s.output.width * 1e-10)
    }

    fn publish(&mut self, mut draft: State) -> Result {
        if !Self::valid(&draft) {
            return Err("invalid tile transaction");
        }
        if draft != self.state {
            draft.generation = self
                .state
                .generation
                .checked_add(1)
                .ok_or("tile generation exhausted")?;
            self.state = draft;
        }
        Ok(())
    }

    pub fn index(&self, id: Id) -> Option<usize> {
        self.state.tiles.iter().position(|t| t.id == id)
    }

    fn focused_index(&self) -> usize {
        self.index(self.state.focused).expect("validated focus")
    }

    pub fn presented(&self, workspace: Workspace) -> Option<usize> {
        self.state
            .tiles
            .iter()
            .position(|t| t.workspace == workspace)
    }

    pub fn add(&mut self, workspace: Workspace, width: Option<f64>, before: bool) -> Result {
        if self.state.tiles.len() >= MAX_TILES {
            return Err("at most three tiles per monitor");
        }
        if workspace == 0 || self.presented(workspace).is_some() {
            return Err("new tile requires an unpresented workspace");
        }
        let mut s = self.state.clone();
        let i = self.focused_index();
        let amount = width.unwrap_or(s.tiles[i].width / 2.0);
        if !amount.is_finite() || amount < s.minimum || s.tiles[i].width - amount < s.minimum {
            return Err("not enough width for two tiles");
        }
        s.tiles[i].width -= amount;
        s.focused = s.next_id;
        s.next_id = s.next_id.checked_add(1).ok_or("tile IDs exhausted")?;
        s.tiles.insert(
            if before { i } else { i + 1 },
            Tile {
                id: s.focused,
                workspace,
                width: amount,
                history: vec![],
            },
        );
        self.publish(s)
    }

    pub fn resize(&mut self, width: f64, neighbor: i32) -> Result {
        let n = self.state.tiles.len();
        if n == 1 {
            return Err("a single tile occupies the full monitor");
        }
        let i = self.focused_index();
        let j = match neighbor {
            0 if i + 1 < n => i + 1,
            0 | -1 if i > 0 => i - 1,
            1 if i + 1 < n => i + 1,
            _ => return Err("no adjacent tile"),
        };
        self.resize_adjacent(i, j, width)
    }

    pub fn resize_pair(&mut self, left: usize, left_width: f64) -> Result {
        if left >= self.state.tiles.len() - 1 {
            return Err("invalid divider");
        }
        self.resize_adjacent(left, left + 1, left_width)
    }

    fn resize_adjacent(&mut self, i: usize, j: usize, width: f64) -> Result {
        let mut s = self.state.clone();
        let remainder = s.tiles[i].width + s.tiles[j].width - width;
        if !width.is_finite() || width < s.minimum || remainder < s.minimum {
            return Err("tile minimum width exceeded");
        }
        s.tiles[i].width = width;
        s.tiles[j].width = remainder;
        self.publish(s)
    }

    pub fn remove(&mut self) -> Result {
        if self.state.tiles.len() == 1 {
            return Err("cannot remove the last tile");
        }
        let mut s = self.state.clone();
        let i = self.focused_index();
        let j = if i == 0 { 1 } else { i - 1 };
        s.focused = s.tiles[j].id;
        let removed_width = s.tiles[i].width;
        s.tiles[j].width += removed_width;
        s.tiles.remove(i);
        self.publish(s)
    }

    pub fn focus(&mut self, step: i32) -> Result {
        if step != -1 && step != 1 {
            return Err("direction must be left or right");
        }
        let i = (self.focused_index() as i32 + step) as usize;
        if let Some(tile) = self.state.tiles.get(i) {
            let mut s = self.state.clone();
            s.focused = tile.id;
            self.publish(s)?;
        }
        Ok(())
    }

    pub fn activate(&mut self, workspace: Workspace, policy: Activation) -> Result {
        if workspace == 0 {
            return Err("invalid workspace");
        }
        let i = self.focused_index();
        let current = self.state.tiles[i].workspace;
        if workspace == current {
            return Ok(());
        }
        let mut s = self.state.clone();
        match self.presented(workspace) {
            Some(j) if policy == Activation::Focus => s.focused = s.tiles[j].id,
            Some(j) => {
                s.tiles[i].remember_current();
                s.tiles[j].remember_current();
                s.tiles[i].workspace = workspace;
                s.tiles[j].workspace = current;
            }
            None => {
                s.tiles[i].remember_current();
                s.tiles[i].workspace = workspace;
            }
        }
        self.publish(s)
    }

    pub fn geometry(&mut self, output: Box, minimum: f64) -> Result {
        if !output.valid() || !minimum.is_finite() || minimum <= 0.0 {
            return Err("invalid output geometry");
        }
        if output == self.state.output && minimum == self.state.minimum {
            return Ok(());
        }
        let mut s = self.state.clone();
        while s.tiles.len() > 1 && output.width < s.tiles.len() as f64 * minimum {
            let i = s
                .tiles
                .iter()
                .position(|t| t.id != s.focused)
                .expect("multiple tiles");
            s.tiles.remove(i);
        }
        let n = s.tiles.len();
        if n == 1 {
            s.tiles[0].width = output.width;
        } else {
            let old_width: f64 = s.tiles.iter().map(|t| t.width).sum();
            let available = output.width - n as f64 * minimum;
            let mut remaining = output.width;
            for (i, t) in s.tiles.iter_mut().enumerate() {
                t.width = if i + 1 == n {
                    remaining
                } else {
                    minimum + available * t.width / old_width
                };
                remaining -= t.width;
            }
        }
        s.output = output;
        s.minimum = minimum;
        self.publish(s)
    }

    pub fn restore(&mut self, snapshot: &State, expected_generation: u64) -> Result {
        if expected_generation != self.state.generation || snapshot.next_id != self.state.next_id {
            return Err("stale tile transaction");
        }
        let mut s = snapshot.clone();
        s.generation = self.state.generation;
        self.publish(s)
    }

    pub fn tile_box(&self, i: usize) -> Box {
        let Some(tile) = self.state.tiles.get(i) else {
            return Box::default();
        };
        let mut b = self.state.output;
        for preceding in &self.state.tiles[..i] {
            b.x += preceding.width;
        }
        b.width = tile.width;
        b
    }

    pub fn at(&self, x: f64, y: f64) -> Option<usize> {
        (0..self.state.tiles.len()).find(|&i| self.tile_box(i).contains(x, y))
    }

    pub fn pixel_edges(&self, scale: f64) -> Vec<i32> {
        let physical_width = self.state.output.width * scale;
        if !scale.is_finite() || scale <= 0.0 || physical_width > f64::from(i32::MAX) {
            return vec![];
        }
        let mut edges = vec![0];
        let mut x = 0.0;
        for tile in &self.state.tiles {
            x += tile.width;
            edges.push((x * scale).round() as i32);
        }
        *edges.last_mut().expect("initial edge") = physical_width.round() as i32;
        edges
    }

    pub fn previous(&self) -> Option<Workspace> {
        let tile = &self.state.tiles[self.focused_index()];
        tile.history.iter().copied().find(|&w| w != tile.workspace)
    }
}

fn renumbered_id(workspace: Workspace, changes: &Renumbering) -> Workspace {
    changes
        .iter()
        .find(|&&(old, _)| old == workspace)
        .map_or(workspace, |&(_, new)| new)
}

/// Applies ID changes simultaneously to displayed workspaces and their histories.
pub fn renumbered(mut state: State, changes: &Renumbering) -> State {
    for tile in &mut state.tiles {
        tile.workspace = renumbered_id(tile.workspace, changes);
        for entry in &mut tile.history {
            *entry = renumbered_id(*entry, changes);
        }
    }
    state
}

/// One ownership table per physical output, shared by presentation and navigation.
#[derive(Debug, Default)]
pub struct Ownership {
    homes: BTreeMap<Workspace, Id>,
    order: Vec<Id>,
}

impl Ownership {
    pub fn owner(&self, state: &State, workspace: Workspace) -> Id {
        if let Some(tile) = state.tiles.iter().find(|t| t.workspace == workspace) {
            return tile.id;
        }
        if let Some(&id) = self.homes.get(&workspace) {
            if state.tiles.iter().any(|t| t.id == id) {
                return id;
            }
        }
        state.tiles.first().map_or(0, |t| t.id)
    }

    pub fn claim(&mut self, workspace: Workspace, tile: Id) {
        self.homes.insert(workspace, tile);
    }

    pub fn forget(&mut self, workspace: Workspace) {
        self.homes.remove(&workspace);
    }

    pub fn renumber(&mut self, changes: &Renumbering) {
        self.homes = self
            .homes
            .iter()
            .map(|(&w, &id)| (renumbered_id(w, changes), id))
            .collect();
    }

    pub fn sync(&mut self, state: &State) {
        let Some(first) = state.tiles.first() else {
            self.order.clear();
            self.homes.clear();
            return;
        };
        let survives = |&id: &Id| state.tiles.iter().any(|tile| tile.id == id);
        for id in self.homes.values_mut() {
            if survives(id) {
                continue;
            }
            // Merge into the nearest surviving tile to the left, otherwise right.
            let i = self
                .order
                .iter()
                .position(|&old| old == *id)
                .unwrap_or(self.order.len());
            *id = self.order[..i]
                .iter()
                .rev()
                .chain(&self.order[i..])
                .copied()
                .find(survives)
                .unwrap_or(first.id);
        }
        self.order.clear();
        for tile in &state.tiles {
            self.order.push(tile.id);
            self.claim(tile.workspace, tile.id);
        }
    }

    pub fn previous(&self, state: &State, id: Id, alive: &[Workspace]) -> Option<Workspace> {
        let tile = state.tiles.iter().find(|tile| tile.id == id)?;
        tile.history
            .iter()
            .copied()
            .find(|&w| w != tile.workspace && self.owner(state, w) == id && alive.contains(&w))
    }
}

/// Recognizes the relative syntax family even if its numeric payload is malformed.
pub fn relative_selector(selector: &str) -> bool {
    selector == "next"
        || matches!(
            selector.as_bytes(),
            [b'+' | b'-', ..] | [b'm' | b'r' | b'e', b'+' | b'-' | b'~', ..]
        )
}

/// Selects from existing owned workspaces in adapter-provided order. Positive
/// nonwrapping overflow allocates beyond the highest owned numbered workspace.
pub fn relative_target(
    selector: &str,
    current: i64,
    ordered: &[i64],
    unavailable: &BTreeSet<i64>,
) -> Option<i64> {
    if !relative_selector(selector) || ordered.is_empty() {
        return None;
    }
    let (wrap, absolute, number) = match selector.as_bytes() {
        [prefix @ (b'm' | b'e' | b'r'), b'~', ..] => (*prefix != b'r', true, &selector[2..]),
        [prefix @ (b'm' | b'e' | b'r'), ..] => (*prefix != b'r', false, &selector[1..]),
        _ => (
            false,
            false,
            if selector == "next" { "1" } else { selector },
        ),
    };
    let number = strip_plus(number)?;
    let offset = i128::from(number.parse::<i64>().ok()?);
    let limit = i128::from(u32::MAX);
    if !(-limit..=limit).contains(&offset) || (absolute && !wrap && offset <= 0) {
        return None;
    }
    let position = ordered.iter().position(|&w| w == current)? as i128;
    let count = ordered.len() as i128;
    let index = if absolute {
        offset - 1
    } else {
        position + offset
    };
    if wrap {
        let index = if absolute {
            index.clamp(0, count - 1)
        } else {
            index.rem_euclid(count)
        };
        return Some(ordered[index as usize]);
    }
    if index < count {
        return Some(ordered[index.max(0) as usize]);
    }
    let last = ordered.iter().copied().max()?.max(0);
    let mut result = i128::from(last) + index - count + 1;
    for &blocked in unavailable.range((std::ops::Bound::Excluded(last), std::ops::Bound::Unbounded))
    {
        if i128::from(blocked) > result || result > limit {
            break;
        }
        result += 1;
    }
    (result <= limit).then_some(result as i64)
}

// Unlike Rust's parsers, from_chars does not allow a leading plus. The C++
// dispatcher strips exactly one before parsing (and so also accepts "+-1").
fn strip_plus(number: &str) -> Option<&str> {
    let number = number.strip_prefix('+').unwrap_or(number);
    (!number.starts_with('+')).then_some(number)
}

pub fn length(value: &str, total: f64, delta: bool) -> Result<f64> {
    if !total.is_finite() || total <= 0.0 {
        return Err("invalid length");
    }
    let (number, percent) = if let Some(number) = value.strip_suffix('%') {
        (number, true)
    } else {
        (value.strip_suffix("px").unwrap_or(value), false)
    };
    let raw = strip_plus(number).ok_or("invalid length")?;
    let n: f64 = raw.parse().map_err(|_| "invalid length")?;
    // from_chars rejects nonzero values rounded all the way down to zero.
    let underflow = n == 0.0
        && raw
            .bytes()
            .take_while(|&b| b != b'e' && b != b'E')
            .any(|b| matches!(b, b'1'..=b'9'));
    if !n.is_finite() || underflow || (!delta && n <= 0.0) {
        return Err("invalid length");
    }
    let result = if percent { n * total / 100.0 } else { n };
    if !result.is_finite() {
        return Err("length overflow");
    }
    Ok(result)
}

#[derive(Debug)]
pub struct DividerDrag {
    initial: State,
    left: usize,
    x: f64,
    generation: u64,
}

impl DividerDrag {
    pub fn begin(model: &Model, left: usize, pointer_x: f64) -> Result<Self> {
        let state = model.state();
        if left >= state.tiles.len() - 1 || !pointer_x.is_finite() {
            return Err("invalid divider start");
        }
        Ok(Self {
            initial: state.clone(),
            left,
            x: pointer_x,
            generation: state.generation,
        })
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn update(&mut self, model: &mut Model, pointer_x: f64) -> Result {
        if model.state().generation != self.generation || !pointer_x.is_finite() {
            return Err("stale divider interaction");
        }
        let a = self.initial.tiles[self.left].width;
        let b = self.initial.tiles[self.left + 1].width;
        let minimum = self.initial.minimum;
        let maximum = a + b - minimum;
        if maximum < minimum {
            return Err("tile minimum width exceeded");
        }
        let width = (a + pointer_x - self.x).clamp(minimum, maximum);
        model.resize_pair(self.left, width)?;
        self.generation = model.state().generation;
        Ok(())
    }

    pub fn cancel(&mut self, model: &mut Model) -> Result {
        model.restore(&self.initial, self.generation)?;
        self.generation = model.state().generation;
        Ok(())
    }
}

pub fn thumbnail_grid(area: Box, count: usize, horizontal: bool, aspect: f64) -> Vec<Box> {
    if !area.valid() || count == 0 || !aspect.is_finite() || aspect <= 0.0 {
        return vec![];
    }
    let cross = count.min(2);
    let along = count / cross + (count % cross != 0) as usize;
    let (rows, columns) = if horizontal {
        (cross, along)
    } else {
        (along, cross)
    };
    let cw = area.width / columns as f64;
    let ch = area.height / rows as f64;
    let gap = 8.0_f64.min(cw / 8.0).min(ch / 8.0);
    let width = 1e-6_f64.max((cw - gap).min((ch - gap) * aspect));
    let height = width / aspect;
    (0..count)
        .map(|i| {
            let (row, column) = if horizontal {
                (i / columns, i % columns)
            } else {
                (i % rows, i / rows)
            };
            Box {
                x: area.x + column as f64 * cw + (cw - width) / 2.0,
                y: area.y + row as f64 * ch + (ch - height) / 2.0,
                width,
                height,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DropKind {
    #[default]
    Cancel,
    Invalid,
    Move,
    SplitLeft,
    SplitRight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drop {
    pub kind: DropKind,
    pub target: Id,
    pub preview: Box,
    pub divider: f64,
}

/// A source of zero denotes no eligible source tile on this output.
pub fn drop_target(model: &Model, source: Id, x: f64, y: f64, sidebar: bool) -> Drop {
    let Some(i) = model.at(x, y) else {
        return Drop::default();
    };
    let state = model.state();
    let target = state.tiles[i].id;
    let b = model.tile_box(i);
    let split = !sidebar
        && source != 0
        && state.tiles.len() < MAX_TILES
        && (state.tiles.len() == 1
            || source == target
            || x < b.x + b.width * 0.2
            || x > b.x + b.width * 0.8);
    if !split || b.width < state.minimum * 2.0 {
        return Drop {
            kind: if split {
                DropKind::Invalid
            } else {
                DropKind::Move
            },
            target,
            preview: b,
            divider: 0.0,
        };
    }
    let mut preview = b;
    preview.width /= 2.0;
    let divider = b.x + preview.width;
    let kind = if x < divider {
        DropKind::SplitLeft
    } else {
        preview.x = divider;
        DropKind::SplitRight
    };
    Drop {
        kind,
        target,
        preview,
        divider,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(width: f64) -> Box {
        Box {
            x: 0.0,
            y: 0.0,
            width,
            height: 1080.0,
        }
    }

    #[test]
    fn transactions_focus_history_and_output_shrink() {
        let output = Box {
            x: -1920.0,
            y: 20.0,
            ..area(1920.0)
        };
        let mut m = Model::new(output, 1, DEFAULT_MINIMUM).unwrap();
        assert!(m.add(1, None, false).is_err());
        assert!(m.add(2, Some(100.0), false).is_err());
        m.add(2, None, false).unwrap();
        m.add(3, None, false).unwrap();
        let before = m.state().clone();
        assert!(m.add(4, None, false).is_err());
        assert_eq!(m.state(), &before);
        m.activate(1, Activation::Focus).unwrap();
        assert_eq!(m.state().focused, 1);
        let before = m.state().clone();
        m.focus(-1).unwrap();
        assert_eq!(m.state(), &before);
        m.activate(3, Activation::Swap).unwrap();
        assert_eq!(m.state().focused, 1);
        assert_eq!(m.state().tiles[0].workspace, 3);
        assert_eq!(m.state().tiles[2].workspace, 1);
        assert_eq!(m.previous(), Some(1));
        for (next, previous) in [(4, 3), (5, 4), (4, 5)] {
            m.activate(next, Activation::Focus).unwrap();
            assert_eq!(m.previous(), Some(previous));
        }
        assert_eq!(m.pixel_edges(1.25), [0, 1200, 1800, 2400]);
        for i in 0..3 {
            let b = m.tile_box(i);
            assert_eq!(m.at(b.x + b.width / 2.0, b.y + 1.0), Some(i));
            assert_eq!(m.at(b.x + b.width, b.y + 1.0), (i < 2).then_some(i + 1));
        }
        let before = m.state().clone();
        assert!(m.resize(f64::NAN, 0).is_err());
        assert!(m.resize(400.0, i32::MAX).is_err());
        assert!(m.restore(&before, before.generation - 1).is_err());
        assert_eq!(m.state(), &before);
        m.geometry(area(400.0), DEFAULT_MINIMUM).unwrap();
        assert_eq!(m.state().tiles.len(), 1);
        assert_eq!(m.state().tiles[0].workspace, 4);
        assert!(m.remove().is_err());
    }

    #[test]
    fn lengths_and_divider_transactions() {
        assert_eq!(length("50%", 1000.0, false), Ok(500.0));
        assert_eq!(length("+80px", 1000.0, true), Ok(80.0));
        assert_eq!(length("-12.5%", 1000.0, true), Ok(-125.0));
        for value in ["nan", "40garbage", "1e999", "-4", " 40", "++40", "0"] {
            assert!(length(value, 1000.0, false).is_err(), "{value}");
        }
        assert!(length("1e-999", 1000.0, true).is_err());
        let mut m = Model::new(area(1800.0), 10, 100.0).unwrap();
        m.add(20, None, false).unwrap();
        m.resize(720.0, 0).unwrap(); // Rightmost defaults to the left neighbor.
        assert_eq!(m.state().tiles[0].width, 1080.0);
        m.focus(-1).unwrap();
        m.resize(900.0, 1).unwrap();
        m.focus(1).unwrap();
        let initial = m.state().clone();
        let mut drag = DividerDrag::begin(&m, 0, 900.0).unwrap();
        drag.update(&mut m, 1000.0).unwrap();
        assert_eq!(m.state().tiles[0].width, 1000.0);
        assert_eq!(m.state().tiles[1].width, 800.0);
        assert_eq!(m.state().focused, initial.focused);
        assert_eq!(m.state().tiles[0].workspace, 10);
        drag.update(&mut m, 100_000.0).unwrap();
        assert_eq!(m.state().tiles[1].width, 100.0);
        drag.cancel(&mut m).unwrap();
        assert_eq!(m.state().tiles, initial.tiles);
        let mut drag = DividerDrag::begin(&m, 0, 900.0).unwrap();
        m.activate(30, Activation::Focus).unwrap();
        let changed = m.state().clone();
        assert!(drag.cancel(&mut m).is_err());
        assert!(drag.update(&mut m, 1100.0).is_err());
        assert_eq!(m.state(), &changed);
    }

    #[test]
    fn stage_drop_zones_and_thumbnail_layout() {
        use DropKind::*;
        let mut m = Model::new(area(1920.0), 1, 100.0).unwrap();
        let drop = drop_target(&m, 1, 100.0, 500.0, false);
        assert_eq!(drop.kind, SplitLeft);
        assert_eq!(drop.divider, 960.0);
        assert_eq!(drop.preview.width, 960.0);
        assert_eq!(drop_target(&m, 1, 1800.0, 500.0, false).kind, SplitRight);
        m.add(2, None, true).unwrap();
        assert_eq!(m.state().tiles[0].workspace, 2);
        assert_eq!(drop_target(&m, 1, 100.0, 500.0, false).kind, SplitLeft);
        assert_eq!(drop_target(&m, 1, 480.0, 500.0, false).kind, Move);
        assert_eq!(drop_target(&m, 1, 100.0, 500.0, true).kind, Move);
        assert_eq!(drop_target(&m, 0, 100.0, 500.0, false).kind, Move);
        assert_eq!(drop_target(&m, 1, -100.0, 500.0, false).kind, Cancel);
        m.add(3, None, false).unwrap();
        assert_eq!(
            drop_target(&m, m.state().focused, 100.0, 500.0, false).kind,
            Move
        );
        let narrow = Model::new(area(150.0), 1, 100.0).unwrap();
        assert_eq!(drop_target(&narrow, 1, 80.0, 500.0, false).kind, Invalid);

        let band = Box {
            x: 20.0,
            y: 30.0,
            width: 300.0,
            height: 160.0,
        };
        for horizontal in [false, true] {
            for count in [1, 2, 7, 30] {
                let grid = thumbnail_grid(band, count, horizontal, 0.7);
                assert_eq!(grid.len(), count);
                for (i, a) in grid.iter().enumerate() {
                    assert!(a.x >= band.x && a.y >= band.y);
                    assert!(a.x + a.width <= band.x + band.width + 1e-6);
                    assert!(a.y + a.height <= band.y + band.height + 1e-6);
                    for b in &grid[..i] {
                        assert!(
                            a.x + a.width <= b.x
                                || b.x + b.width <= a.x
                                || a.y + a.height <= b.y
                                || b.y + b.height <= a.y
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ownership_history_transfer_and_neighbor_merge() {
        let mut m = Model::new(area(1920.0), 1, 100.0).unwrap();
        let mut homes = Ownership::default();
        homes.sync(m.state());
        m.add(3, None, false).unwrap();
        homes.sync(m.state());
        let right = m.state().focused;
        homes.claim(7, 1);
        homes.claim(8, right);
        assert_eq!(homes.owner(m.state(), 7), 1);
        assert_eq!(homes.owner(m.state(), 8), right);
        m.activate(8, Activation::Focus).unwrap();
        homes.sync(m.state());
        let alive = [1, 3, 7, 8];
        assert_eq!(homes.previous(m.state(), right, &alive), Some(3));
        homes.claim(3, 1);
        assert_eq!(homes.previous(m.state(), right, &alive), None);
        homes.claim(3, right);
        assert_eq!(homes.previous(m.state(), right, &[1, 7, 8]), None);
        m.add(5, None, false).unwrap();
        homes.sync(m.state());
        homes.claim(9, m.state().focused);
        m.remove().unwrap();
        homes.sync(m.state());
        assert_eq!(homes.owner(m.state(), 9), right);
        m.focus(-1).unwrap();
        m.remove().unwrap();
        homes.sync(m.state());
        assert_eq!(homes.owner(m.state(), 7), right);
        assert_eq!(m.state().tiles[0].width, 1920.0);
    }

    #[test]
    fn relative_navigation() {
        let ordered = [-1001, -1000, 1, 7, 12];
        let unavailable = BTreeSet::from([13, 14, 17]);
        let target = |selector, current| relative_target(selector, current, &ordered, &unavailable);
        for prefix in ["m", "e", "r", ""] {
            for (offset, current, expected) in [("+1", 1, 7), ("-1", 7, 1), ("+2", 1, 12)] {
                assert_eq!(
                    relative_target(
                        &format!("{prefix}{offset}"),
                        current,
                        &ordered,
                        &unavailable
                    ),
                    Some(expected)
                );
            }
        }
        for (selector, current, expected) in [
            ("m+1", 12, -1001),
            ("e-1", -1001, 12),
            ("m-7", 1, -1001),
            ("m~99", 1, 12),
            ("e~1", 12, -1001),
            ("r-1", -1001, -1001),
            ("r+1", 12, 15),
            ("+3", 7, 16),
            ("r~7", 1, 16),
            ("next", 1, 7),
            ("m+0", 7, 7),
        ] {
            assert_eq!(target(selector, current), Some(expected), "{selector}");
        }
        for selector in ["r+4294967296", "m+garbage", "r~0", "m++1", "m~☃", "m+"] {
            assert!(relative_selector(selector));
            assert_eq!(target(selector, 1), None);
        }
        assert_eq!(target("next", 2), None);
        let max = i64::from(u32::MAX);
        assert_eq!(relative_target("r+1", max, &[max], &unavailable), None);
        for selector in ["name:foo", "3", "", "m", "next+1"] {
            assert!(!relative_selector(selector));
        }
    }

    #[test]
    fn stage_renumbering_follows_workspace_and_history() {
        let mut m = Model::new(area(1920.0), 2, DEFAULT_MINIMUM).unwrap();
        m.add(5, None, false).unwrap();
        m.activate(1, Activation::Focus).unwrap();
        m.activate(3, Activation::Focus).unwrap();
        let changes = [(3, 1), (1, 2), (2, 3)];
        let moved = renumbered(m.state().clone(), &changes);
        assert_eq!(moved.tiles[1].workspace, 1);
        assert_eq!(moved.tiles[1].history, [2, 5]);
        assert_eq!(moved.tiles[0].workspace, 3);
        m.restore(&moved, m.state().generation).unwrap();
        assert_eq!(m.state().tiles, moved.tiles);

        let mut homes = Ownership::default();
        homes.claim(1, 7);
        homes.claim(2, 8);
        homes.claim(3, 9);
        homes.renumber(&changes);
        let mut probe = moved;
        probe.tiles = (7..=9)
            .map(|id| Tile {
                id,
                workspace: 100 + id as i64,
                width: 640.0,
                history: vec![],
            })
            .collect();
        assert_eq!(homes.owner(&probe, 1), 9);
        assert_eq!(homes.owner(&probe, 2), 7);
        assert_eq!(homes.owner(&probe, 3), 8);
    }

    #[test]
    fn randomized_transaction_and_geometry_invariants() {
        let mut seed = 0x74696c6573_u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut m = Model::new(area(3840.0), 1, 100.0).unwrap();
        for _ in 0..40_000 {
            let before = m.state().clone();
            let w = 1 + (random() % 15) as i64;
            let result = match random() % 8 {
                0 => m.add(w, None, false),
                1 => m.remove(),
                2 => m.focus(if random() & 1 == 0 { -1 } else { 1 }),
                3 => m.activate(w, Activation::Focus),
                4 => m.activate(w, Activation::Swap),
                5 => m.resize((random() % 4000) as f64, 0),
                6 => m.geometry(
                    Box {
                        x: -20.0,
                        y: 30.0,
                        ..area(300.0 + (random() % 4000) as f64)
                    },
                    100.0,
                ),
                _ => m.resize(-1.0, 0),
            };
            let state = m.state();
            assert!(Model::valid(state));
            if result.is_err() {
                assert_eq!(state, &before);
            }
            assert_eq!(
                state.generation,
                before.generation + (state != &before) as u64
            );
            let edges = m.pixel_edges(1.5);
            assert_eq!(edges[0], 0);
            assert_eq!(
                edges.last().copied(),
                Some((state.output.width * 1.5).round() as i32)
            );
            let mut end = state.output.x;
            for i in 0..state.tiles.len() {
                let b = m.tile_box(i);
                assert!((b.x - end).abs() < 1e-6);
                end = b.x + b.width;
            }
            assert!((end - (state.output.x + state.output.width)).abs() < 1e-6);
        }
    }
}
