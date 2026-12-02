/*
 * Copyright 2020-2026 Andrey Kutejko <andy128k@gmail.com>
 *
 * This program is free software; you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation; either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program; if not, see <http://www.gnu.org/licenses/>.
 *
 * For more details see the file COPYING.
 */

use crate::{
    arena::{Arena, ObjectType, Position},
    game_config::{GameConfig, Reward},
    slot::Slot,
};
use std::cell::{Cell, RefCell};
use std::iter::{chain, repeat_n};
use std::collections::HashMap;
use std::rc::Rc;
use rand::RngExt;

#[derive(Clone, Copy)]
pub enum PlayerCommand {
    NW,
    N,
    NE,
    W,
    Stay,
    E,
    SW,
    S,
    SE,
    SafeTeleport,
    RandomTeleport,
    Wait,
    Pause,
}

impl PlayerCommand {
    pub fn from_direction(dx: i32, dy: i32) -> Self {
        match (dx, dy) {
            (-1, -1) => PlayerCommand::NW,
            (0, -1) => PlayerCommand::N,
            (1, -1) => PlayerCommand::NE,
            (-1, 0) => PlayerCommand::W,
            (0, 0) => PlayerCommand::Stay,
            (1, 0) => PlayerCommand::E,
            (-1, 1) => PlayerCommand::SW,
            (0, 1) => PlayerCommand::S,
            (1, 1) => PlayerCommand::SE,
            _ => PlayerCommand::Stay,
        }
    }

    pub fn to_direction(self) -> Option<(i32, i32)> {
        match self {
            PlayerCommand::NW => Some((-1, -1)),
            PlayerCommand::N => Some((0, -1)),
            PlayerCommand::NE => Some((1, -1)),
            PlayerCommand::W => Some((-1, 0)),
            PlayerCommand::Stay => Some((0, 0)),
            PlayerCommand::E => Some((1, 0)),
            PlayerCommand::SW => Some((-1, 1)),
            PlayerCommand::S => Some((0, 1)),
            PlayerCommand::SE => Some((1, 1)),
            _ => None,
        }
    }
}

/*
 * Size of the game playing area
 */
pub const GAME_WIDTH: u32 = 45;
pub const GAME_HEIGHT: u32 = 30;

pub const DEAD_DELAY: u32 = 30;
pub const CHANGE_DELAY: u32 = 20;

const ROBOT_STEP_EVERY_TICKS: u32 = 25;
const MAX_EXTRA_MOVES: u32 = 2;
const INITIAL_HEAP_COUNT: usize = 3;
const ROBOT_AMBUSH_EVERY_TICKS: u32 = 25;
const ROBOT_AMBUSH_PROBABILITY: f64 = 0.25;
const ROBOT_AMBUSH_DISTANCE: i32 = 6;

pub struct Status {
    pub score: u32,
    pub current_level: u32,
    pub safe_teleports: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Playing = 1,
    Waiting,
    Complete,
    Dead,
    Type2,
    WaitingType2,
    Paused,
}

#[derive(Clone, Copy)]
pub enum GameEvent {
    Teleported,
    Splat,
    LevelComplete,
    Death,
    Scored(u32),
    Victory,
    NoTeleportLocations,
    NoSafeTeleportLocations,
}

struct ArenaChange {
    arena: Arena,
    player: Position,
    push: Option<Position>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MoveSafety {
    Unsafe,
    Safe,
    SuperSafe,
}

pub struct Game {
    state: Cell<State>,
    state_before_pause: Cell<Option<State>>,
    arena: RefCell<Arena>,
    config: RefCell<Rc<GameConfig>>,
    player: Cell<Position>,
    splat: Cell<Option<Position>>,
    rand: RefCell<Box<dyn rand::Rng>>,
    endlev_counter: Cell<u32>,
    current_level: Cell<u32>,
    score: Cell<u32>,
    kills: Cell<u32>,
    safe_teleports: Cell<u32>,

    robot_tick_count: Cell<u32>,
    has_moved_for_first_time: Cell<bool>,
    last_player_direction: Cell<(i32, i32)>,
    ambush_tick_count: Cell<u32>,

    extra_moves: RefCell<HashMap<(u32, u32), u32>>,

