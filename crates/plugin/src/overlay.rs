//! Input ownership for the interactive overlay experiment. The game loop,
//! the window callback and the physical device poll all run on the UI thread.
#[cfg(all(windows, feature = "in-game-overlay"))]
pub(crate) mod archive;
#[cfg(all(windows, feature = "in-game-overlay"))]
pub(crate) mod live;
#[cfg(all(windows, feature = "in-game-overlay"))]
pub(crate) mod panel;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scene {
    Menu,
    OnlineMenu,
    Replay,
    Practice,
    Demo,
    Fight,
}

impl Scene {
    fn browsing_only(self) -> bool {
        matches!(self, Self::Fight | Self::Demo)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Owner {
    window: usize,
    listener: usize,
    scene: Scene,
}

impl Owner {
    /// An idle demonstration is the only scene change which can carry a
    /// panel across. Entering a real match always releases every device.
    fn continues(self, next: Self) -> bool {
        self.window == next.window
            && self.listener == next.listener
            && matches!(
                (self.scene, next.scene),
                (Scene::Menu, Scene::Demo) | (Scene::Demo, Scene::Menu)
            )
    }
}

#[derive(Default)]
struct Shortcut {
    previous: Option<(Owner, u8, bool)>,
}

impl Shortcut {
    /// Require a fresh digit press with exactly Ctrl. Switching focus, screens
    /// or launchers with the shortcut held must never open the overlay.
    fn pressed(&mut self, owner: Option<Owner>, binding: u8, down: impl Fn(i32) -> bool) -> bool {
        let Some(owner) = owner else {
            self.previous = None;
            return false;
        };
        let help = binding >= 16;
        let digit = down(if help {
            0x70 + i32::from(binding - 16)
        } else {
            0x30 + i32::from(binding)
        });
        self.previous.replace((owner, binding, digit)) == Some((owner, binding, false))
            && digit
            && down(0x11) != help
            && ![0x10, 0x12, 0x5b, 0x5c].into_iter().any(down)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Dismiss,
    Columns(bool),
}

// MK10 translates both the D-pad and analog directions to SWITCH_BITS.
// Ignore the analog marker. Map face buttons by position (south / east).
fn navigation(edge: u32) -> Option<Action> {
    if edge & (128 | 512) != 0 {
        Some(Action::Dismiss)
    } else if edge & 32 != 0 {
        Some(Action::Accept)
    } else if matches!(edge & 0x3000, 4096 | 8192) {
        Some(Action::Columns(edge & 8192 != 0))
    } else {
        match edge & 15 {
            1 => Some(Action::Up),
            2 => Some(Action::Down),
            4 => Some(Action::Left),
            8 => Some(Action::Right),
            _ => None,
        }
    }
}

// Input::m_PhysicalSwitchMap[11] → InputDevice::TestRightThumbstickButton.
const RIGHT_STICK: u32 = 1 << 11;

fn input_owner(binding: u8, resolve: impl FnOnce() -> Option<Owner>) -> Option<Owner> {
    // Only 0..=9 select the embedded panel. Other values mean fallback,
    // a disconnected launcher or an invalid configuration.
    if binding <= 9 { resolve() } else { None }
}

#[derive(Default)]
struct Stick {
    held: u8,
    captured: u8,
    owner: Option<Owner>,
    toggle: bool,
}

impl Stick {
    // Never forget which buttons are physically down on a context change.
    // They pass through to the game but cannot toggle until released.
    fn release(&mut self) {
        self.owner = None;
        self.captured = 0;
        self.toggle = false;
    }

    fn check(&mut self, current: Option<Owner>) {
        if self.owner.is_some() && self.owner != current {
            self.release();
        }
    }

    fn poll_device(
        &mut self,
        slot: usize,
        bits: u32,
        is_gamepad: impl FnOnce() -> bool,
        owner: impl FnOnce() -> Option<Owner>,
    ) -> u32 {
        if slot >= 8 {
            return bits;
        }
        let mask = 1 << slot;
        // MK10 also sets this bit for keyboard bindings. Check the source
        // only on candidates, before consuming input or resolving the scene.
        if bits & RIGHT_STICK == 0 || !is_gamepad() {
            self.held &= !mask;
            self.captured &= !mask;
            return bits;
        }
        let fresh = self.held & mask == 0;
        if !fresh && self.captured & mask == 0 {
            return bits;
        }
        self.held |= mask;
        let active = owner().filter(|o| o.scene != Scene::Practice);
        self.check(active);
        if fresh && active.is_some() {
            self.owner = active;
            self.captured |= mask;
            self.toggle = true;
        }
        if self.captured & mask == 0 {
            bits
        } else {
            bits & !RIGHT_STICK
        }
    }

    fn pressed(&mut self, current: Option<Owner>) -> bool {
        self.check(current);
        std::mem::take(&mut self.toggle)
    }
}

#[derive(Default)]
struct Devices {
    // Per device so a held button on one controller never swallows a fresh
    // press on another. First poll seeds the held state on opening.
    held: [Option<u32>; 8],
}

impl Devices {
    fn route(&mut self, slot: usize, buttons: u32, active: bool) -> (u32, Option<Action>) {
        let Some(held) = self.held.get_mut(slot) else {
            return (buttons, None);
        };
        if active {
            let action = held
                .replace(buttons)
                .and_then(|before| navigation(buttons & !before));
            (0, action)
        } else {
            // Suppress only the tail of a button used in the overlay. Releasing
            // it re-arms that button without delaying input from any other key.
            let tail = held.unwrap_or(0) & buttons;
            *held = (tail != 0).then_some(tail);
            (buttons & !tail, None)
        }
    }

    fn draining(&self) -> bool {
        self.held.iter().any(|v| v.unwrap_or(0) != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_help_key_needs_a_fresh_unmodified_press() {
        let mut key = Shortcut::default();
        for (held, fired) in [
            (&[0x70][..], false),
            (&[], false),
            (&[0x11, 0x70], false),
            (&[0x70], false),
            (&[], false),
            (&[0x70], true),
        ] {
            let practice = Owner {
                scene: Scene::Practice,
                ..MENU
            };
            assert_eq!(
                key.pressed(Some(practice), 16, |vk| held.contains(&vk)),
                fired
            );
        }
    }

    const MENU: Owner = Owner {
        scene: Scene::Menu,
        listener: 1,
        window: 2,
    };

    #[test]
    fn new_press_only_on_the_same_foreground_screen() {
        let mut shortcut = Shortcut::default();
        let both = &[0x11, 0x31];
        for owner in [
            MENU,
            Owner {
                scene: Scene::OnlineMenu,
                ..MENU
            },
            Owner {
                scene: Scene::Replay,
                ..MENU
            },
            Owner {
                listener: 2,
                ..MENU
            },
            Owner { window: 3, ..MENU },
        ] {
            let mut press =
                |keys: &[i32]| shortcut.pressed(Some(owner), 1, |vk| keys.contains(&vk));
            assert!(!press(both));
            assert!(!press(&[0x11]));
            assert!(press(both));
            assert!(!press(both));
            assert!(!press(&[0x31]));
            assert!(!press(both));
            for modifier in [0x10, 0x12, 0x5b, 0x5c] {
                assert!(!press(&[]));
                assert!(!press(&[0x11, 0x31, modifier]));
                assert!(!press(both));
            }
            assert!(!press(&[]));
        }
        assert!(!shortcut.pressed(None, 1, |_| unreachable!()));
        assert!(!shortcut.pressed(Some(MENU), 1, |_| true));
    }

    #[test]
    fn rebinding_ignores_a_held_key_and_the_previous_digit() {
        let mut key = Shortcut::default();
        let mut press = |digit, held| key.pressed(Some(MENU), digit, |vk| vk == 0x11 || vk == held);
        assert!(!press(1, 0));
        assert!(!press(0, 0x30));
        assert!(!press(0, 0x31));
        assert!(press(0, 0x30));
    }

    impl Stick {
        fn poll(&mut self, slot: usize, bits: u32, owner: impl FnOnce() -> Option<Owner>) -> u32 {
            self.poll_device(slot, bits, || true, owner)
        }
    }

    #[test]
    fn keyboard_mapped_to_rs_never_toggles_or_swallows_game_input() {
        let mut stick = Stick::default();
        for scene in [Scene::Menu, Scene::OnlineMenu, Scene::Replay, Scene::Fight] {
            let owner = Some(Owner { scene, ..MENU });
            // Right Alt in the primary layout and numpad * in the second
            // layout both produce the same logical bit as a real stick.
            for slot in [0, 1] {
                for bits in [RIGHT_STICK, RIGHT_STICK | 32, 0] {
                    assert_eq!(stick.poll_device(slot, bits, || false, || owner), bits);
                    assert!(!stick.pressed(owner));
                }
            }
        }
    }

    #[test]
    fn keyboard_and_controller_edges_do_not_cancel_each_other() {
        let mut stick = Stick::default();
        let owner = Some(MENU);
        assert_eq!(stick.poll(0, RIGHT_STICK, || owner), 0);
        assert_eq!(
            stick.poll_device(1, RIGHT_STICK, || false, || unreachable!()),
            RIGHT_STICK
        );
        assert!(stick.pressed(owner));
        assert_eq!(stick.poll(0, RIGHT_STICK, || owner), 0);
        assert!(!stick.pressed(owner));
        // Reassigning a slot to a keyboard must release the captured bit.
        assert_eq!(
            stick.poll_device(0, RIGHT_STICK, || false, || unreachable!()),
            RIGHT_STICK
        );
        assert_eq!(stick.poll(0, RIGHT_STICK, || owner), 0);
        assert!(stick.pressed(owner));
        assert_eq!(
            stick.poll_device(0, 32, || unreachable!(), || unreachable!()),
            32
        );
    }

    #[test]
    fn right_stick_needs_a_fresh_press_on_a_physical_pad_in_the_same_scene() {
        let mut stick = Stick::default();
        for scene in [
            Scene::Menu,
            Scene::OnlineMenu,
            Scene::Replay,
            Scene::Demo,
            Scene::Fight,
        ] {
            let owner = Some(Owner { scene, ..MENU });
            assert_eq!(stick.poll(1, RIGHT_STICK | 2, || owner), 2);
            assert!(stick.pressed(owner));
            assert_eq!(stick.poll(1, RIGHT_STICK, || owner), 0);
            assert!(!stick.pressed(owner));
            assert_eq!(stick.poll(2, RIGHT_STICK, || owner), 0);
            assert!(!stick.pressed(None));
            assert!(!stick.pressed(owner));
            for slot in [1, 2] {
                stick.poll(slot, 0, || unreachable!());
            }
        }
        for owner in [
            None,
            Some(Owner {
                scene: Scene::Practice,
                ..MENU
            }),
        ] {
            assert_eq!(stick.poll(0, RIGHT_STICK, || owner), RIGHT_STICK);
            assert_eq!(stick.poll(0, RIGHT_STICK, || Some(MENU)), RIGHT_STICK);
            assert!(!stick.pressed(Some(MENU)));
            stick.poll(0, 0, || unreachable!());
        }
        assert_eq!(stick.poll(8, RIGHT_STICK, || unreachable!()), RIGHT_STICK);
    }

    #[test]
    fn only_a_demo_can_continue_an_open_menu_on_the_same_window() {
        let menu = Owner {
            window: 1,
            listener: 2,
            scene: Scene::Menu,
        };
        let demo = Owner {
            scene: Scene::Demo,
            ..menu
        };
        assert!(menu.continues(demo) && demo.continues(menu));
        assert!(demo.scene.browsing_only() && Scene::Fight.browsing_only());
        assert!(!menu.scene.browsing_only() && !Scene::Replay.browsing_only());
        assert!(!menu.continues(Owner { window: 3, ..demo }));
        assert!(!menu.continues(Owner {
            listener: 4,
            ..demo
        }));
        for scene in [
            Scene::Fight,
            Scene::Practice,
            Scene::OnlineMenu,
            Scene::Replay,
        ] {
            let other = Owner { scene, ..menu };
            assert!(!menu.continues(other) && !demo.continues(other));
            assert!(!other.continues(demo) && !other.continues(menu));
        }
    }

    #[test]
    fn held_rs_returns_to_the_game_when_a_room_stops_owning_input() {
        let room = Some(Owner {
            scene: Scene::OnlineMenu,
            ..MENU
        });
        let held = RIGHT_STICK | 32 | 4;
        for next in [
            None, // loading, character selection, live combat or missing focus
            Some(Owner {
                scene: Scene::Practice,
                ..MENU
            }),
            Some(Owner {
                scene: Scene::Replay,
                ..MENU
            }),
            Some(Owner {
                scene: Scene::OnlineMenu,
                listener: 3,
                ..MENU
            }),
            Some(Owner {
                scene: Scene::OnlineMenu,
                window: 41,
                ..MENU
            }),
        ] {
            for tick_first in [false, true] {
                let mut stick = Stick::default();
                assert_eq!(stick.poll(0, held, || room), held & !RIGHT_STICK);
                assert!(stick.pressed(room));
                if tick_first {
                    assert!(!stick.pressed(next));
                }
                assert_eq!(
                    stick.poll(0, held, || next),
                    held,
                    "context={next:?}, tick_first={tick_first}"
                );
                assert!(!stick.pressed(next));
                // Re-entering the room while RS is held cannot arm a second toggle.
                assert_eq!(stick.poll(0, held, || room), held);
                assert!(!stick.pressed(room));
                assert_eq!(stick.poll(0, 32, || unreachable!()), 32);
                assert_eq!(stick.poll(0, held, || room), 36);
                assert!(stick.pressed(room));
            }
        }
    }

    #[test]
    fn lost_ownership_drops_a_pending_toggle_and_releases_all_pads() {
        let mut stick = Stick::default();
        for slot in 0..8 {
            assert_eq!(stick.poll(slot, RIGHT_STICK, || Some(MENU)), 0);
        }
        // A poll can see loss of focus before the next game-loop tick.
        assert_eq!(stick.poll(3, RIGHT_STICK, || None), RIGHT_STICK);
        assert!(!stick.pressed(Some(MENU)));
        for slot in 0..8 {
            assert_eq!(stick.poll(slot, RIGHT_STICK, || Some(MENU)), RIGHT_STICK);
        }
        assert!(!stick.pressed(Some(MENU)));
    }

    #[test]
    fn release_does_not_rearm_a_held_stick_or_read_context_on_idle_polls() {
        let mut stick = Stick::default();
        for slot in 0..8 {
            assert_eq!(stick.poll(slot, 32, || unreachable!()), 32);
        }
        assert_eq!(stick.poll(0, RIGHT_STICK, || Some(MENU)), 0);
        stick.release();
        assert_eq!(stick.poll(0, RIGHT_STICK, || unreachable!()), RIGHT_STICK);
        assert!(!stick.pressed(Some(MENU)));
        // A second controller is independent.
        assert_eq!(stick.poll(1, RIGHT_STICK, || Some(MENU)), 0);
        assert!(stick.pressed(Some(MENU)));
        assert_eq!(stick.poll(0, RIGHT_STICK, || unreachable!()), RIGHT_STICK);
        assert_eq!(stick.poll(1, RIGHT_STICK, || Some(MENU)), 0);
        assert!(!stick.pressed(Some(MENU)));
        assert_eq!(stick.poll(0, 0, || unreachable!()), 0);
        assert_eq!(stick.poll(0, RIGHT_STICK, || Some(MENU)), 0);
        assert!(stick.pressed(Some(MENU)));
    }

    #[test]
    fn disabled_between_tick_and_poll_never_consumes_the_held_press() {
        for binding in [10, 16, 19, 25, u8::MAX] {
            let mut stick = Stick::default();
            let current = || input_owner(1, || Some(MENU));
            assert_eq!(stick.poll(0, RIGHT_STICK, current), 0);
            let disabled = || input_owner(binding, || unreachable!());
            assert_ne!(disabled(), Some(MENU));
            assert_eq!(stick.poll(0, RIGHT_STICK | 32, disabled), RIGHT_STICK | 32);
            assert!(!stick.pressed(current()));
            assert_eq!(stick.poll(0, RIGHT_STICK, || unreachable!()), RIGHT_STICK);
        }
    }

    #[test]
    fn no_repeats_or_leaking_accept_on_exit() {
        let mut pads = Devices::default();
        assert_eq!(pads.route(0, 32, true), (0, None));
        assert_eq!(pads.route(0, 32, true), (0, None));
        assert_eq!(pads.route(0, 0, true), (0, None));
        assert_eq!(pads.route(0, 32, true), (0, Some(Action::Accept)));
        assert!(pads.draining());
        assert_eq!(pads.route(0, 32 | 4, false), (4, None));
        assert_eq!(pads.route(1, 32, false), (32, None));
        assert_eq!(pads.route(0, 4, false), (4, None));
        assert!(!pads.draining());
        assert_eq!(pads.route(0, 32, false), (32, None));
    }

    #[test]
    fn virtual_devices_and_closed_frames_pass_through_unchanged() {
        let mut pads = Devices::default();
        for index in 0..12 {
            for bits in [0, 1, 2, 4, 8, 32, 128, 512, u32::MAX] {
                assert_eq!(pads.route(index, bits, false), (bits, None));
                if index >= 8 {
                    assert_eq!(pads.route(index, bits, true), (bits, None));
                }
            }
        }
        assert!(!pads.draining());
    }

    #[test]
    fn directions_accept_and_cancel() {
        for (bits, key) in [
            (1, Action::Up),
            (2, Action::Down),
            (4, Action::Left),
            (8, Action::Right),
            (4096, Action::Columns(false)),
            (8192, Action::Columns(true)),
        ] {
            assert_eq!(navigation(bits), Some(key));
            assert_eq!(navigation(bits | 0x10000), Some(key));
        }
        for bits in [128, 512, 32 | 128] {
            assert_eq!(navigation(bits), Some(Action::Dismiss));
        }
        for bits in [0, 3, 12, 0x10000, 256] {
            assert_eq!(navigation(bits), None);
        }
    }
}
