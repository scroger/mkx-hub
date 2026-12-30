//! Native replay and practice HUD. Measure recovery from the latest confirmed impact.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Ready,
    Attack,
    Hit,
    Down,
    Rising,
    Block,
    Unknown,
}

fn state(bits: u32) -> State {
    match bits {
        0x4600 => State::Hit,
        0x460d => State::Down,
        0x6202 | 0x2003 => State::Rising,
        0x4a00..=0x4bff => State::Block,
        0 | 0x100 | 0x101 | 0x800 | 0x901 | 0xa01 | 0xb00 | 0x2000..=0x2002 => State::Ready,
        _ if bits & 0x11000 == 0x1000 => State::Attack,
        _ => State::Unknown,
    }
}

// The eight front/back get-up moves and the voluntary delay all
// start at the choice of wake-up action, before the state changes.
fn wakeup_move(function: u32) -> bool {
    matches!(
        function,
        0x74d2_3690
            | 0x6682_1c11
            | 0x6682_1c14
            | 0x6682_1c1e
            | 0x9035_e04d
            | 0x9035_e048
            | 0x9035_e042
            | 0x4ed0_144c
            | 0xa806_439d
    )
}

// Validate the context before resolving either fighter or polling shortcuts.
// A replay of an online match is identified by the launcher's own header.
fn replay_allowed(expected: usize, actual: usize, running: u32, info: u32) -> bool {
    expected != 0 && expected == actual && running == 1 && info == 1
}

fn practice_allowed(mode: i32, running: u32, online: impl FnOnce() -> Option<u32>) -> bool {
    mode == 2 && running == 0 && online() == Some(0)
}

fn practice_rows(hud: u8, damage: u8) -> Option<bool> {
    match (hud, damage) {
        (0, 0) => Some(true),
        (0, 1) => Some(false),
        _ => None,
    }
}

#[derive(Default)]
struct Meter {
    last: Option<(u32, [State; 2])>,
    contact: Option<Contact>,
}

struct Contact {
    defender: usize,
    kind: State,
    start: u32,
    free: [Option<u32>; 2],
    follow_up: bool,
    delayed: Option<State>,
}

impl Meter {
    // At frame start MK10 can already expose the next tick while the
    // practice movie is frozen. F9 and resume visit that same tick again
    // with the pause bit cleared. Leave the contact pending until then.
    fn should_sample(&self, tick: u32, pause_flags: u32) -> bool {
        pause_flags & crate::pause::REPLAY == 0 && self.last.is_none_or(|(t, _)| t != tick)
    }

    fn rewound(&self, tick: u32) -> bool {
        self.last.is_some_and(|(last, _)| tick < last)
    }

    #[cfg(test)]
    fn step(&mut self, tick: u32, flags: [u32; 2]) -> Option<(usize, State, i32)> {
        self.observe(tick, flags, None)
    }

    #[cfg(test)]
    fn observe(
        &mut self,
        tick: u32,
        flags: [u32; 2],
        impact: Option<usize>,
    ) -> Option<(usize, State, i32)> {
        self.sample_tick(
            tick,
            flags,
            impact.map_or(Impact::Absent, Impact::Defender),
            None,
        )
    }

    // A buffered dash can replace neutral within the same game tick.
    // Require both SetAttackBreakout's neutral state and the engine's
    // ExitingAttack procedure. A dash cancel alone proves neither.
    fn check_dash(
        &mut self,
        tick: u32,
        flags: [u32; 2],
        transition: impl FnOnce(usize) -> Option<(u32, u32)>,
    ) {
        let (Some((last, before)), Some(c)) = (self.last, &mut self.contact) else {
            return;
        };
        let i = 1 - c.defender;
        if last.checked_add(1) == Some(tick)
            && c.free[i].is_none()
            && before[i] == State::Attack
            && matches!(flags[i], 0x2010 | 0x2011)
            && transition(i) == Some((0, 0x10c6_2bfb))
        {
            c.free[i] = Some(tick);
        }
    }

    fn sample_tick(
        &mut self,
        tick: u32,
        flags: [u32; 2],
        impact: Impact,
        wakeup: Option<usize>,
    ) -> Option<(usize, State, i32)> {
        let pair = flags.map(state);
        let (last, before) = *self.last.get_or_insert((tick, pair));
        if tick == last {
            return None;
        }
        self.last = Some((tick, pair));
        let mut pending = self.contact.take();
        if last.checked_add(1) != Some(tick) {
            return None;
        }
        // An impact must agree with the reacting side. A trade cannot be
        // resolved by taking whichever floating label was written last.
        if pair.iter().all(|s| matches!(s, State::Hit | State::Block)) || !impact.agrees_with(pair)
        {
            return None;
        }
        for d in 0..2 {
            // The game emits a new damage event even if hit stun never
            // changes. With damage hidden a fresh guard impact still passes
            // through Hit for one tick. Hit -> Block is the same impact.
            let new_reaction =
                before[d] == State::Ready || (before[d] == State::Block && pair[d] == State::Hit);
            let delayed = match impact {
                Impact::Delayed(victim, kind) if victim == d => Some(kind),
                _ => None,
            };
            if delayed.is_some()
                || (matches!(pair[d], State::Block | State::Hit)
                    && (new_reaction || impact == Impact::Defender(d))
                    && pair[1 - d] == State::Attack)
            {
                pending = Some(Contact {
                    defender: d,
                    kind: pair[d],
                    start: tick,
                    free: [None; 2],
                    follow_up: false,
                    delayed,
                });
            }
        }
        let mut c = pending?;
        if tick - c.start > 120 {
            return None;
        }
        // The first impact tick can precede the guard reaction by one tick.
        if tick == c.start + 1 && c.kind == State::Hit && pair[c.defender] == State::Block {
            c.kind = State::Block;
        }
        if tick > c.start && c.delayed.is_some_and(|expected| expected != c.kind) {
            return None;
        }
        for (i, s) in pair.into_iter().enumerate() {
            // The get-up move starts while the fighter still looks down.
            // Neither the later animation nor a wake-up attack dates that decision.
            if i == c.defender && c.kind == State::Hit && tick != c.start {
                if s == State::Down && matches!(before[i], State::Hit | State::Down) {
                    if before[i] == State::Down && wakeup == Some(i) {
                        c.free[i].get_or_insert(tick);
                    }
                    continue;
                }
                if before[i] == State::Down && c.free[i].is_none() {
                    return None;
                }
            }
            if s == State::Ready || (s == State::Rising && c.free[i].is_some()) {
                c.free[i].get_or_insert(tick);
                continue;
            }
            // Movement alone never establishes recovery.
            if c.free[i].is_some() && matches!(flags[i], 0x2004..=0x2007 | 0x2010 | 0x2011 | 0x2014)
            {
                continue;
            }
            c.follow_up |= c.free[i].is_some();
            let expected = if i == c.defender && c.free[i].is_none() {
                c.kind
            } else {
                State::Attack
            };
            if s != expected {
                return None;
            }
        }
        let d = c.defender;
        if let [Some(a), Some(b)] = [c.free[1 - d], c.free[d]] {
            return Some((d, c.kind, (b - c.start) as i32 - (a - c.start) as i32));
        }
        self.contact = Some(c);
        None
    }
}

use mkx_ipc::HudKeys;
use std::sync::atomic::{AtomicU32, Ordering};

static KEYS: AtomicU32 = AtomicU32::new(u32::from_le_bytes(HudKeys::STANDARD.numbers()));

pub(crate) fn set_keys(keys: HudKeys) {
    KEYS.store(u32::from_le_bytes(keys.numbers()), Ordering::Relaxed);
}

#[derive(Default)]
struct Shortcuts {
    previous: Option<([u8; 4], u8)>,
}

impl Shortcuts {
    fn poll(&mut self, active: bool, down: impl Fn(i32) -> bool) -> u8 {
        self.poll_with(active, down, crate::speed::original())
    }
    fn poll_with(
        &mut self,
        active: bool,
        down: impl Fn(i32) -> bool,
        lab: Option<&mkx_ipc::LabKeys>,
    ) -> u8 {
        if !active {
            self.previous = None;
            return 0;
        }
        let mapping = lab.map_or_else(
            || KEYS.load(Ordering::Relaxed).to_le_bytes().map(|n| 0x6f + n),
            |l| l.hud,
        );
        let mut pressed = 0u8;
        for (i, key) in mapping.iter().enumerate() {
            if down(i32::from(*key)) {
                pressed |= 1 << i;
            }
        }
        let previous = self.previous.replace((mapping, pressed));
        if previous == Some((mapping, 0))
            && pressed.is_power_of_two()
            && crate::speed::exact_modifiers(lab.is_some(), lab.is_none(), down)
        {
            pressed
        } else {
            0
        }
    }
}

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
enum Mode {
    Live,
    Final,
    #[default]
    Table,
}

// The help panel is composed on a different thread from the combat HUD.
#[cfg(all(windows, feature = "in-game-overlay"))]
static HUD_MODE: AtomicU32 = AtomicU32::new(Mode::Table as u32);

#[cfg(all(windows, feature = "in-game-overlay"))]
pub(crate) fn hud_mode() -> usize {
    HUD_MODE.load(Ordering::Relaxed) as usize
}

impl Mode {
    fn select(keys: u8) -> Option<Self> {
        match keys {
            1 => Some(Self::Live),
            2 => Some(Self::Final),
            4 => Some(Self::Table),
            _ => None,
        }
    }

    fn preview(self, c: &Contact, tick: u32, table: impl FnOnce() -> Option<i32>) -> Option<i32> {
        // A follow-up has already started. Do not keep counting its
        // damage as extra advantage for the original contact.
        if c.follow_up {
            return None;
        }
        match self {
            Self::Live => {
                let d = c.defender;
                match (c.free[1 - d], c.free[d]) {
                    (Some(a), None) => Some((tick - a + 1) as i32),
                    (None, Some(b)) => Some(-((tick - b + 1) as i32)),
                    _ => None,
                }
            }
            Self::Table if c.delayed.is_none() && tick.checked_sub(c.start) == Some(1) => table(),
            _ => None,
        }
    }
}

fn table_value(kind: State, frames: [i32; 4]) -> Option<i32> {
    let [hit_end, block_end, blocked, hit] = frames;
    let (end, free) = match kind {
        State::Block => (block_end, blocked),
        State::Hit => (hit_end, hit),
        _ => return None,
    };
    if !(1..=600).contains(&end) || !(1..=600).contains(&free) {
        return None;
    }
    free.checked_sub(end).filter(|v| (-120..=120).contains(v))
}

// A projectile may land while another move is active. Only estimate the
// current move when the victim confirms its identity, tick and reaction.
fn reference_key(active: u32, received: [u32; 3], contact: &Contact) -> Option<u32> {
    let [key, tick, reaction] = received;
    (key != 0
        && key != u32::MAX
        && key == active
        && tick == contact.start
        && matches!(
            (reaction, contact.kind),
            (1, State::Hit) | (2, State::Block)
        ))
    .then_some(key)
}