    pub on_game_event: Slot<GameEvent>,
}

impl Game {
    pub fn new(config: &Rc<GameConfig>, rand: impl rand::Rng + 'static) -> Self {
        Self {
            state: Cell::new(State::Playing),
            state_before_pause: Cell::new(None),
            arena: RefCell::new(Arena::new(GAME_WIDTH, GAME_HEIGHT)),
            config: RefCell::new(config.clone()),
            player: Cell::new(Position { x: 0, y: 0 }),
            splat: Cell::new(None),
            rand: RefCell::new(Box::new(rand)),
            endlev_counter: Cell::new(0),
            current_level: Cell::new(0),
            score: Cell::new(0),
            kills: Cell::new(0),
            safe_teleports: Cell::new(0),

            robot_tick_count: Cell::new(0),
            has_moved_for_first_time: Cell::new(false),
            last_player_direction: Cell::new((0, 0)),
            ambush_tick_count: Cell::new(0),

            extra_moves: RefCell::new(HashMap::new()),

            on_game_event: Slot::new(),
        }
    }

    pub fn width(&self) -> u32 {
        self.arena.borrow().width()
    }

    pub fn height(&self) -> u32 {
        self.arena.borrow().height()
    }

    pub fn get(&self, position: Position) -> ObjectType {
        self.arena.borrow().get(position)
    }

    pub fn state(&self) -> State {
        self.state.get()
    }

    pub fn status(&self) -> Status {
        Status {
            score: self.score.get(),
            current_level: self.current_level.get() + 1,
            safe_teleports: self.safe_teleports.get(),
        }
    }

    pub fn player(&self) -> Position {
        self.player.get()
    }

    pub fn splat(&self) -> Option<Position> {
        self.splat.get()
    }

    pub fn config(&self) -> Rc<GameConfig> {
        self.config.borrow().clone()
    }

    pub fn set_config(&self, config: &Rc<GameConfig>) {
        if *self.config.borrow() != *config {
            *self.config.borrow_mut() = config.clone();
            self.start_new_game();
        }
    }

    /// Ends the current game.
    fn kill_player(&self) {
        self.state.set(State::Dead);
        self.arena
            .borrow()
            .set(self.player.get(), ObjectType::Player);
        self.endlev_counter.set(0);
        self.on_game_event.emit(GameEvent::Death);
    }

    /// Registers a robot kill and updates the score
    fn add_kill(&self, object_type: ObjectType) {
        let config = self.config.borrow().clone();

        let score_increment = match (self.state.get(), object_type) {
            (State::Waiting | State::WaitingType2, ObjectType::Robot1) => {
                self.kills.update(|k| k + 1);
                config.robot_type1.score_waiting
            }
            (State::Waiting | State::WaitingType2, ObjectType::Robot2) => {
                self.kills.update(|k| k + 2);
                config.robot_type2.score_waiting
            }
            (_, ObjectType::Robot1) => config.robot_type1.score,
            (_, ObjectType::Robot2) => config.robot_type2.score,
            _ => return,
        };

        self.score.update(|s| s + score_increment);

        if let Some(ref safe_teleports) = config.safe_teleports
            && let Some(Reward {
                price,
                safe_teleports_reward,
            }) = safe_teleports.kills_reward(self.safe_teleports.get(), self.kills.get())
        {
            self.kills.update(|k| k - price);
            self.safe_teleports.update(|t| t + safe_teleports_reward);
        }
    }

    /// Creates a new level and populates it with robots
    fn generate_level(&self) {

        self.has_moved_for_first_time.set(false);
        self.extra_moves.borrow_mut().clear();
        self.last_player_direction.set((0, 0));
        self.ambush_tick_count.set(0);

        let config = self.config.borrow().clone();

        let arena = self.arena.borrow_mut();
        arena.clear();

        self.player.set(Position {
            x: arena.width() / 2,
            y: arena.height() / 2,
        });
        arena.set(self.player.get(), ObjectType::Player);

        let mut num_robots1 = config.robot_type1.robots_on_level(self.current_level.get());
        let mut num_robots2 = config.robot_type2.robots_on_level(self.current_level.get());

        let max_robots = arena.width() * arena.height() / 2;
        if num_robots1 + num_robots2 > max_robots {
            self.current_level.set(0);
            num_robots1 = config.robot_type1.robots_on_level(0);
            num_robots2 = config.robot_type2.robots_on_level(0);

            self.on_game_event.emit(GameEvent::Victory);
        }

        if let Some(free_teleports) = config
            .safe_teleports
            .as_ref()
            .map(|st| st.free(self.safe_teleports.get()))
        {
            self.safe_teleports.update(|t| t + free_teleports);
        }

        for robot in chain(
            repeat_n(ObjectType::Robot1, num_robots1 as usize),
            repeat_n(ObjectType::Robot2, num_robots2 as usize),
        ) {
            let p = arena
                .random_vacant_position(&mut *self.rand.borrow_mut())
                .expect("No vacant positions");
            arena.set(p, robot);
        }

        drop(arena);
        self.place_initial_heaps();
    }

    fn update_arena(&self, change: ArenaChange) {
        if let Some(push) = change.push {
            match self.arena.borrow().get(push) {
                ObjectType::Robot1 => {
                    self.splat.set(Some(push));
                    self.on_game_event.emit(GameEvent::Splat);
                    self.score
                        .update(|s| s + self.config.borrow().robot_type1.score_splatted);
                }
                ObjectType::Robot2 => {
                    self.splat.set(Some(push));
                    self.on_game_event.emit(GameEvent::Splat);
                    self.score
                        .update(|s| s + self.config.borrow().robot_type2.score_splatted);
                }
                _ => {}
            }
        }

        self.player.set(change.player);
        *self.arena.borrow_mut() = change.arena;

        if self.arena.borrow().get(change.player) != ObjectType::Player {
            self.kill_player();
        } else {
            /* This is in the else statement to catch the case where the last
             * two robots collide on top of the human. Without the "else" this
             * leads to the player being ressurected and winning. */
            if self
                .arena
                .borrow()
                .count(|obj| obj == ObjectType::Robot1 || obj == ObjectType::Robot2)
                == 0
            {
                self.state.set(State::Complete);
                self.on_game_event.emit(GameEvent::LevelComplete);
                self.endlev_counter.set(0);
            }
        }
    }

    pub fn tick(&self) {
        match self.state.get() {
            State::Type2 | State::WaitingType2 => self.extra_move_pass(),
            State::Waiting => {
                self.splat.set(None);
                self.move_robots();
            }
            State::Complete => {
                self.endlev_counter.set(self.endlev_counter.get() + 1);
                if self.endlev_counter.get() >= CHANGE_DELAY {
                    self.current_level.set(self.current_level.get() + 1);
                    self.generate_level();
                    self.state.set(State::Playing);
                    self.splat.set(None);
                }
            }
            State::Dead => {
                self.endlev_counter.set(self.endlev_counter.get() + 1);
                if self.endlev_counter.get() >= DEAD_DELAY {
                    if self.score.get() > 0 {
                        self.on_game_event.emit(GameEvent::Scored(self.score.get()));
                    }
                    self.start_new_game();
                }
            }
            State::Playing => {

                if self.has_moved_for_first_time.get() {
                    let next = self.robot_tick_count.get() + 1;

                    if next >= ROBOT_STEP_EVERY_TICKS {
                        self.robot_tick_count.set(0);
                        self.move_robots();
                    } else {
                        self.robot_tick_count.set(next);
                    }

                    let ambush_next = self.ambush_tick_count.get() + 1;
                    if ambush_next >= ROBOT_AMBUSH_EVERY_TICKS {
                        self.ambush_tick_count.set(0);
                        self.maybe_teleport_robot_ahead();
                    } else {
                        self.ambush_tick_count.set(ambush_next);
                    }
                }

            }
            State::Paused => {}
        }
    }

    /// Initialises everything needed to start a new game
    pub fn start_new_game(&self) {
        self.current_level.set(0);
        self.score.set(0);
        self.kills.set(0);

        self.safe_teleports.set(
            self.config
                .borrow()
                .safe_teleports
                .as_ref()
                .map_or(0, |s| s.initial),
        );

        self.splat.set(None);
        self.generate_level();
        self.state_before_pause.set(None);

        self.state.set(State::Playing);
    }