#[cfg(windows)]
unsafe fn reference(base: usize, fighters: [usize; 2], contact: &Contact) -> Option<i32> {
    use mkx_game::{addr as a, calls::read};
    // SAFETY: the supported game's own accessors validate the sensory handle
    // and look up this fighter's current attack on the game thread.
    unsafe {
        let sensory: unsafe extern "system" fn(usize) -> usize =
            core::mem::transmute(base + a::FIGHTER_SENSORY);
        let props: unsafe extern "system" fn(usize, u32) -> usize =
            core::mem::transmute(base + a::ATTACK_PROPS);
        let view = sensory(fighters[1 - contact.defender]);
        let victim = sensory(fighters[contact.defender]);
        if view == 0 || victim == 0 {
            return None;
        }
        let key = reference_key(
            read(view + a::LAST_MOVE_HASH)?,
            read(victim + a::LAST_RECEIVED_ATTACK)?,
            contact,
        )?;
        let entry = props(view, key);
        if entry == 0 || read::<u32>(entry) != Some(key) {
            return None;
        }
        table_value(
            contact.kind,
            [
                read(entry + 0x1c)?,
                read(entry + 0x20)?,
                read(entry + 0xac)?,
                read(entry + 0xb0)?,
            ],
        )
    }
}

pub(crate) fn is_number(text: &[u16]) -> bool {
    let text = text.strip_suffix(&[0]).unwrap_or(text);
    matches!(text, [48] | [43 | 45, 49..=57, ..])
        && text.iter().skip(1).all(|c| (48..=57).contains(c))
}

pub(crate) fn is_row(text: &[u16]) -> bool {
    let text = text.strip_suffix(&[0]).unwrap_or(text);
    is_number(text)
        || (text.contains(&37) && text.rsplit(|c| *c == 32).next().is_some_and(is_number))
}

pub(crate) fn row(prefix: &str, value: Option<i32>) -> Vec<u16> {
    let mut text = prefix.to_owned();
    if let Some(value) = value {
        if !text.is_empty() {
            text.push_str("   ");
        }
        text.push_str(&number(value));
    }
    text.encode_utf16().chain([0]).collect()
}

fn number(delta: i32) -> String {
    if delta == 0 {
        "0".into()
    } else {
        format!("{delta:+}")
    }
}

/// The native damage clip is opaque for 39 frames before fading. Restart
/// it once while still opaque, without consuming another damage slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Slot {
    screen: usize,
    generation: u32,
    index: u32,
}

struct Hold {
    owned: Slot,
    cursor: Slot,
    due: u32,
    last: u32,
    start: std::time::Instant,
}

impl Hold {
    fn new(
        tick: u32,
        delta: i32,
        owned: Slot,
        next: Slot,
        start: std::time::Instant,
    ) -> Option<Self> {
        if delta <= 0 || owned.index >= 10 || !owned.same_ring(next) || owned.index == next.index {
            return None;
        }
        let due = tick.checked_add(delta.min(30) as u32)?;
        Some(Self {
            owned,
            cursor: next,
            due,
            last: tick,
            start,
        })
    }

    fn poll(
        pending: &mut Option<Self>,
        tick: u32,
        next: Option<Slot>,
        now: std::time::Instant,
    ) -> Option<u32> {
        let hold = pending.as_mut()?;
        if next != Some(hold.cursor)
            || tick < hold.last
            || tick - hold.last > 1
            || now.duration_since(hold.start).as_millis() >= 600
        {
            *pending = None;
            return None;
        }
        hold.last = tick;
        if tick == hold.due {
            return pending.take().map(|h| h.owned.index);
        }
        None
    }
}

impl Slot {
    fn same_ring(self, next: Self) -> bool {
        self.screen != 0
            && self.screen == next.screen
            && self.generation == next.generation
            && self.index < 10
            && next.index < 10
    }

    fn precedes(self, next: Self) -> bool {
        next == Self {
            index: (self.index + 1) % 10,
            ..self
        }
    }
}

// A regeneration popup can advance the ring without replacing the strike.
// Follow the cursor from the strike, abandoning it permanently on wrap.
#[derive(Default)]
struct ContactRow(Option<(Slot, u32)>);

impl ContactRow {
    fn start(&mut self, slot: Option<Slot>) {
        self.0 = slot.map(|s| (s, 1));
    }

    fn observe(&mut self, next: Option<Slot>) -> Option<Slot> {
        let (slot, previous) = self.0.take()?;
        let cursor = next.filter(|n| slot.same_ring(*n))?;
        let distance = (cursor.index + 10 - slot.index) % 10;
        if distance < previous {
            return None;
        }
        self.0 = Some((slot, distance));
        Some(slot)
    }
}

// Each of the game's ten cells can subsequently be used for a percentage.
// Forget it before any such write, even if the ring wraps in a single tick.
#[derive(Default)]
struct Labels([Option<Slot>; 2]);

impl Labels {
    fn drain(&mut self, current: Option<Slot>) -> [Option<u32>; 2] {
        let Some(slot) = current.filter(|s| s.screen != 0 && s.index < 10) else {
            self.overwrite(None);
            return [None; 2];
        };
        [self.retire(0, slot), self.retire(1, slot)]
    }

    fn overwrite(&mut self, next: Option<Slot>) {
        for cell in &mut self.0 {
            if next.is_none_or(|n| Some(n) == *cell) {
                *cell = None;
            }
        }
    }

    fn retire(&mut self, defender: usize, current: Slot) -> Option<u32> {
        self.0[defender]
            .take()
            .filter(|old| {
                old.screen == current.screen
                    && old.generation == current.generation
                    && old.index != current.index
            })
            .map(|old| old.index)
    }

    fn replace(&mut self, defender: usize, slot: Slot) -> Option<u32> {
        self.overwrite(Some(slot));
        let old = self.retire(defender, slot);
        self.0[defender] = Some(slot);
        old
    }
}

#[cfg(windows)]
thread_local! {
    static LABELS: std::cell::RefCell<Labels> = std::cell::RefCell::default();
    static CONTACT_ROW: std::cell::RefCell<ContactRow> = const { std::cell::RefCell::new(ContactRow(None)) };
}

#[cfg(windows)]
fn clear_rows(base: usize) {
    CONTACT_ROW.with_borrow_mut(|r| r.start(None));
    use mkx_game::addr as a;
    // SAFETY: game thread only. Resolve the current weak handle, never the
    // saved pointer. Reused cells were disowned before their native write.
    unsafe {
        let slots = LABELS.with_borrow_mut(|labels| labels.drain(next_slot(base)));
        if slots == [None; 2] {
            return;
        }
        let check: unsafe extern "system" fn(usize) -> usize =
            core::mem::transmute(base + a::CHECK_PRACTICE_SCREEN);
        let hud = check(base + a::PRACTICE_SCREEN);
        if hud != 0 {
            let set: unsafe extern "system" fn(usize, u32, *const u16) =
                core::mem::transmute(base + a::SET_DAMAGE_TEXT);
            for index in slots.into_iter().flatten() {
                set(hud, index, [0u16].as_ptr());
            }
        }
    }
}

#[cfg(windows)]
pub(crate) unsafe fn before_damage(base: usize) {
    // SAFETY: called immediately before the game thread consumes this cell.
    let next = unsafe { next_slot(base) };
    CONTACT_ROW.with_borrow_mut(|row| row.observe(next));
    LABELS.with_borrow_mut(|labels| labels.overwrite(next));
}

#[cfg(windows)]
unsafe fn next_slot(base: usize) -> Option<Slot> {
    use mkx_game::{addr as a, calls::read};
    let handle = base + a::PRACTICE_SCREEN;
    // SAFETY: game thread on the supported build. Read the engine's weak
    // handle, never dereference the saved screen address.
    unsafe {
        Some(Slot {
            screen: read(handle + 0x10)?,
            generation: read(handle + 0x18)?,
            index: read(base + a::NEXT_DAMAGE_SLOT)?,
        })
    }
}

// Keep at most one label. Contacts in a single simulation tick share
// one recovery boundary. Different recipients make attribution unsafe.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Impact {
    Absent,
    Defender(usize),
    Delayed(usize, State),
    Ambiguous,
}