    fn place_initial_heaps(&self) {
        let arena = self.arena.borrow();
        let mut vacant_positions = Vec::new();
        for x in 0..arena.width() {
            for y in 0..arena.height() {
                let position = Position { x, y };
                if arena.get(position) == ObjectType::None {
                    vacant_positions.push(position);
                }
            }
        }

        let mut rng = self.rand.borrow_mut();
        for _ in 0..INITIAL_HEAP_COUNT.min(vacant_positions.len()) {
            let index = rng.random_range(0..vacant_positions.len());
            arena.set(vacant_positions.swap_remove(index), ObjectType::Heap);
        }
    }

    /// Generates extra moves for type2 robots
    fn roll_extra_moves(&self, arena: &Arena) {
        let mut extras = self.extra_moves.borrow_mut();
        extras.clear();
        let mut rng = self.rand.borrow_mut();
        for x in 0..arena.width() {
            for y in 0..arena.height() {
                if arena.get(Position { x, y }) == ObjectType::Robot2 {
                    let n = rng.random_range(0..=MAX_EXTRA_MOVES);
                    if n > 0 {
                        extras.insert((x, y), n);
                    }
                }
            }
        }
    }

    fn extra_move_pass(&self) {
        let movers = self.extra_moves.borrow().clone();

        let (new_arena, moves) = Self::chase_extra(
            &self.arena.borrow(),
            &movers,
            self.player.get(),
            |victim| self.add_kill(victim),
        );

        // carry remaining counts over to the robots' new positions
        let mut next = HashMap::new();
        for (from, to) in moves {
            let left = movers[&from] - 1;
            if left > 0 && new_arena.get(Position { x: to.0, y: to.1 }) == ObjectType::Robot2 {
                next.insert(to, left);
            }
        }
        *self.extra_moves.borrow_mut() = next;

        self.update_arena(ArenaChange { arena: new_arena, player: self.player.get(), push: None });

        if self.extra_moves.borrow().is_empty() {
            match self.state.get() {
                State::Type2 => self.state.set(State::Playing),
                State::WaitingType2 => self.state.set(State::Waiting),
                _ => {} // Dead or Complete: leave it alone
            }
        }
    }

    /// Moves all of the robots and checks for collisions
    fn move_all_robots(&self) -> Arena {
        return Self::chase(
            &self.arena.borrow(),
            |obj| obj == ObjectType::Robot1 || obj == ObjectType::Robot2,
            self.player.get(),
            |victim| self.add_kill(victim),
        );
    }

    /// Starts the process of moving robots
    fn move_robots(&self) {
        let new_arena = self.move_all_robots();
        self.roll_extra_moves(&new_arena);

        if !self.extra_moves.borrow().is_empty() {
            match self.state.get() {
                State::Waiting => self.state.set(State::WaitingType2),
                State::Playing => self.state.set(State::Type2),
                _ => {}
            }
        }

        let change = ArenaChange {
            arena: new_arena,
            player: self.player.get(),
            push: None,
        };

        self.update_arena(change);
    }

    fn chase(
        arena: &Arena,
        is_chaser: impl Fn(ObjectType) -> bool,
        player: Position,
        track_kill: impl Fn(ObjectType),
    ) -> Arena {
        let new_arena = arena.map(|obj| {
            if obj == ObjectType::Player || (is_chaser)(obj) {
                ObjectType::None
            } else {
                obj
            }
        });

        for x in 0..arena.width() {
            for y in 0..arena.height() {
                let position = Position { x, y };
                let who = arena.get(position);
                if (is_chaser)(who) {
                    let chase_dx = ((player.x as i32) - (position.x as i32)).signum();
                    let chase_dy = ((player.y as i32) - (position.y as i32)).signum();

                    let new_postions = position.move_by(chase_dx, chase_dy);

                    let destination = new_arena.get(new_postions);
                    if destination == ObjectType::Heap {
                        (track_kill)(who);
                    } else if destination == ObjectType::Robot1 || destination == ObjectType::Robot2
                    {
                        (track_kill)(who);
                        (track_kill)(destination);
                        new_arena.set(new_postions, ObjectType::Heap);
                    } else {
                        new_arena.set(new_postions, who);
                    }
                }
            }
        }

        if new_arena.get(player) == ObjectType::None {
            new_arena.set(player, ObjectType::Player);
        }

        new_arena
    }
    fn chase_extra(
        arena: &Arena,
        movers: &HashMap<(u32, u32), u32>,
        player: Position,
        track_kill: impl Fn(ObjectType),
    ) -> (Arena, Vec<((u32, u32), (u32, u32))>) {
        // clear the player and all Robot2s, then put the idle Robot2s back
        let new_arena = arena.map(|obj| {
            if obj == ObjectType::Player || obj == ObjectType::Robot2 { ObjectType::None } else { obj }
        });
        for x in 0..arena.width() {
            for y in 0..arena.height() {
                let p = Position { x, y };
                if arena.get(p) == ObjectType::Robot2 && !movers.contains_key(&(x, y)) {
                    new_arena.set(p, ObjectType::Robot2);
                }
            }
        }

        let mut moves = Vec::new();
        for x in 0..arena.width() {
            for y in 0..arena.height() {
                let p = Position { x, y };
                if arena.get(p) == ObjectType::Robot2 && movers.contains_key(&(x, y)) {
                    let dest = p.move_by(
                        ((player.x as i32) - (x as i32)).signum(),
                        ((player.y as i32) - (y as i32)).signum(),
                    );
                    let at = new_arena.get(dest);
                    if at == ObjectType::Heap {
                        track_kill(ObjectType::Robot2);
                    } else if at == ObjectType::Robot1 || at == ObjectType::Robot2 {
                        track_kill(ObjectType::Robot2);
                        track_kill(at);
                        new_arena.set(dest, ObjectType::Heap);
                    } else {
                        new_arena.set(dest, ObjectType::Robot2);
                        moves.push(((x, y), (dest.x, dest.y)));
                    }
                }
            }
        }

        if new_arena.get(player) == ObjectType::None {
            new_arena.set(player, ObjectType::Player);
        }
        (new_arena, moves)
    }

    fn simulate_remaining_extra_moves(&self, arena: &Arena) -> Arena {
        let mut current_arena = arena.map(|obj| obj);
        let mut remaining = self.extra_moves.borrow().clone();

        while !remaining.is_empty() {
            let (next_arena, moves) = Self::chase_extra(
                &current_arena,
                &remaining,
                self.player.get(),
                |_| {},
            );

            let mut next_remaining = HashMap::new();
            for ((from_x, from_y), (to_x, to_y)) in moves {
                let left = remaining.get(&((from_x, from_y))).copied().unwrap_or(0) - 1;
                if left > 0
                    && next_arena.get(Position { x: to_x, y: to_y }) == ObjectType::Robot2
                {
                    next_remaining.insert((to_x, to_y), left);
                }
            }

            current_arena = next_arena;
            remaining = next_remaining;
        }

        current_arena
    }

    /// checks whether a given location is safe
    fn check_safe(&self, change: &ArenaChange) -> bool {
        // Normal step: every robot moves once.
        let arena = Self::chase(
            &change.arena,
            |obj| obj == ObjectType::Robot1 || obj == ObjectType::Robot2,
            change.player,
            |_| {},
        );

        if arena.get(change.player) != ObjectType::Player {
            return false;
        }

        let arena = self.simulate_remaining_extra_moves(&arena);
        arena.get(change.player) == ObjectType::Player
    }

    fn try_push_heap(&self, dx: i32, dy: i32) -> Option<ArenaChange> {
        if !self.config.borrow().moveable_heaps {
            return None;
        }

        let arena = self.arena.borrow();
        let coords = self.player.get().move_by(dx, dy);
        if !arena.are_coords_valid(coords) || arena.get(coords) != ObjectType::Heap {
            return None;
        }

        let push_to = coords.move_by(dx, dy);
        if !arena.are_coords_valid(push_to) || arena.get(push_to) == ObjectType::Heap {
            return None;
        }

        let new_arena = arena.map(|obj| {
            if obj != ObjectType::Player {
                obj
            } else {
                ObjectType::None
            }
        });
        new_arena.set(coords, ObjectType::Player);
        new_arena.set(push_to, ObjectType::Heap);
        Some(ArenaChange {
            arena: new_arena,
            player: coords,
            push: Some(push_to),
        })
    }