impl Impact {
    // A row identifies the victim, not the owner of a delayed projectile.
    // Never let an unassigned hit extend the previous recovery interval.
    fn agrees_with(self, pair: [State; 2]) -> bool {
        match self {
            Self::Absent => true,
            Self::Ambiguous => false,
            Self::Delayed(d, _) => {
                matches!(pair[d], State::Hit | State::Block) && pair[1 - d] == State::Ready
            }
            Self::Defender(d) => {
                matches!(pair[d], State::Hit | State::Block) && pair[1 - d] == State::Attack
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Reaction {
    blocked: bool,
    tick: u32,
    defender: usize,
}

impl Reaction {
    fn resolve(self, tick: u32, pair: [State; 2], row: Impact) -> Impact {
        if self.tick != tick {
            return row;
        }
        let d = self.defender;
        if row != Impact::Absent && row != Impact::Defender(d) {
            return Impact::Ambiguous;
        }
        // The game also emits unlabelled notifications during throws and
        // finishers. Only a confirmed block can stand in for a missing row.
        if row == Impact::Absent && !self.blocked {
            return row;
        }
        if pair[1 - d] == State::Ready {
            Impact::Delayed(
                d,
                if self.blocked {
                    State::Block
                } else {
                    State::Hit
                },
            )
        } else if pair[1 - d] == State::Attack && matches!(pair[d], State::Hit | State::Block) {
            // Guard reactions can repeat with damage labels disabled.
            Impact::Defender(d)
        } else {
            row
        }
    }
}

#[cfg(windows)]
thread_local! {
    static FIGHTERS: std::cell::Cell<Option<[usize;2]>> = const {std::cell::Cell::new(None)};
    static REACTION: std::cell::Cell<Option<Result<Reaction,()>>> = const {std::cell::Cell::new(None)};
}

#[cfg(windows)]
pub(crate) unsafe fn observe_reaction(
    base: usize,
    game: usize,
    victim: usize,
    blocked: u32,
    reaction: usize,
) {
    use mkx_game::{addr as a, calls::read};
    // Only armed by a valid playback or offline practice snapshot on this thread.
    let Some(fighters) = FIGHTERS.get() else {
        return;
    };
    let Some(d) = fighters.iter().position(|&obj| obj == victim) else {
        return;
    };
    if game == 0 || reaction == 0 {
        return;
    }
    // SAFETY: synchronous notification for this live reaction. The native
    // accessor checks the attacker handle. No reaction pointer escapes the call.
    unsafe {
        if read::<usize>(base + a::FG_GAME_INFO_PTR as usize) != Some(game) {
            return;
        }
        let attacker: unsafe extern "system" fn(usize) -> usize =
            core::mem::transmute(base + a::REACTION_ATTACKER);
        let Some(tick) = read::<u32>(game + a::FGI_TICK) else {
            return;
        };
        let owned = attacker(reaction) == fighters[1 - d];
        let event = Ok(Reaction {
            tick,
            defender: d,
            blocked: blocked == 1,
        });
        let conflict = REACTION.get().is_some_and(|last| last != event);
        REACTION.set(Some(if owned && blocked <= 1 && !conflict {
            event
        } else {
            Err(())
        }));
    }
}

struct Damage {
    strike: bool,
    object: usize,
    tick: u32,
    slot: Option<Slot>,
    prefix: String,
    percent: u8,
    ambiguous: bool,
    covered: bool,
}

impl Damage {
    fn record(pending: &mut Option<Self>, mut next: Self) {
        if let Some(old) = pending.as_mut().filter(|r| r.tick == next.tick && r.strike) {
            if !next.strike {
                // Preserve the impact but never repaint a slot under a newer popup.
                old.covered = true;
                return;
            }
            next.ambiguous = old.ambiguous || old.object != next.object;
        }
        *pending = Some(next);
    }

    fn impact(&self, tick: u32, fighters: [usize; 2]) -> Impact {
        if !self.strike || self.tick != tick {
            return Impact::Absent;
        }
        if self.ambiguous {
            return Impact::Ambiguous;
        }
        fighters
            .iter()
            .position(|&obj| obj == self.object)
            .map_or(Impact::Ambiguous, Impact::Defender)
    }
}

#[cfg(windows)]
thread_local! {
    static DAMAGE: std::cell::RefCell<Option<Damage>> = const {std::cell::RefCell::new(None)};
}

#[cfg(windows)]
pub(crate) unsafe fn popup(
    base: usize,
    kind: i32,
    object: usize,
    text: *const i8,
    show: unsafe extern "system" fn(i32, usize, *const i8),
) {
    use mkx_game::{
        addr as a,
        calls::{read, read_cstr},
    };
    // SAFETY: DisplayDamage supplies a 64-byte percentage buffer. GetHitMessage
    // returns the same localized UTF-16 string used by AddDamageText.
    unsafe {
        let slot = next_slot(base);
        before_damage(base);
        // A new native popup can arrive before Meter sees the next
        // reaction. Retire only our previous composite for this defender.
        if let Some(current) = slot
            && object != 0
        {
            let get: unsafe extern "system" fn(i32) -> usize =
                core::mem::transmute(base + a::GET_FIGHTER);
            if let Some(d) = (0..2).find(|i| get(*i) == object)
                && let Some(old) =
                    LABELS.with_borrow_mut(|labels| labels.retire(d as usize, current))
            {
                let check: unsafe extern "system" fn(usize) -> usize =
                    core::mem::transmute(base + a::CHECK_PRACTICE_SCREEN);
                let hud = check(base + a::PRACTICE_SCREEN);
                if hud != 0 {
                    let set: unsafe extern "system" fn(usize, u32, *const u16) =
                        core::mem::transmute(base + a::SET_DAMAGE_TEXT);
                    set(hud, old, [0u16].as_ptr());
                }
            }
        }
        show(kind, object, text);
        let Some(gi) = read::<usize>(base + a::FG_GAME_INFO_PTR as usize).filter(|v| *v != 0)
        else {
            return;
        };
        if object == 0 || text.is_null() {
            return;
        }
        let tick = read::<u32>(gi + a::FGI_TICK).unwrap_or_default();
        let pct = read_cstr(text as usize, 64);
        let percent = pct
            .trim_end_matches('%')
            .parse::<f32>()
            .unwrap_or_default()
            .abs()
            .round()
            .min(100.0) as u8;
        let mut prefix = pct;
        let message: unsafe extern "system" fn(*mut u64, i32, *mut *const u16) -> usize =
            core::mem::transmute(base + a::GET_HIT_MESSAGE);
        let mut name = 0u64;
        let mut label = core::ptr::null();
        message(&mut name, kind, &mut label);
        if !label.is_null() {
            let len = (0..64).take_while(|i| *label.add(*i) != 0).count();
            if len > 0 && len < 64 {
                if !prefix.is_empty() {
                    prefix.push_str("   ");
                }
                prefix.push_str(&String::from_utf16_lossy(core::slice::from_raw_parts(
                    label, len,
                )));
            }
        }
        let slot = slot.filter(|s| s.index < 10 && next_slot(base).is_some_and(|n| s.precedes(n)));
        if matches!(kind, 0..=3) {
            CONTACT_ROW.with_borrow_mut(|row| row.start(slot));
        }
        DAMAGE.with_borrow_mut(|pending| {
            Damage::record(
                pending,
                Damage {
                    ambiguous: false,
                    covered: false,
                    strike: matches!(kind, 0..=3),
                    object,
                    tick,
                    slot,
                    prefix,
                    percent,
                },
            )
        });
    }
}

#[cfg(windows)]
#[derive(Default)]
struct Display {
    hold: Option<Hold>,
    preview: Option<(Slot, u32)>,
    interrupted: bool,
    contact_tick: u32,
    damage: Option<Damage>,
}

#[cfg(windows)]
impl Display {
    unsafe fn draw(
        &mut self,
        base: usize,
        tick: u32,
        objects: [usize; 2],
        value: Option<(usize, State, i32, bool)>,
        active: bool,
    ) {
        use mkx_game::addr as a;
        use std::ffi::CString;
        let now = std::time::Instant::now();
        // SAFETY: all operations are on the game thread with the live HUD.
        // Never write a provisional value into a recycled damage slot.
        unsafe {
            let check: unsafe extern "system" fn(usize) -> usize =
                core::mem::transmute(base + a::CHECK_PRACTICE_SCREEN);
            let trigger: unsafe extern "system" fn(usize, u32) =
                core::mem::transmute(base + a::TRIGGER_DAMAGE);
            let set: unsafe extern "system" fn(usize, u32, *const u16) =
                core::mem::transmute(base + a::SET_DAMAGE_TEXT);
            let cursor = next_slot(base);
            let tracked = CONTACT_ROW.with_borrow_mut(|row| row.observe(cursor));
            let original = self.damage.as_ref().and_then(|r| r.slot);
            let retained = original.filter(|s| Some(*s) == tracked);
            if let Some((slot, started)) = self.preview {
                if value.is_none() && active {
                    return;
                }
                self.preview = None;
                if let Some(next) = cursor
                    .filter(|n| retained == Some(slot) || (original.is_none() && slot.precedes(*n)))
                {
                    let hud = check(base + a::PRACTICE_SCREEN);
                    if hud == 0 {
                        return;
                    }
                    let prefix = self.damage.as_ref().map_or("", |r| r.prefix.as_str());
                    let wide = row(prefix, value.map(|(_, _, delta, _)| delta));
                    set(hud, slot.index, wide.as_ptr());
                    if let Some((_, _, delta, true)) = value {
                        if tick.saturating_sub(started) >= 15 {
                            trigger(hud, slot.index);
                        }
                        self.hold = Hold::new(tick, delta, slot, next, now);
                    } else if value.is_some() {
                        self.preview = Some((slot, started));
                    }
                    return;
                }
                // Do not reissue the old hit's percentage over a newer hit.
                self.interrupted = true;
            }
            if let Some((d, _, delta, finished)) = value {
                if self.interrupted {
                    return;
                }
                self.hold = None;
                let hud = check(base + a::PRACTICE_SCREEN);
                if hud == 0 {
                    return;
                }
                if original.is_some() && retained.is_none() {
                    self.interrupted = true;
                    return;
                }
                let existing = retained;
                let slot = if let Some(slot) = existing {
                    let clear: unsafe extern "system" fn(usize, u32, *const u16) =
                        core::mem::transmute(base + a::SET_HIT_TEXT);
                    clear(hud, slot.index, [0u16].as_ptr());
                    slot
                } else {
                    let Some(slot) = next_slot(base) else { return };
                    let Ok(label) = CString::new(number(delta)) else {
                        return;
                    };
                    let show: unsafe extern "system" fn(i32, usize, *const i8) =
                        core::mem::transmute(base + a::ADD_DAMAGE_TEXT);
                    before_damage(base);
                    show(19, objects[d], label.as_ptr());
                    slot
                };
                let Some(next) = next_slot(base).filter(|n| {
                    if existing.is_some() {
                        Some(*n) == cursor
                    } else {
                        slot.index < 10 && slot.precedes(*n)
                    }
                }) else {
                    return;
                };
                let prefix = self.damage.as_ref().map_or("", |r| r.prefix.as_str());
                if !prefix.is_empty() {
                    let wide = row(prefix, Some(delta));
                    set(hud, slot.index, wide.as_ptr());
                }
                if existing.is_some() && tick.saturating_sub(self.contact_tick) >= 15 {
                    trigger(hud, slot.index);
                }
                if crate::damage::tracks_cells()
                    && let Some(old) = LABELS.with_borrow_mut(|labels| labels.replace(d, slot))
                {
                    set(hud, old, [0u16].as_ptr());
                }
                if finished {
                    self.hold = Hold::new(tick, delta, slot, next, now);
                } else {
                    self.preview = Some((slot, tick));
                }
            } else if self.hold.is_some()
                && let Some(index) = Hold::poll(&mut self.hold, tick, next_slot(base), now)
            {
                let hud = check(base + a::PRACTICE_SCREEN);
                if hud != 0 {
                    trigger(hud, index);
                }
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn sample(base: usize, replay: bool, header: impl FnOnce() -> Option<usize>) {
    use mkx_game::{addr as a, calls::read};
    use std::cell::RefCell;
    #[derive(Default)]
    struct View {
        key: (usize, u32, [usize; 2], Option<u32>),
        meter: Meter,
        display: Display,
        panel: crate::combo::Panel,
        shortcuts: Shortcuts,
        contact_mode: Mode,
        rows: bool,
    }
    thread_local! {
        static MODE: std::cell::Cell<Mode> = const { std::cell::Cell::new(Mode::Table) };
        static VIEW: RefCell<View> = RefCell::default();
    }
    // SAFETY: game thread on the validated Steam build. Read active fighter
    // objects only within this frame. No saved pointer is ever dereferenced.
    let snapshot = || unsafe {
        let gi = read::<usize>(base + a::FG_GAME_INFO_PTR as usize).filter(|v| *v != 0)?;
        let (key, rows, practice) = if replay {
            let h = header()?;
            if !replay_allowed(
                h,
                read(gi + a::FGI_PLAYBACK_HEADER)?,
                read(base + a::PLAYBACK_RUNNING)?,
                read(base + a::PLAYBACK_INFO)?,
            ) {
                return None;
            }
            (h, true, None)
        } else {
            if !practice_allowed(
                read(gi + a::FGI_GAME_MODE)?,
                read(base + a::PLAYBACK_RUNNING)?,
                || {
                    let game =
                        read::<usize>(base + a::GAME_INFO_PTR as usize).filter(|v| *v != 0)?;
                    read(game + a::GAME_INFO_ONLINE)
                },
            ) {
                return None;
            }
            (
                gi,
                practice_rows(
                    read(base + a::PRACTICE_HUD)?,
                    read(base + a::PRACTICE_DAMAGE)?,
                )?,
                Some(crate::damage::practice_epoch()?),
            )
        };
        let get: unsafe extern "system" fn(i32) -> usize =
            core::mem::transmute(base + a::GET_FIGHTER);
        let obj = [get(0), get(1)];
        if obj.contains(&0) || obj[0] == obj[1] {
            return None;
        }
        let flags = [
            read::<u32>(obj[0] + a::FIGHTER_STATE)?,
            read::<u32>(obj[1] + a::FIGHTER_STATE)?,
        ];
        Some((
            (key, read::<u32>(gi + a::FGI_ROUND_NUMBER)?, obj, practice),
            read::<u32>(gi + a::FGI_TICK)?,
            flags,
            rows,
            if replay {
                read::<u32>(gi + a::PAUSE_FLAGS)?
            } else {
                0
            },
        ))
    };
    let Some((key, tick, flags, rows, pause_flags)) = snapshot() else {
        FIGHTERS.set(None);
        REACTION.set(None);
        crate::damage::active(false);
        VIEW.with_borrow_mut(|v| {
            if v.key.0 == 0 {
                return;
            }
            clear_rows(base);
            DAMAGE.set(None);
            v.panel.clear(base);
            *v = View::default();
        });
        return;
    };
    FIGHTERS.set(Some(key.2));
    crate::damage::active(rows);
    let active = crate::playback::game_window_active();
    // SAFETY: query only the HUD shortcuts while this game is active.
    let down =
        |vk| unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) < 0 };
    VIEW.with_borrow_mut(|v| {
        if v.key != key || v.meter.rewound(tick) {
            if !replay && v.key.3 != key.3 {
                // ResetMatch clears the native cells itself. A saved index
                // may now refer to a new popup on the same screen.
                LABELS.set(Labels::default());
                CONTACT_ROW.set(ContactRow::default());
            } else {
                clear_rows(base);
            }
            v.panel.clear(base);
            DAMAGE.set(None);
            REACTION.set(None);
            *v = View {
                key,
                rows,
                ..View::default()
            };
        } else if rows != v.rows {
            clear_rows(base);
            if !rows {
                v.panel.hide_damage(base);
            }
            DAMAGE.set(None);
            v.display = Display {
                interrupted: true,
                ..Display::default()
            };
            v.rows = rows;
        }
        let keys = v.shortcuts.poll(active, down);
        let label = match keys {
            8 => crate::damage::toggle_backdrop().map(|visible| {
                crate::ipc::send(mkx_ipc::Event::Backdrop { visible });
                if visible {
                    (c"BG ON", c"+", "Фон вкл.")
                } else {
                    (c"BG OFF", c"-", "Фон выкл.")
                }
            }),
            _ => Mode::select(keys).map(|mode| {
                MODE.set(mode);
                #[cfg(feature = "in-game-overlay")]
                HUD_MODE.store(mode as u32, Ordering::Relaxed);
                let (english, fallback) = match mode {
                    Mode::Live => (c"1 LIVE", c"1"),
                    Mode::Final => (c"2 FINAL", c"2"),
                    Mode::Table => (c"3 TABLE", c"3"),
                };
                (
                    english,
                    fallback,
                    mkx_ipc::frame_labels(false)[mode as usize],
                )
            }),
        };
        if let Some((english, fallback, russian)) = label {
            // The game formatter takes ASCII. Replace only the cell just
            // created, using the same UTF-16 setter as the damage row.
            let localized = !mkx_locale::english();
            let label = if localized { fallback } else { english };
            // SAFETY: on the game thread, validate screen generation and cursor
            // before updating the row. The formatter copies this static label.
            unsafe {
                let show: unsafe extern "system" fn(i32, usize, *const i8) =
                    core::mem::transmute(base + a::ADD_DAMAGE_TEXT);
                let slot = if localized { next_slot(base) } else { None };
                before_damage(base);
                show(19, key.2[0], label.as_ptr());
                if let Some(slot) = slot
                    && slot.index < 10
                    && next_slot(base).is_some_and(|next| slot.precedes(next))
                {
                    let check: unsafe extern "system" fn(usize) -> usize =
                        core::mem::transmute(base + a::CHECK_PRACTICE_SCREEN);
                    let hud = check(base + a::PRACTICE_SCREEN);
                    if hud != 0 {
                        let set: unsafe extern "system" fn(usize, u32, *const u16) =
                            core::mem::transmute(base + a::SET_DAMAGE_TEXT);
                        let wide = row(russian, None);
                        set(hud, slot.index, wide.as_ptr());
                    }
                }
            }
        }
        if !v.meter.should_sample(tick, pause_flags) {
            return;
        }
        let impact = DAMAGE.with_borrow(|damage| {
            damage
                .as_ref()
                .map_or(Impact::Absent, |row| row.impact(tick, key.2))
        });
        let impact = match REACTION.take() {
            Some(Ok(event)) => event.resolve(tick, flags.map(state), impact),
            Some(Err(())) => Impact::Ambiguous,
            None => impact,
        };
        if !impact.agrees_with(flags.map(state)) {
            DAMAGE.set(None);
            v.panel.clear(base);
        }
        let wakeup = v.meter.contact.as_ref().and_then(|c| {
            let d = c.defender;
            if state(flags[d]) != State::Down || c.free[d].is_some() {
                return None;
            }
            for offset in a::FIGHTER_PROCS {
                // SAFETY: the snapshot holds the live fighter on the game thread.
                let proc = unsafe { read::<usize>(key.2[d] + offset) }?;
                if proc == 0 {
                    continue;
                }
                // SAFETY: a live VMProc owns its inline move identifier.
                let function = unsafe { read::<u32>(proc + a::PROC_FUNCTION) }?;
                if wakeup_move(function) {
                    return Some(d);
                }
            }
            None
        });
        v.meter.check_dash(tick, flags, |i| {
            let obj = key.2[i];
            // SAFETY: the snapshot holds this fighter on the game thread.
            // Only inspect its primary move on the first tick of a dash.
            unsafe {
                let prior = read::<u32>(obj + a::FIGHTER_PREVIOUS_STATE)?;
                let proc = read::<usize>(obj + a::FIGHTER_PROCS[0])?;
                if proc == 0 {
                    return None;
                }
                Some((prior, read::<u32>(proc + a::PROC_FUNCTION)?))
            }
        });
        let result = v.meter.sample_tick(tick, flags, impact, wakeup);
        let value = if let Some((d, kind, delta)) = result {
            Some((d, kind, delta, true))
        } else if let Some(c) = v.meter.contact.as_ref() {
            if tick == c.start {
                v.contact_mode = MODE.get();
                // Never let an earlier preview claim the new damage slot.
                v.display = Display {
                    contact_tick: tick,
                    ..Display::default()
                };
                v.panel.clear(base);
            }
            if rows
                && !v.display.interrupted
                && v.display.damage.is_none()
                && tick.saturating_sub(c.start) <= 2
            {
                v.display.damage = DAMAGE
                    .take()
                    .filter(|r| r.object == key.2[c.defender] && r.tick.abs_diff(c.start) <= 2);
                v.display.interrupted = v.display.damage.as_ref().is_some_and(|r| r.covered);
            }
            let d = c.defender;
            // SAFETY: current objects validated for this frame above.
            v.contact_mode
                .preview(c, tick, || unsafe { reference(base, key.2, c) })
                .map(|delta| (d, c.kind, delta, false))
        } else {
            None
        };
        v.panel.update(
            base,
            tick,
            value.and_then(|(d, kind, delta, _)| {
                (kind == State::Block).then_some((
                    1 - d,
                    delta,
                    v.display.damage.as_ref().map(|r| r.percent),
                ))
            }),
        );
        if !rows {
            return;
        }
        // SAFETY: same active context and fighter objects as the snapshot.
        unsafe {
            v.display.draw(
                base,
                tick,
                key.2,
                value,
                v.meter.contact.as_ref().is_some_and(|c| !c.follow_up),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paused_live_block_consumes_each_tick_only_when_it_runs() {
        let mut meter = Meter::default();
        meter.step(9982, [0; 2]);
        meter.step(9983, [0x4b00, 0x5200]);
        for tick in 9984..=9992 {
            for _ in 0..3 {
                assert!(!meter.should_sample(tick, crate::pause::REPLAY));
                assert!(!meter.should_sample(tick, crate::pause::REPLAY | 4));
            }
            assert!(meter.should_sample(tick, 0));
            let result = meter.step(tick, [0, if tick == 9992 { 0 } else { 0x5200 }]);
            assert!(!meter.should_sample(tick, 0));
            if tick == 9992 {
                assert_eq!(result, Some((0, State::Block, -8)));
            } else {
                assert_eq!(result, None);
                let c = meter.contact.as_ref().unwrap();
                assert_eq!(
                    Mode::Live.preview(c, tick, || panic!()),
                    Some(9983 - tick as i32)
                );
            }
        }
    }

    #[test]
    fn localized_contact_row_and_compact_mode() {
        for (prefix, delta, expected) in [
            ("1.00%   СРЕДНИЙ", -11, "1.00%   СРЕДНИЙ   -11"),
            ("2%   LOW", 2, "2%   LOW   +2"),
            ("", 0, "0"),
        ] {
            let wide = row(prefix, Some(delta));
            assert!(is_row(&wide));
            assert_eq!(String::from_utf16_lossy(&wide[..wide.len() - 1]), expected);
        }
        assert!(!is_row(&row("2%   LOW", None)));
    }

    #[test]
    fn original_lab_hud_avoids_meters_and_loader_reload() {
        let map = mkx_ipc::LabKeys::new([0x71, 0x72, 0x73, 0x74, 0x75]);
        let mut state = Shortcuts::default();
        let mut press = |keys: &[i32]| state.poll_with(true, |vk| keys.contains(&vk), Some(&map));
        assert_eq!(press(&[]), 0);
        for key in 0x70..=0x7b {
            assert_eq!(press(&[0x11, key]), 0);
        }
        for i in 0..4 {
            assert_eq!(press(&[]), 0);
            assert_eq!(press(&[0x10, 0x36 + i]), 1 << i);
            assert_eq!(press(&[0x10, 0x36 + i]), 0);
            assert_eq!(press(&[]), 0);
            assert_eq!(press(&[0x10, 0x11, 0x36 + i]), 0);
        }
    }
    #[test]
    fn hud_requires_fresh_ctrl_chord_even_after_rebind() {
        let mut keys = Shortcuts::default();
        assert_eq!(keys.poll(false, |_| panic!()), 0);
        let mut press = |held: &[i32]| keys.poll(true, |vk| held.contains(&vk));
        assert_eq!(press(&[0x11, 0x73]), 0);
        press(&[]);
        assert_eq!(press(&[0x11, 0x74]), 0);
        for extra in [0x10, 0x12, 0x5b, 0x5c, 0x70] {
            press(&[]);
            assert_eq!(press(&[0x11, 0x73, extra]), 0);
            assert_eq!(press(&[0x11, 0x73]), 0);
        }
        press(&[]);
        assert_eq!(press(&[0x73]), 0);
        assert_eq!(press(&[0x11, 0x73]), 0);
        press(&[]);
        assert_eq!(press(&[0x11, 0x73]), 8);
        assert_eq!(press(&[0x11, 0x73]), 0);
        press(&[]);
        set_keys(HudKeys::default().assign(3, 12));
        assert_eq!(press(&[0x11, 0x7b]), 0);
        press(&[]);
        assert_eq!(press(&[0x11, 0x7b]), 8);
        set_keys(HudKeys::default());
    }

    #[test]
    fn only_our_visible_replay_or_confirmed_offline_practice_enables_the_meter() {
        assert!(replay_allowed(42, 42, 1, 1));
        for (expected, actual, running, info) in [
            (0, 0, 1, 1),
            (42, 41, 1, 1),
            (42, 42, 0, 1),
            (42, 42, 1, 0),
            (42, 42, 2, 1),
            (42, 42, 1, 2),
        ] {
            assert!(!replay_allowed(expected, actual, running, info));
        }
        for mode in [-1, 0, 1, 3, 4, 5, 6, 7, 8, i32::MAX] {
            assert!(!practice_allowed(mode, 0, || unreachable!()));
        }
        assert!(!practice_allowed(2, 1, || unreachable!()));
        for online in [None, Some(1), Some(2), Some(u32::MAX)] {
            assert!(!practice_allowed(2, 0, || online));
        }
        assert!(practice_allowed(2, 0, || Some(0)));
    }

    #[test]
    fn practice_damage_toggle_keeps_counter_only_with_visible_hud() {
        assert_eq!(practice_rows(0, 0), Some(true));
        assert_eq!(practice_rows(0, 1), Some(false));
        for (hud, damage) in [(1, 0), (1, 1), (255, 0), (0, 255)] {
            assert_eq!(practice_rows(hud, damage), None);
        }
    }

    #[test]
    fn native_popup_keeps_the_strike_until_the_ring_reuses_it() {
        let slot = |index| Slot {
            screen: 5,
            generation: 1,
            index,
        };
        for start in 0..10 {
            assert!(slot(start).precedes(slot((start + 1) % 10)));
            let mut row = ContactRow::default();
            row.start(Some(slot(start)));
            for step in 1..10 {
                let next = Some(slot((start + step) % 10));
                assert_eq!(row.observe(next), Some(slot(start)));
                assert_eq!(row.observe(next), Some(slot(start)));
            }
            assert_eq!(row.observe(Some(slot(start))), None);
            assert_eq!(row.observe(Some(slot((start + 1) % 10))), None);
        }
        for stale in [
            None,
            Some(slot(10)),
            Some(slot(4)),
            Some(Slot {
                screen: 6,
                ..slot(7)
            }),
            Some(Slot {
                generation: 2,
                ..slot(7)
            }),
        ] {
            let mut row = ContactRow::default();
            row.start(Some(slot(3)));
            assert_eq!(row.observe(Some(slot(6))), Some(slot(3)));
            assert_eq!(row.observe(stale), None);
            assert_eq!(row.observe(Some(slot(7))), None);
        }
    }

    #[test]
    fn late_result_extends_the_strike_not_the_regeneration_popup() {
        let now = std::time::Instant::now();
        let strike = Slot {
            screen: 5,
            generation: 1,
            index: 9,
        };
        let cursor = Slot { index: 1, ..strike };
        let mut hold = Hold::new(100, 1, strike, cursor, now);
        assert_eq!(Hold::poll(&mut hold, 101, Some(cursor), now), Some(9));
        assert!(hold.is_none());
        for invalid in [
            strike,
            Slot {
                generation: 2,
                ..cursor
            },
            Slot {
                index: 10,
                ..cursor
            },
        ] {
            assert!(Hold::new(100, 1, strike, invalid, now).is_none());
        }
        let mut hold = Hold::new(100, 1, strike, cursor, now);
        let changed = Slot { index: 2, ..cursor };
        assert_eq!(Hold::poll(&mut hold, 101, Some(changed), now), None);
        assert!(hold.is_none());
    }

    #[test]
    fn reset_releases_only_live_owned_cells_once() {
        let slot = Slot {
            screen: 5,
            generation: 1,
            index: 8,
        };
        let other = Slot { index: 9, ..slot };
        let next = Slot { index: 0, ..slot };
        let mut labels = Labels([Some(slot), Some(other)]);
        assert_eq!(labels.drain(Some(next)), [Some(8), Some(9)]);
        assert_eq!(labels.drain(Some(next)), [None; 2]);
        for stale in [
            None,
            Some(Slot { screen: 6, ..next }),
            Some(Slot {
                generation: 2,
                ..next
            }),
            Some(Slot { index: 10, ..next }),
        ] {
            labels.replace(0, slot);
            assert_eq!(labels.drain(stale), [None; 2]);
            assert_eq!(labels.drain(Some(next)), [None; 2]);
        }
        labels.replace(0, slot);
        labels.replace(1, other);
        labels.overwrite(Some(other));
        assert_eq!(labels.drain(Some(slot)), [None; 2]);
    }

    #[test]
    fn simultaneous_recovery_is_zero_only_within_the_same_practice_session() {
        // Resetting positions leaves the tick, round and fighter objects intact.
        // Replay the same final flags with and without a fresh measurement.
        let mut meter = Meter::default();
        meter.step(4711, [0; 2]);
        for tick in 4712..4726 {
            assert_eq!(meter.step(tick, [0x4600, 0x5200]), None);
        }
        assert_eq!(meter.step(4726, [0; 2]), Some((0, State::Hit, 0)));
        let mut reset = Meter::default();
        assert_eq!(reset.step(4726, [0; 2]), None);
        assert_eq!(reset.step(4727, [0x4600, 0x5200]), None);
        assert_eq!(reset.step(4728, [0x4600, 0]), None);
        assert_eq!(reset.step(4729, [0; 2]), Some((0, State::Hit, 1)));
    }

    #[test]
    fn restart_with_same_fighters_is_distinct_from_pause() {
        let mut meter = Meter::default();
        assert!(!meter.rewound(0));
        meter.step(80, [0, 0]);
        meter.step(81, [0x1000, 0x4a00]);
        assert!(meter.contact.is_some());
        assert!(!meter.rewound(81));
        assert!(!meter.rewound(82));
        assert!(meter.rewound(0));
    }

    #[test]
    fn replace_only_the_same_fighters_owned_number() {
        let mut labels = Labels::default();
        let slot = |index| Slot {
            index,
            screen: 4,
            generation: 7,
        };
        assert_eq!(labels.replace(0, slot(8)), None);
        assert_eq!(labels.replace(1, slot(9)), None);
        labels.overwrite(Some(slot(0)));
        assert_eq!(labels.replace(0, slot(1)), Some(8));
        labels.overwrite(Some(slot(9)));
        assert_eq!(labels.replace(1, slot(2)), None);
        assert_eq!(
            labels.replace(
                0,
                Slot {
                    generation: 8,
                    ..slot(3)
                }
            ),
            None
        );
        assert_eq!(labels.retire(0, slot(4)), None);
        assert_eq!(labels.retire(1, slot(4)), Some(2));
        assert_eq!(labels.retire(1, slot(5)), None);
        labels.overwrite(None);
        assert_eq!(labels.replace(0, slot(4)), None);
    }

    #[test]
    fn live_count_stops_on_a_follow_up() {
        let mut m = Meter::default();
        for (t, pair) in [
            [0, 0],
            [0x5200, 0x4600],
            [0, 0x4600],
            [0x5200, 0x4600],
            [0, 0x4600],
        ]
        .into_iter()
        .enumerate()
        {
            m.step(t as u32, pair);
            if t >= 2 {
                let c = m.contact.as_ref().unwrap();
                assert_eq!(
                    Mode::Live.preview(c, t as u32, || panic!()),
                    (t == 2).then_some(1)
                );
            }
        }
    }

    #[test]
    fn modes_have_distinct_timing() {
        let mut c = Contact {
            defender: 0,
            kind: State::Block,
            start: 50,
            free: [None; 2],
            follow_up: false,
            delayed: None,
        };
        assert_eq!(Mode::default(), Mode::Table);
        assert_eq!(Mode::select(3), None);
        assert_eq!(Mode::select(2), Some(Mode::Final));
        assert_eq!(Mode::select(4), Some(Mode::Table));
        assert_eq!(Mode::select(1), Some(Mode::Live));
        assert_eq!(Mode::Table.preview(&c, 50, || panic!()), None);
        assert_eq!(Mode::Table.preview(&c, 51, || Some(-5)), Some(-5));
        assert_eq!(Mode::Table.preview(&c, 52, || panic!()), None);
        assert_eq!(Mode::Live.preview(&c, 51, || panic!()), None);
        c.free[0] = Some(61);
        assert_eq!(Mode::Final.preview(&c, 61, || panic!()), None);
        assert_eq!(Mode::Live.preview(&c, 61, || panic!()), Some(-1));
        assert_eq!(Mode::Live.preview(&c, 64, || panic!()), Some(-4));
        c.defender = 1;
        assert_eq!(Mode::Live.preview(&c, 64, || panic!()), Some(4));
    }
    #[test]
    fn overlapping_moves_do_not_swap_table_estimates() {
        let mut c = Contact {
            defender: 1,
            kind: State::Hit,
            start: 7906,
            free: [None; 2],
            follow_up: false,
            delayed: None,
        };
        let active = 1105630616;
        let earlier = 4066427422;
        assert_eq!(reference_key(active, [active, 7906, 1], &c), Some(active));
        c.start = 7917;
        assert_eq!(reference_key(active, [earlier, 7917, 1], &c), None);
        assert_eq!(reference_key(active, [active, 7906, 1], &c), None);
        assert_eq!(reference_key(active, [active, 7917, 2], &c), None);
        c.kind = State::Block;
        assert_eq!(reference_key(active, [active, 7917, 2], &c), Some(active));
        for invalid in [0, u32::MAX] {
            assert_eq!(reference_key(invalid, [invalid, 7917, 2], &c), None);
        }
    }

    #[test]
    fn reference_uses_resolved_reaction() {
        assert_eq!(table_value(State::Block, [10, 20, 17, 14]), Some(-3));
        assert_eq!(table_value(State::Hit, [10, 20, 17, 14]), Some(4));
        assert_eq!(table_value(State::Hit, [0; 4]), None);
        assert_eq!(table_value(State::Block, [0, 20, i32::MAX, 0]), None);
    }

    #[test]
    fn native_label_is_only_a_number() {
        for label in ["+10", "-3", "0", "-120"] {
            assert!(is_number(
                &label.encode_utf16().chain([0]).collect::<Vec<_>>()
            ));
        }
        for label in [
            "0.1%",
            "0%",
            "1 LIVE",
            "+",
            "3 TABLE",
            "Счётчик",
            "Итог",
            "Таблица",
            "",
        ] {
            assert!(!is_number(&label.encode_utf16().collect::<Vec<_>>()));
        }
        assert_eq!(number(10), "+10");
        assert_eq!(number(-3), "-3");
        assert_eq!(number(0), "0");
    }

    #[test]
    fn extend_positive_once_before_fade() {
        let now = std::time::Instant::now();
        let slot = Slot {
            screen: 1,
            generation: 2,
            index: 9,
        };
        let next = Slot { index: 0, ..slot };
        for delta in [-3, 0, 1, 2, 11, 30, 120] {
            let mut hold = Hold::new(0, delta, slot, next, now);
            for t in 0..=32 {
                assert_eq!(
                    Hold::poll(&mut hold, t, Some(next), now),
                    (delta > 0 && t == delta.min(30) as u32).then_some(9)
                );
                assert_eq!(Hold::poll(&mut hold, t, Some(next), now), None);
            }
        }
    }

    #[test]
    fn cancel_on_new_damage_replacement_gap_pause_or_reset() {
        let now = std::time::Instant::now();
        let slot = Slot {
            screen: 1,
            generation: 2,
            index: 3,
        };
        let next = Slot { index: 4, ..slot };
        for (tick, current, delay) in [
            (11, None, 0),
            (11, Some(Slot { index: 5, ..next }), 0),
            (
                11,
                Some(Slot {
                    generation: 3,
                    ..next
                }),
                0,
            ),
            (11, Some(Slot { screen: 2, ..next }), 0),
            (9, Some(next), 0),
            (12, Some(next), 0),
            (11, Some(next), 600),
        ] {
            let mut hold = Hold::new(10, 2, slot, next, now);
            assert!(hold.is_some());
            assert_eq!(
                Hold::poll(
                    &mut hold,
                    tick,
                    current,
                    now + std::time::Duration::from_millis(delay)
                ),
                None
            );
            assert!(hold.is_none());
        }
    }

    fn damage(tick: u32, object: usize, strike: bool, index: u32) -> Damage {
        Damage {
            tick,
            object,
            strike,
            slot: Some(Slot {
                screen: 1,
                generation: 1,
                index,
            }),
            prefix: format!("{index}%"),
            percent: index as u8,
            ambiguous: false,
            covered: false,
        }
    }

    #[test]
    fn strike_and_auxiliary_popup_keep_the_same_target_in_either_order() {
        for first in [false, true] {
            let mut rows = None;
            Damage::record(&mut rows, damage(9919, 10, first, 3));
            Damage::record(&mut rows, damage(9919, 10, !first, 4));
            let row = rows.unwrap();
            assert_eq!(row.impact(9919, [10, 20]), Impact::Defender(0));
            assert_eq!(row.impact(9920, [10, 20]), Impact::Absent);
            assert_eq!(row.covered, first);
            assert_eq!(row.slot.unwrap().index, if first { 3 } else { 4 });
        }
    }

    #[test]
    fn same_tick_contacts_use_latest_label_and_never_undo_a_trade() {
        let mut rows = None;
        for index in [1, 1, 2] {
            Damage::record(&mut rows, damage(11658, 20, true, index));
        }
        let row = rows.as_ref().unwrap();
        assert_eq!(row.impact(11658, [10, 20]), Impact::Defender(1));
        assert_eq!((&*row.prefix, row.percent), ("2%", 2));
        for object in [10, 20] {
            Damage::record(&mut rows, damage(11658, object, true, 3));
            let impact = rows.as_ref().unwrap().impact(11658, [10, 20]);
            assert_eq!(impact, Impact::Ambiguous);
            let mut meter = Meter::default();
            meter.step(11657, [0; 2]);
            meter.sample_tick(11658, [0x5200, 0x4600], impact, None);
            assert!(meter.contact.is_none());
        }
        Damage::record(&mut rows, damage(11659, 10, true, 4));
        assert_eq!(rows.unwrap().impact(11659, [10, 20]), Impact::Defender(0));
    }

    #[test]
    fn simultaneous_reactions_do_not_pick_the_last_damage_row() {
        for last in [Some(0), Some(1), None] {
            let mut m = Meter::default();
            m.step(11656, [0; 2]);
            m.step(11657, [0x5200, 0x4600]);
            assert_eq!(m.observe(11658, [0x4600; 2], last), None);
            assert!(m.contact.is_none());
            assert_eq!(m.step(11659, [0; 2]), None);
        }
    }

    #[test]
    fn a_reaction_must_agree_with_the_damage_recipient() {
        let mut m = Meter::default();
        m.step(0, [0; 2]);
        m.observe(1, [0x5200, 0x4600], Some(0));
        assert!(m.contact.is_none());
        assert_eq!(m.step(2, [0; 2]), None);
    }

    #[test]
    fn separated_hit_block_hit_keeps_three_results_and_restarts_live() {
        // Reconstruct recovery boundaries from the same replay in TABLE,
        // LIVE and FINAL. Mirror the sequence to cover both HUD sides.
        for d in 0..2 {
            let mut m = Meter::default();
            m.step(747, [0; 2]);
            for (start, kind, attacker_free, defender_free, delta) in [
                (748, State::Hit, 763, 777, 14),
                (782, State::Block, 817, 806, -11),
                (826, State::Hit, 841, 855, 14),
            ] {
                for t in m.last.unwrap().0 + 1..=attacker_free.max(defender_free) {
                    let mut flags = [0; 2];
                    if t < attacker_free {
                        flags[1 - d] = 0x5200;
                    }
                    if (start..defender_free).contains(&t) {
                        flags[d] = if t == start || kind == State::Hit {
                            0x4600
                        } else {
                            0x4a00
                        };
                    }
                    let result = m.observe(t, flags, (t == start).then_some(d));
                    if t == attacker_free.max(defender_free) {
                        assert_eq!(result, Some((d, kind, delta)));
                        assert!(m.contact.is_none());
                        continue;
                    }
                    assert_eq!(result, None);
                    if t < start {
                        assert!(m.contact.is_none());
                        continue;
                    }
                    let c = m.contact.as_ref().unwrap();
                    assert_eq!(c.start, start);
                    let first = attacker_free.min(defender_free);
                    let live = (t >= first).then(|| (t - first + 1) as i32 * delta.signum());
                    assert_eq!(Mode::Live.preview(c, t, || unreachable!()), live);
                    if t == start + 1 {
                        assert_eq!(c.kind, kind);
                    }
                }
            }
        }
    }

    #[test]
    fn two_blocks_into_a_launcher_and_three_hits_yield_one_hit_result() {
        for d in 0..2 {
            let mut m = Meter::default();
            for t in 6212..=6409 {
                let mut flags = [0; 2];
                flags[d] = match t {
                    6212 => 0,
                    6214..=6228 | 6230..=6259 => 0x4a00,
                    6372.. => 0x460d,
                    _ => 0x4600,
                };
                flags[1 - d] = match t {
                    6285..=6299 | 6353.. => 0,
                    _ => 0x5200,
                };
                let hit = match t {
                    6213 | 6229 | 6260 | 6305 | 6320 | 6335 => Impact::Defender(d),
                    _ => Impact::Absent,
                };
                let result = m.sample_tick(t, flags, hit, (t == 6409).then_some(d));
                assert_eq!(result, (t == 6409).then_some((d, State::Hit, 56)));
                if hit != Impact::Absent {
                    let c = m.contact.as_ref().unwrap();
                    assert_eq!(c.start, t);
                    assert_eq!(c.free, [None; 2]);
                }
            }
        }
    }

    #[test]
    fn new_guard_during_hit_stun_resets_recovery_before_the_next_hit() {
        // Practice: block, block, hit, then the next guard impact still
        // reads as hit stun for one tick. Only the event distinguishes it.
        for d in 0..2 {
            for rows in [true, false] {
                let mut m = Meter::default();
                for t in 6707..=6826 {
                    let mut flags = [0; 2];
                    flags[1 - d] = if (6762..6773).contains(&t) { 0 } else { 0x5200 };
                    flags[d] = match t {
                        6707 => 0,
                        6709..=6725 | 6727..=6743 | 6779..=6793 | 6795..=6824 => 0x4a00,
                        _ => 0x4600,
                    };
                    let blocked = matches!(t, 6708 | 6726 | 6778 | 6794);
                    let impact = if blocked || matches!(t, 6744 | 6825) {
                        let event = Reaction {
                            blocked,
                            tick: t,
                            defender: d,
                        };
                        let row = if rows {
                            Impact::Defender(d)
                        } else {
                            Impact::Absent
                        };
                        event.resolve(t, flags.map(state), row)
                    } else {
                        Impact::Absent
                    };
                    assert_eq!(m.sample_tick(t, flags, impact, None), None);
                    if t == 6707 {
                        continue;
                    }
                    let c = m.contact.as_ref().unwrap();
                    let expected = match t {
                        6709 | 6727 | 6779 | 6795 => Some(State::Block),
                        6745 | 6826 => Some(State::Hit),
                        _ => None,
                    };
                    let table = Mode::Table.preview(c, t, || Some(1));
                    assert_eq!(table.map(|_| c.kind), expected);
                    assert_eq!(Mode::Final.preview(c, t, || unreachable!()), None);
                    let live = (6762..6773).contains(&t).then(|| (t - 6762 + 1) as i32);
                    assert_eq!(Mode::Live.preview(c, t, || unreachable!()), live);
                    if t == 6778 {
                        assert_eq!(c.start, t);
                        assert_eq!(c.free, [None; 2]);
                        assert!(!c.follow_up);
                    }
                }
            }
        }
    }

    #[test]
    fn repeated_block_measures_the_last_contact_even_with_damage_hidden() {
        for visible in [true, false] {
            let mut m = Meter::default();
            let mut results = Vec::new();
            for tick in 2419..=2480 {
                let defender = match tick {
                    2419 | 2474 => 0,
                    2420 | 2443 => 0x4600,
                    2421..2443 => 0x4b00,
                    2444..2474 => 0x4a00,
                    _ => 0x2004,
                };
                let pair = [defender, if tick < 2480 { 0x5200 } else { 0x901 }];
                let event = (visible && matches!(tick, 2420 | 2443)).then_some(0);
                results.extend(m.observe(tick, pair, event));
                if tick == 2444 {
                    assert_eq!(m.contact.as_ref().unwrap().start, 2443);
                }
            }
            assert_eq!(results, [(0, State::Block, -6)]);
        }
    }

    #[test]
    fn absorbed_hit_does_not_steal_the_armored_counterattack() {
        for d in 0..2 {
            let mut m = Meter::default();
            m.step(2668, [0; 2]);
            // Model a damage notification without hit stun on the armored
            // fighter. The practice trace starts at the counterattack.
            let pair = [0x5200; 2];
            let absorbed = Impact::Defender(1 - d);
            assert!(!absorbed.agrees_with(pair.map(state)));
            assert_eq!(m.sample_tick(2669, pair, absorbed, None), None);
            assert!(m.contact.is_none());
            m.step(2670, pair);
            for t in 2671..=2730 {
                let mut flags = [0; 2];
                flags[1 - d] = if t < 2726 { 0x5200 } else { 0 };
                flags[d] = if t < 2713 { 0x4600 } else { 0x460d };
                let impact = if matches!(t, 2671 | 2697) {
                    Impact::Defender(d)
                } else {
                    Impact::Absent
                };
                let result = m.sample_tick(t, flags, impact, (t == 2730).then_some(d));
                assert_eq!(result, (t == 2730).then_some((d, State::Hit, 4)));
                if let Some(c) = &m.contact {
                    assert_eq!(c.defender, d);
                    assert_eq!(c.start, if t < 2697 { 2671 } else { 2697 });
                }
            }
        }
    }

    #[test]
    fn enhanced_specials_measure_from_the_last_contact_through_landing() {
        // Practice traces: EX DB2, B12 into EX DB2, two hits of EX BF4.
        for (hits, free, land, wake, delta) in [
            (&[367][..], 385, 429, 461, 76),
            (&[698, 720, 733][..], 751, 794, 826, 75),
            (&[1008, 1034][..], 1063, 1050, 1067, 4),
        ] {
            for d in 0..2 {
                let mut m = Meter::default();
                for t in hits[0] - 1..=wake {
                    let mut flags = [0; 2];
                    if t < free {
                        flags[1 - d] = 0x5200;
                    }
                    if t >= hits[0] {
                        flags[d] = if t < land { 0x4600 } else { 0x460d };
                    }
                    let impact = if hits.contains(&t) {
                        Impact::Defender(d)
                    } else {
                        Impact::Absent
                    };
                    let value = m.sample_tick(t, flags, impact, (t == wake).then_some(d));
                    assert_eq!(value, (t == wake).then_some((d, State::Hit, delta)));
                    if hits.contains(&t) {
                        assert_eq!(m.contact.as_ref().unwrap().start, t);
                    }
                }
            }
        }
    }

    #[test]
    fn juggle_tracks_each_hit_across_runs_and_whiffed_enders() {
        // Practice: the defender never leaves hit stun between these hits.
        // Each recovery can start a new string or a whiff before landing.
        for (hits, transitions, land, wake, expected) in [
            // DB2, run, then three strings with the same three contacts.
            (
                &[4868, 4925, 4940, 4955, 4986, 5001, 5016, 5042, 5057, 5072][..],
                &[
                    (4900, 0),
                    (4901, 0x2014),
                    (4920, 0x5200),
                    (4973, 0),
                    (4981, 0x5200),
                    (5034, 0),
                    (5037, 0x5200),
                    (5090, 0),
                ][..],
                5099,
                5136,
                46,
            ),
            (
                &[1616, 1674, 1689, 1704, 1734, 1748, 1763, 1790, 1804, 1822][..],
                &[
                    (1648, 0),
                    (1649, 0x2014),
                    (1669, 0x5200),
                    (1722, 0),
                    (1728, 0x5200),
                    (1781, 0),
                    (1784, 0x5200),
                    (1851, 0),
                ][..],
                1845,
                1885,
                34,
            ),
            (
                &[2860, 2914, 2929][..],
                &[(2892, 0), (2895, 0x2014), (2909, 0x5200), (2962, 0)][..],
                2968,
                3005,
                43,
            ),
            (
                &[3019, 3078, 3093, 3108, 3137, 3152, 3167][..],
                &[
                    (3051, 0),
                    (3052, 0x2014),
                    (3073, 0x5200),
                    (3126, 0),
                    (3132, 0x5200),
                    (3185, 0),
                    (3192, 0x5200),
                ][..],
                3198,
                3235,
                50,
            ),
            (
                &[
                    3860, 3915, 3929, 3958, 3989, 4004, 4019, 4046, 4060, 4078, 4090,
                ][..],
                &[
                    (3892, 0),
                    (3893, 0x2014),
                    (3909, 0x5200),
                    (3980, 0),
                    (3984, 0x5200),
                    (4037, 0),
                    (4040, 0x5200),
                    (4122, 0),
                    (4123, 0x2014),
                    (4152, 0x100),
                ][..],
                4137,
                4169,
                47,
            ),
        ] {
            for d in 0..2 {
                let mut m = Meter::default();
                let mut flags = [0; 2];
                flags[1 - d] = 0x5200;
                for t in hits[0] - 1..=wake {
                    if let Some(&(_, bits)) = transitions.iter().find(|&&(at, _)| at == t) {
                        flags[1 - d] = bits;
                    }
                    if t >= hits[0] {
                        flags[d] = if t < land { 0x4600 } else { 0x460d };
                    }
                    let impact = if hits.contains(&t) {
                        Impact::Defender(d)
                    } else {
                        Impact::Absent
                    };
                    let result = m.sample_tick(t, flags, impact, (t == wake).then_some(d));
                    assert_eq!(result, (t == wake).then_some((d, State::Hit, expected)));
                    if t < wake {
                        assert_eq!(
                            m.contact.as_ref().map(|c| c.start),
                            hits.iter().rev().copied().find(|&hit| hit <= t)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn launcher_into_two_followups_uses_only_the_last_recovery() {
        let mut m = Meter::default();
        for t in 2045..=2199 {
            let attacker = match t {
                2061..=2076 | 2158.. => 0,
                2077..=2104 => 0x2010,
                _ => 0x5200,
            };
            let defender = match t {
                2045 => 0,
                2046..=2161 => 0x4600,
                _ => 0x460d,
            };
            let impact = if matches!(t, 2046 | 2110 | 2125) {
                Impact::Defender(1)
            } else {
                Impact::Absent
            };
            let result = m.sample_tick(t, [attacker, defender], impact, (t == 2199).then_some(1));
            assert_eq!(result, (t == 2199).then_some((1, State::Hit, 41)));
            if matches!(impact, Impact::Defender(_)) {
                let contact = m.contact.as_ref().unwrap();
                assert_eq!(contact.start, t);
                assert_eq!(contact.free, [None; 2]);
            }
        }
    }

    #[test]
    fn gap_during_a_special_restarts_the_block_measurement() {
        for visible in [true, false] {
            let mut m = Meter::default();
            for t in 2727..=2796 {
                let defender = match t {
                    2728 | 2752 => 0x4600,
                    2729..=2743 => 0x4b00,
                    2753..=2767 => 0x4a00,
                    2768..=2781 => 0,
                    2782..=2792 => 0x2006,
                    2793.. => 0x5200,
                    _ => 0xa01,
                };
                let attacker = if t < 2796 { 0x5200 } else { 0x901 };
                let row = (visible && matches!(t, 2728 | 2752)).then_some(1);
                assert_eq!(
                    m.observe(t, [attacker, defender], row),
                    (t == 2796).then_some((1, State::Block, -28))
                );
                if t == 2753 {
                    let c = m.contact.as_ref().unwrap();
                    assert_eq!(c.start, 2752);
                    assert_eq!(c.free, [None; 2]);
                }
            }
        }
    }

    #[test]
    fn reaction_replaces_missing_rows_but_rejects_mismatches() {
        let event = Reaction {
            tick: 3,
            defender: 1,
            blocked: true,
        };
        let pair = [State::Attack, State::Hit];
        let unlabelled = Reaction {
            blocked: false,
            ..event
        };
        assert_eq!(unlabelled.resolve(3, pair, Impact::Absent), Impact::Absent);
        assert_eq!(event.resolve(2, pair, Impact::Absent), Impact::Absent);
        assert_eq!(event.resolve(3, pair, Impact::Absent), Impact::Defender(1));
        assert_eq!(
            event.resolve(3, pair, Impact::Defender(0)),
            Impact::Ambiguous
        );
        let mut m = Meter::default();
        m.step(2, [0; 2]);
        let impact = event.resolve(3, [State::Ready, State::Hit], Impact::Absent);
        m.sample_tick(3, [0, 0x4600], impact, None);
        assert_eq!(m.step(4, [0, 0x4600]), None);
        assert!(m.contact.is_none());
        assert_eq!(m.step(5, [0, 0]), None);
    }

    #[test]
    fn projectile_distance_can_reverse_the_table_estimate() {
        // BF1 against standing guard. The shot takes longer to arrive at range.
        for (start, attacker_free, defender_free, delta) in
            [(503, 538, 534, -4), (774, 801, 805, 4), (945, 971, 976, 5)]
        {
            for d in 0..2 {
                let mut m = Meter::default();
                let end = attacker_free.max(defender_free);
                let mut live = Vec::new();
                for tick in start - 1..=end {
                    let mut flags = [0; 2];
                    if tick < attacker_free {
                        flags[1 - d] = 0x5200;
                    }
                    flags[d] = if tick < start || tick >= defender_free {
                        0xa01
                    } else if tick == start {
                        0x4600
                    } else {
                        0x4a00
                    };
                    let event = (tick == start).then_some(d);
                    assert_eq!(
                        m.observe(tick, flags, event),
                        (tick == end).then_some((d, State::Block, delta))
                    );
                    assert_eq!(m.observe(tick, flags, event), None);
                    if let Some(c) = &m.contact {
                        assert_eq!(
                            Mode::Table.preview(c, tick, || Some(-4)),
                            (tick == start + 1).then_some(-4)
                        );
                        assert_eq!(Mode::Final.preview(c, tick, || panic!()), None);
                        live.extend(Mode::Live.preview(c, tick, || panic!()));
                    }
                }
                assert_eq!(
                    live,
                    (1..=delta.abs())
                        .map(|n| n * delta.signum())
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn projectile_after_recovery_starts_at_impact_without_a_stale_table_value() {
        for d in 0..2 {
            let shot = Reaction {
                blocked: true,
                tick: 6071,
                defender: d,
            };
            let mut m = Meter::default();
            for t in 6070..=6092 {
                let mut pair = [0x100; 2];
                pair[d] = match t {
                    6070 => 0,
                    6071 => 0x4600,
                    6072..=6091 => 0x4b00,
                    _ => 0xb00,
                };
                let row = if t == 6071 {
                    Impact::Defender(d)
                } else {
                    Impact::Absent
                };
                let impact = shot.resolve(t, pair.map(state), row);
                assert_eq!(
                    m.sample_tick(t, pair, impact, None),
                    (t == 6092).then_some((d, State::Block, 21))
                );
                if t == 6072 {
                    let c = m.contact.as_ref().unwrap();
                    assert_eq!(Mode::Table.preview(c, t, || panic!()), None);
                    assert_eq!(Mode::Live.preview(c, t, || panic!()), Some(2));
                }
            }
            assert_eq!(
                shot.resolve(6071, [State::Ready; 2], Impact::Defender(1 - d)),
                Impact::Ambiguous
            );
        }
    }

    #[test]
    fn unattributed_impact_does_not_extend_a_previous_hit() {
        let mut m = Meter::default();
        m.step(0, [0, 0]);
        m.step(1, [0x5200, 0x4600]);
        m.step(2, [0, 0x4600]);
        m.observe(3, [0x100, 0x4600], Some(1));
        assert_eq!(m.step(4, [0, 0]), None);
    }

    #[test]
    fn consecutive_hits_reset_old_recovery_and_live_preview_on_both_sides() {
        for d in 0..2 {
            let mut m = Meter::default();
            let mut results = Vec::new();
            for t in 0..=157 {
                let mut pair = [0; 2];
                if t > 0 && t < 157 {
                    pair[d] = 0x4600;
                }
                if t < 150 && t != 44 {
                    pair[1 - d] = 0x5200;
                }
                let event = matches!(t, 1 | 60 | 132).then_some(d);
                results.extend(m.observe(t, pair, event));
                assert_eq!(m.observe(t, pair, event), None);
                if matches!(t, 60 | 132) {
                    let c = m.contact.as_ref().unwrap();
                    assert_eq!(c.start, t);
                    assert_eq!(Mode::Live.preview(c, t, || panic!()), None);
                }
            }
            assert_eq!(results, [(d, State::Hit, 7)]);
        }
    }

    #[test]
    fn a_gap_and_a_change_of_side_keep_separate_results() {
        let mut m = Meter::default();
        let hits = [
            [0, 0],
            [0x5200, 0x4600],
            [0x5200, 0],
            [0, 0],
            [0x4600, 0x5200],
            [0x4600, 0],
            [0, 0],
        ];
        let results: Vec<_> = hits
            .into_iter()
            .enumerate()
            .filter_map(|(t, f)| m.step(t as u32, f))
            .collect();
        assert_eq!(results, [(1, State::Hit, -1), (0, State::Hit, 1)]);
    }

    #[test]
    fn impact_then_guard_and_negative_recovery() {
        let mut m = Meter::default();
        for tick in 5551..=5575 {
            let defender = match tick {
                5551 => 0x800,
                5552 => 0x4600,
                5553..=5571 => 0x4a00,
                5572 => 0x4a01,
                _ => 0xb00,
            };
            let attacker = if tick < 5575 { 0x5200 } else { 0 };
            assert_eq!(
                m.step(tick, [defender, attacker]),
                (tick == 5575).then_some((0, State::Block, -2))
            );
        }
    }
    #[test]
    fn both_sides_and_signs() {
        for d in 0..2 {
            for (hit, kind) in [(0x4600, State::Hit), (0x4b01, State::Block)] {
                for delta in -5..=5 {
                    let mut meter = Meter::default();
                    meter.step(0, [0; 2]);
                    let mut found = vec![];
                    for t in 1..16 {
                        let mut pair = [0; 2];
                        if t < 8 {
                            pair[1 - d] = 0x1000;
                        }
                        if t < 8 + delta {
                            pair[d] = hit;
                        }
                        found.extend(meter.step(t as u32, pair));
                        assert_eq!(meter.step(t as u32, pair), None);
                    }
                    assert_eq!(found, [(d, kind, delta)]);
                }
            }
        }
    }
    #[test]
    fn whiffed_follow_up_keeps_the_first_recovery_and_never_restarts_live() {
        // Cassie DB2: the next attack misses during hit stun or after landing.
        // In the first trace it has already finished by the wake-up decision.
        for (start, swing, end) in [(3411, 3452, 3476), (2804, 2889, 2913)] {
            for d in 0..2 {
                let mut m = Meter::default();
                let wake = start + 94;
                let free = start + 32;
                for t in start - 1..=end.max(wake) + 1 {
                    let mut flags = [0; 2];
                    if t < free || (swing..end).contains(&t) {
                        flags[1 - d] = 0x5200;
                    }
                    if (start..=wake).contains(&t) {
                        flags[d] = if t < start + 62 { 0x4600 } else { 0x460d };
                    }
                    let hit = if t == start {
                        Impact::Defender(d)
                    } else {
                        Impact::Absent
                    };
                    let result = m.sample_tick(t, flags, hit, (t == wake).then_some(d));
                    assert_eq!(result, (t == wake).then_some((d, State::Hit, 62)));
                    if (free..wake).contains(&t) {
                        let c = m.contact.as_ref().unwrap();
                        assert_eq!(c.start, start);
                        assert_eq!(c.free[1 - d], Some(free));
                        assert_eq!(
                            Mode::Live.preview(c, t, || panic!()),
                            (t < swing).then_some((t - free + 1) as i32)
                        );
                        assert_eq!(Mode::Table.preview(c, t, || panic!()), None);
                    }
                }
            }
        }
    }

    #[test]
    fn whiff_and_reactivation_during_a_guard_do_not_create_contacts() {
        for defender in 0..2 {
            let mut meter = Meter::default();
            let mut pair = [0; 2];
            for tick in 0..=24 {
                pair[1 - defender] = if (2..=17).contains(&tick) { 0x5200 } else { 0 };
                assert_eq!(meter.step(tick, pair), None);
                assert!(meter.contact.is_none());
            }

            // The first sample after restoring information is already in
            // block stun. There is no observed start for this contact.
            let mut restored = Meter::default();
            for tick in 50..=60 {
                pair[1 - defender] = if tick < 58 { 0x5200 } else { 0 };
                pair[defender] = if tick < 56 { 0x4a00 } else { 0 };
                assert_eq!(restored.step(tick, pair), None);
                assert!(restored.contact.is_none());
            }
            pair[1 - defender] = 0x5200;
            pair[defender] = 0x4a00;
            assert_eq!(restored.step(61, pair), None);
            assert_eq!(restored.step(62, [0; 2]), Some((defender, State::Block, 0)));
        }
    }

    #[test]
    fn voluntary_delay_and_normal_getup_stop_at_the_decision() {
        for d in 0..2 {
            for (function, rise) in [
                (0xa806439d, 1307),
                (0xa806439d, 1292),
                (0x9035e04d, 1277),
                (0, 1277),
            ] {
                let mut m = Meter::default();
                for t in 1177..=1350 {
                    let mut pair = [0; 2];
                    if t < 1210 {
                        pair[1 - d] = 0x5200;
                    }
                    pair[d] = if t < 1178 || t >= rise + 42 {
                        0
                    } else if t < 1240 {
                        0x4600
                    } else if t < rise {
                        0x460d
                    } else {
                        0x6202
                    };
                    let decision = (t >= 1272 && wakeup_move(function)).then_some(d);
                    assert_eq!(
                        m.sample_tick(t, pair, Impact::Absent, decision),
                        (t == 1272 && function != 0).then_some((d, State::Hit, 62))
                    );
                }
            }
        }
    }

    #[test]
    fn buffered_dash_requires_neutral_and_attack_exit_on_the_same_tick() {
        for (start, dash) in [(1737, 0x2010), (2057, 0x2011)] {
            for i in 0..2 {
                for (transition, confirmed) in [
                    (Some((0, 0x10c6_2bfb)), true),
                    (Some((0x5200, 0x10c6_2bfb)), false),
                    (Some((0, 0x3650_7e9e)), false),
                    (None, false),
                ] {
                    let mut m = Meter::default();
                    for t in start - 1..=start + 94 {
                        let mut pair = [0; 2];
                        pair[i] = if t < start + 32 { 0x5200 } else { dash };
                        pair[1 - i] = if t < start {
                            0
                        } else if t < start + 62 {
                            0x4600
                        } else {
                            0x460d
                        };
                        m.check_dash(t, pair, |side| {
                            assert_eq!((t, side), (start + 32, i));
                            transition
                        });
                        let decision = (t == start + 94).then_some(1 - i);
                        assert_eq!(
                            m.sample_tick(t, pair, Impact::Absent, decision),
                            (confirmed && decision.is_some()).then_some((1 - i, State::Hit, 62))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dash_after_recovery_preserves_the_original_tick() {
        for recovered in [false, true] {
            let mut m = Meter::default();
            for tick in 3532..=3632 {
                let attacker = match tick {
                    3532..=3564 => 0x5200,
                    3565..=3567 if recovered => 0,
                    3565..=3594 => 0x2010,
                    3595..=3611 => 0x2014,
                    _ => 0x100,
                };
                let defender = match tick {
                    3532 => 0,
                    3533..=3594 => 0x4600,
                    3595..=3631 => 0x460d,
                    _ => 0x5300,
                };
                assert_eq!(
                    m.sample_tick(
                        tick,
                        [attacker, defender],
                        Impact::Absent,
                        (tick == 3627).then_some(1)
                    ),
                    (tick == 3627 && recovered).then_some((1, State::Hit, 62))
                );
            }
        }
    }

    #[test]
    fn throw_transition_discards_the_opening_hit_before_any_estimate() {
        // Both directions of Cassie's normal throw enter a paired animation.
        // The later knockdown and rise do not date the thrower's recovery.
        for d in 0..2 {
            for row in [Impact::Absent, Impact::Defender(d)] {
                let mut m = Meter::default();
                m.step(334, [0; 2]);
                let mut flags = [0x5200; 2];
                flags[d] = 0x4600;
                assert_eq!(m.sample_tick(335, flags, row, None), None);
                let c = m.contact.as_ref().unwrap();
                for mode in [Mode::Live, Mode::Table, Mode::Final] {
                    assert_eq!(mode.preview(c, 335, || panic!()), None);
                }
                flags[1 - d] = 0x1201;
                flags[d] = 0x4610;
                assert_eq!(m.sample_tick(336, flags, row, None), None);
                assert!(m.contact.is_none());
                // Hold each sampled state until the next boundary to exercise
                // the continuous path, without relying on the gap reset.
                for tick in 337..=603 {
                    if tick >= 556 {
                        flags[1 - d] = 0;
                        flags[d] = match tick {
                            556..=560 => 0x460d,
                            561..=602 => 0x6202,
                            _ => 0,
                        };
                    }
                    assert_eq!(m.step(tick, flags), None);
                    assert!(m.contact.is_none());
                }
            }
        }
    }

    #[test]
    fn ambiguous_wakeups_do_not_give_a_result() {
        for next in [
            0, 0x5300, 0x6202, 0x1201, 0x4610, 0x6200, 0x4600, 0x4602, 0x4203,
        ] {
            let mut m = Meter::default();
            m.step(0, [0; 2]);
            m.step(1, [0x5200, 0x4600]);
            m.step(2, [0, 0x460d]);
            assert_eq!(m.step(3, [0, next]), None);
            assert_eq!(m.step(4, [0; 2]), None);
        }
    }

    #[test]
    fn confirmed_contact_after_landing_replaces_the_fall() {
        let mut m = Meter::default();
        m.step(0, [0; 2]);
        m.step(1, [0x5200, 0x4600]);
        m.step(2, [0, 0x460d]);
        m.observe(3, [0x5200, 0x4600], Some(1));
        m.step(4, [0x5200, 0]);
        assert_eq!(m.step(5, [0; 2]), Some((1, State::Hit, -1)));
    }

    #[test]
    fn discard_gaps_trades_and_unconfirmed_getups() {
        for (t, pair) in [(4, [0, 0]), (2, [0x4600; 2]), (2, [0, 0x6202])] {
            let mut m = Meter::default();
            m.step(0, [0; 2]);
            m.step(1, [0x1000, 0x4600]);
            assert_eq!(m.step(t, pair), None);
            assert_eq!(m.step(t + 1, [0; 2]), None);
        }
    }
}