    /// Tries to move the player in a given direction
    fn try_player_move(&self, dx: i32, dy: i32) -> Option<ArenaChange> {
        let coords = self.player.get().move_by(dx, dy);

        let arena = self.arena.borrow();
        if !arena.are_coords_valid(coords) {
            return None;
        }

        if arena.get(coords) == ObjectType::Heap {
            self.try_push_heap(dx, dy)
        } else {
            Some(self.move_player_to(coords))
        }
    }

    fn available_moves(&self) -> impl Iterator<Item = ArenaChange> {
        (0..9).filter_map(|d| {
            let dx = d % 3 - 1;
            let dy = d / 3 - 1;
            self.try_player_move(dx, dy)
        })
    }

    /**
     * safe_move_available
     *
     * Description:
     * checks to see if a safe move was available to the player
     *
     * Returns:
     * TRUE if there is a possible safe move, FALSE otherwise
     **/
    fn safe_move_available(&self) -> bool {
        self.available_moves()
            .any(|change| self.check_safe(&change))
    }

    fn move_player_to(&self, coords: Position) -> ArenaChange {
        let new_arena = self.arena.borrow().map(|obj| {
            if obj != ObjectType::Player {
                obj
            } else {
                ObjectType::None
            }
        });
        new_arena.put(coords, ObjectType::Player);
        ArenaChange {
            arena: new_arena,
            player: coords,
            push: None,
        }
    }

    /**
     * player_move
     * @dx: x direction
     * @dy: y direction
     *
     * Description:
     * moves the player in a given direction
     *
     * Returns:
     * TRUE if the player can move, FALSE otherwise
     **/
    fn player_move(&self, dx: i32, dy: i32, safety: MoveSafety) -> bool {
        let Some(change) = self.try_player_move(dx, dy) else {
            return false;
        };

        match safety {
            MoveSafety::Unsafe => {}
            MoveSafety::Safe => {
                // Prevent unsafe moves, but only when a safe one is available
                if !self.check_safe(&change) && self.safe_move_available() {
                    return false;
                }
            }
            MoveSafety::SuperSafe => {
                // Prevent unsafe moves
                if !self.check_safe(&change) {
                    return false;
                }
            }
        }

        self.splat.set(None);
        self.update_arena(change);

        if dx != 0 || dy != 0 {
            self.last_player_direction.set((dx, dy));
        }

        true
    }

    /**
     * random_teleport
     *
     * Description:
     * randomly teleports the player
     *
     * Returns:
     * TRUE if the player can be teleported, FALSE otherwise
     **/
    fn random_teleport(&self) -> bool {
        let Some(p) = self
            .arena
            .borrow()
            .random_vacant_position(&mut *self.rand.borrow_mut())
        else {
            /* This should never happen. */
            self.on_game_event.emit(GameEvent::NoTeleportLocations);
            return false;
        };

        let change = self.move_player_to(p);

        self.update_arena(change);
        self.splat.set(None);
        self.on_game_event.emit(GameEvent::Teleported);
        true
    }

    /**
     * safe_teleport
     *
     * Description:
     * teleports the player to safe location
     *
     * Returns:
     * TRUE if player can be teleported, FALSE otherwise
     **/
    fn safe_teleport(&self) -> bool {
        if self.safe_teleports.get() == 0 {
            return false;
        }

        let change = loop {
            let Some(p) = self
                .arena
                .borrow()
                .random_vacant_position(&mut *self.rand.borrow_mut())
            else {
                self.on_game_event.emit(GameEvent::NoSafeTeleportLocations);
                self.kill_player();
                return false;
            };

            let change = self.move_player_to(p);
            if self.check_safe(&change) {
                break change;
            }
        };

        self.safe_teleports.set(self.safe_teleports.get() - 1);

        self.update_arena(change);
        self.splat.set(None);
        self.on_game_event.emit(GameEvent::Teleported);

        true
    }

    /// handles player's commands
    pub fn player_command(
        &self,
        cmd: PlayerCommand,
        safety: MoveSafety, /* = MoveSafety::UNSAFE */
    ) -> bool {
        if matches!(cmd, PlayerCommand::Pause) {
            match self.state.get() {
                State::Paused => {
                    if let Some(previous_state) = self.state_before_pause.take() {
                        self.state.set(previous_state);
                    }
                    return true;
                }
                State::Playing | State::Waiting | State::Type2 | State::WaitingType2 => {
                    self.state_before_pause.set(Some(self.state.get()));
                    self.state.set(State::Paused);
                    return true;
                }
                State::Complete | State::Dead => return false,
            }
        }

        if matches!(cmd, PlayerCommand::SafeTeleport | PlayerCommand::RandomTeleport) {
            if matches!(self.state.get(), State::Playing | State::Waiting) {
                match cmd {
                    PlayerCommand::SafeTeleport => {
                        if self.safe_teleport() {
                            self.move_robots();
                        }
                        return true;
                    }
                    PlayerCommand::RandomTeleport => {
                        if self.random_teleport() {
                            self.move_robots();
                        }
                        return true;
                    }
                    _ => unreachable!(),
                }
            }
            return false;
        }

        if self.state.get() != State::Playing {
            return false;
        }

        match cmd {
            PlayerCommand::NW
            | PlayerCommand::N
            | PlayerCommand::NE
            | PlayerCommand::W
            | PlayerCommand::Stay
            | PlayerCommand::E
            | PlayerCommand::SW
            | PlayerCommand::S
            | PlayerCommand::SE => {
                let direction = cmd.to_direction().unwrap();
                if self.player_move(direction.0, direction.1, safety) {
                    //self.move_robots();
                    self.has_moved_for_first_time.set(true);
                    true
                } else {
                    false
                }
            }
            PlayerCommand::SafeTeleport => {
                if self.safe_teleport() {
                    self.move_robots();
                }
                true
            }
            PlayerCommand::RandomTeleport => {
                if self.random_teleport() {
                    self.move_robots();
                }
                true
            }
            PlayerCommand::Wait => {
                self.state.set(State::Waiting);
                true
            }
            PlayerCommand::Pause => unreachable!(),
        }
    }

    fn maybe_teleport_robot_ahead(&self) {
        let (direction_x, direction_y) = self.last_player_direction.get();
        if direction_x == 0 && direction_y == 0 {
            return;
        }

        let mut rng = self.rand.borrow_mut();
        if !rng.random_bool(ROBOT_AMBUSH_PROBABILITY) {
            return;
        }

        let arena = self.arena.borrow();
        let mut robot_positions = Vec::new();
        for x in 0..arena.width() {
            for y in 0..arena.height() {
                let position = Position { x, y };
                match arena.get(position) {
                    ObjectType::Robot1 => robot_positions.push(position),
                    _ => {}
                }
            }
        }

        if robot_positions.is_empty() {
            return;
        }

        let source_index = rng.random_range(0..robot_positions.len());
        let source = robot_positions[source_index];

        let player = self.player.get();
        let target = player.move_by(
            direction_x * ROBOT_AMBUSH_DISTANCE,
            direction_y * ROBOT_AMBUSH_DISTANCE,
        );

        if !arena.are_coords_valid(target)
            || (target.x == player.x && target.y == player.y)
            || arena.get(target) != ObjectType::None
        {
            return;
        }

        arena.set(source, ObjectType::None);
        arena.set(target, ObjectType::Robot1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_config::GameConfigs;

    #[test]
    fn pause_freezes_game_and_restores_state() {
        let configs = GameConfigs::new();
        let game = Game::new(configs.best_match("classic_robots"), rand::rng());
        game.has_moved_for_first_time.set(true);

        assert!(game.player_command(PlayerCommand::Pause, MoveSafety::Unsafe));
        assert!(game.state() == State::Paused);

        game.tick();
        assert_eq!(game.robot_tick_count.get(), 0);
        assert!(!game.player_command(PlayerCommand::E, MoveSafety::Unsafe));

        assert!(game.player_command(PlayerCommand::Pause, MoveSafety::Unsafe));
        assert!(game.state() == State::Playing);
    }

    #[test]
    fn teleport_works_after_pause_resume_from_waiting() {
        let configs = GameConfigs::new();
        let game = Game::new(configs.best_match("classic_robots"), rand::rng());
        game.start_new_game();

        assert!(game.player_command(PlayerCommand::Wait, MoveSafety::Unsafe));
        assert!(game.player_command(PlayerCommand::Pause, MoveSafety::Unsafe));
        assert!(game.player_command(PlayerCommand::Pause, MoveSafety::Unsafe));
        assert!(game.player_command(PlayerCommand::RandomTeleport, MoveSafety::Unsafe));
    }
}
